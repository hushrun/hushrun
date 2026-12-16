//! How `hushrun repeats` (C-211) asks GitHub: through `gh`, the GitHub CLI, signed in as the
//! person running it. hushrun never asks for, reads or keeps a token; it runs `gh api` with GET
//! only, and keeps the answers in [`super::cache`].
//!
//! Before anything, [`Gh::check`] asks `gh api rate_limit`: a real call, which says at once
//! whether gh is installed and signed in (`gh auth status` can misreport, for example where a
//! proxy adds the credentials), and how many requests are left, at no cost (GitHub doesn't
//! count `/rate_limit` against the limit:
//! <https://docs.github.com/en/rest/rate-limit/rate-limit#get-rate-limit-status-for-the-authenticated-user>).
//!
//! Every answer is read with `--include`, so its status and `x-ratelimit-*` headers are seen
//! (headers are never kept or shown). A 403 or 429 that says the rate limit ran out, or a
//! remaining count below [`RESERVE`], is [`GhError::RateLimited`] with when it resets: the
//! caller stops there, counts what it didn't read, and `--offline` later answers from the cache.

use std::fmt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};

use hushrun_core::time::Time;

use super::cache::{Cache, Keep};

/// Linux's and macOS's "Text file busy".
const ETXTBSY: i32 = 26;

/// Requests left under which hushrun stops asking, so that the person's own `gh` and other tools
/// still have some.
pub const RESERVE: i64 = 50;

/// Why GitHub couldn't answer. The command makes the first two a usage error, with their text,
/// which says what to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhError {
    NotInstalled,
    NotSignedIn,
    /// GitHub's rate limit ran out, or nearly: stop, and say when it resets.
    RateLimited {
        resets: Option<Time>,
    },
    /// 404 or 410: a deleted run, or a repository that isn't there or isn't visible.
    NotFound {
        path: String,
    },
    /// `--offline`, and the cache has no answer.
    NotCached {
        path: String,
    },
    /// Anything else: GitHub's or gh's own words.
    Failed {
        path: String,
        why: String,
    },
}

impl fmt::Display for GhError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GhError::NotInstalled => f.write_str(
                "hushrun repeats asks GitHub through gh, the GitHub CLI, which isn't installed: install gh: https://cli.github.com, then run gh auth login",
            ),
            GhError::NotSignedIn => {
                f.write_str("gh, the GitHub CLI, isn't signed in to github.com: run gh auth login")
            }
            GhError::RateLimited {
                resets: Some(time),
            } => write!(f, "GitHub's rate limit ran out; it resets at {time}"),
            GhError::RateLimited { resets: None } => f.write_str("GitHub's rate limit ran out"),
            GhError::NotFound { path } => write!(f, "GitHub has no {path} (HTTP 404)"),
            GhError::NotCached { path } => {
                write!(f, "--offline, and the cache has no answer for {path}")
            }
            GhError::Failed { path, why } => write!(f, "gh api {path}: {why}"),
        }
    }
}

impl std::error::Error for GhError {}

/// `gh api rate_limit`'s core numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub limit: u64,
    pub remaining: u64,
    pub resets: Time,
}

/// What starts gh.
pub fn program() -> PathBuf {
    crate::cmd::setup::manager::program("gh")
}

/// GitHub, through gh and the cache. `Sync`, so the caller may ask from several threads.
#[derive(Debug)]
pub struct Gh {
    program: PathBuf,
    cache: Cache,
    offline: bool,
    /// The run's "now", for what expires.
    now: Time,
    /// The last `x-ratelimit-remaining` and `x-ratelimit-reset` seen; -1 before any.
    remaining: AtomicI64,
    resets: AtomicI64,
}

/// One answer: its status and body; the rate-limit headers, read.
struct Answer {
    status: u16,
    remaining: Option<i64>,
    /// Seconds since the epoch.
    resets: Option<i64>,
    retry_after: Option<i64>,
    body: String,
}

impl Gh {
    pub fn new(program: PathBuf, cache: Cache, offline: bool, now: Time) -> Gh {
        Gh {
            program,
            cache,
            offline,
            now,
            remaining: AtomicI64::new(-1),
            resets: AtomicI64::new(-1),
        }
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    pub fn now(&self) -> Time {
        self.now
    }

    /// Whether gh is installed and signed in, and how many requests are left: nothing offline,
    /// where gh isn't needed at all. Call it first, and again before a large batch.
    pub fn check(&self) -> Result<Option<RateLimit>, GhError> {
        if self.offline {
            return Ok(None);
        }
        let path = "rate_limit";
        let answer = self.ask(path)?;
        let value: serde_json::Value =
            serde_json::from_str(&answer.body).map_err(|e| GhError::Failed {
                path: path.into(),
                why: format!("not JSON: {e}"),
            })?;
        let core = &value["resources"]["core"];
        let number = |field: &str| core[field].as_u64();
        let (Some(limit), Some(remaining), Some(reset)) =
            (number("limit"), number("remaining"), number("reset"))
        else {
            return Err(GhError::Failed {
                path: path.into(),
                why: "no resources.core in the answer".into(),
            });
        };
        let reset = i64::try_from(reset).unwrap_or(i64::MAX);
        let remaining_i = i64::try_from(remaining).unwrap_or(i64::MAX);
        self.remaining.store(remaining_i, Ordering::Relaxed);
        self.resets.store(reset, Ordering::Relaxed);
        Ok(Some(RateLimit {
            limit,
            remaining,
            resets: seconds(reset).unwrap_or(self.now),
        }))
    }

    /// GET `path` (`repos/OWNER/NAME/…?query`), from the cache when it has a good answer, else
    /// from GitHub, kept as `keep` says of the answer. `variant` is added to the cache key only:
    /// what makes the same URL a different answer, such as a run's attempt.
    pub fn get(
        &self,
        path: &str,
        variant: &str,
        keep: &dyn Fn(&str) -> Keep,
    ) -> Result<String, GhError> {
        let key = if variant.is_empty() {
            path.to_string()
        } else {
            format!("{path}#{variant}")
        };
        if let Some(body) = self.cache.get(&key, self.now, self.offline) {
            return Ok(body);
        }
        if self.offline {
            return Err(GhError::NotCached { path: path.into() });
        }
        let remaining = self.remaining.load(Ordering::Relaxed);
        if (0..RESERVE).contains(&remaining) {
            let resets = self.resets.load(Ordering::Relaxed);
            // Past its reset, the count is new again: ask, and read the headers.
            if resets < 0 || resets * 1000 > self.now_ms() {
                return Err(GhError::RateLimited {
                    resets: seconds(resets),
                });
            }
        }
        self.cache.asked();
        let answer = self.ask(path)?;
        self.cache.put(&key, &answer.body, keep(&answer.body));
        Ok(answer.body)
    }

    /// The wall clock, for whether a rate limit has reset; `now` stays the run's.
    fn now_ms(&self) -> i64 {
        jiff::Timestamp::now().as_millisecond()
    }

    /// One `gh api` GET, read whole.
    fn ask(&self, path: &str) -> Result<Answer, GhError> {
        let start = || {
            Command::new(&self.program)
                .args(["api", "--hostname", "github.com", "--include", "-X", "GET"])
                .arg(path)
                .env("GH_PROMPT_DISABLED", "1")
                .env("GH_NO_UPDATE_NOTIFIER", "1")
                .env("NO_COLOR", "1")
                .stdin(Stdio::null())
                .output()
        };
        // "Text file busy": a program just written, whose file another thread's child still
        // holds open for a moment, as a fake gh in tests; started again, it runs.
        let mut output = start();
        for _ in 0..5 {
            match &output {
                Err(e) if e.raw_os_error() == Some(ETXTBSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    output = start();
                }
                _ => break,
            }
        }
        let output = output.map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GhError::NotInstalled,
            _ => GhError::Failed {
                path: path.into(),
                why: format!("couldn't start gh: {e}"),
            },
        })?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let Some(answer) = parse(&stdout) else {
            // No HTTP answer at all: gh stopped before asking. Exit 4 is gh's "authentication
            // required" (https://cli.github.com/manual/gh_help_exit-codes).
            if output.status.code() == Some(4) || stderr.contains("gh auth login") {
                return Err(GhError::NotSignedIn);
            }
            return Err(GhError::Failed {
                path: path.into(),
                why: first_line(&stderr),
            });
        };
        if let Some(remaining) = answer.remaining {
            self.remaining.store(remaining, Ordering::Relaxed);
        }
        if let Some(resets) = answer.resets {
            self.resets.store(resets, Ordering::Relaxed);
        }
        match answer.status {
            200..=299 => Ok(answer),
            401 => Err(GhError::NotSignedIn),
            403 | 429
                if answer.remaining == Some(0)
                    || answer.retry_after.is_some()
                    || mentions_rate_limit(&answer.body)
                    || mentions_rate_limit(&stderr) =>
            {
                let resets = match answer.retry_after {
                    Some(after) if answer.remaining != Some(0) => {
                        seconds(self.now_ms() / 1000 + after)
                    }
                    _ => answer.resets.and_then(seconds),
                };
                Err(GhError::RateLimited { resets })
            }
            404 | 410 => Err(GhError::NotFound { path: path.into() }),
            status => Err(GhError::Failed {
                path: path.into(),
                why: format!("HTTP {status}: {}", message(&answer.body)),
            }),
        }
    }
}

/// `gh api --include`'s output: `HTTP/1.1 200 OK`, headers, a blank line, the body.
fn parse(stdout: &str) -> Option<Answer> {
    let (head, body) = match stdout.find("\r\n\r\n") {
        Some(at) if stdout[..at].find("\n\n").is_none() => (&stdout[..at], &stdout[at + 4..]),
        _ => {
            let at = stdout.find("\n\n")?;
            (&stdout[..at], &stdout[at + 2..])
        }
    };
    let mut lines = head.lines();
    let status = lines.next()?.trim();
    if !status.starts_with("HTTP/") {
        return None;
    }
    let status: u16 = status.split_whitespace().nth(1)?.parse().ok()?;
    let mut answer = Answer {
        status,
        remaining: None,
        resets: None,
        retry_after: None,
        body: body.trim_end().to_string(),
    };
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().parse::<i64>().ok();
        match name.trim().to_ascii_lowercase().as_str() {
            "x-ratelimit-remaining" => answer.remaining = value,
            "x-ratelimit-reset" => answer.resets = value,
            "retry-after" => answer.retry_after = value,
            _ => {}
        }
    }
    Some(answer)
}

/// GitHub's words for a rate limit: "API rate limit exceeded for …", "You have exceeded a
/// secondary rate limit …" (<https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api>).
fn mentions_rate_limit(text: &str) -> bool {
    text.to_ascii_lowercase().contains("rate limit")
}

/// An error answer's `message`, or its first line.
fn message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| first_line(body))
}

fn first_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.trim();
    if line.is_empty() {
        "no answer".into()
    } else {
        line.chars().take(300).collect()
    }
}

fn seconds(epoch: i64) -> Option<Time> {
    (epoch >= 0)
        .then(|| Time::from_millis(epoch.checked_mul(1000)?).ok())
        .flatten()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::Path;

    /// A fake gh in its own directory that runs `body`; it notes each call's arguments and the
    /// environment hushrun sets in `calls`.
    fn fake_gh(body: &str) -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gh");
        let script = format!(
            "#!/bin/sh\nprintf '%s %s|%s\\n' \"$GH_PROMPT_DISABLED\" \"$GH_NO_UPDATE_NOTIFIER\" \"$*\" >> \"$(dirname \"$0\")/calls\"\n{body}\n"
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    fn calls(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn at(minutes: i64) -> Time {
        Time::from_millis(1_790_000_000_000 + minutes * 60_000).unwrap()
    }

    fn gh(program: &Path, cache: &Path, offline: bool) -> Gh {
        Gh::new(program.into(), Cache::new(cache), offline, at(0))
    }

    /// A shell `printf` of an answer: status line, headers, blank line, body.
    fn answer(status: &str, headers: &[&str], body: &str) -> String {
        let mut text = format!("HTTP/2.0 {status}\r\n");
        for h in headers {
            text.push_str(h);
            text.push_str("\r\n");
        }
        text.push_str("\r\n");
        text.push_str(body);
        format!("cat <<'EOF'\n{text}\nEOF\n")
    }

    // covers: C-211
    #[test]
    fn gh_missing_or_signed_out_says_what_to_run() {
        let cache = tempfile::tempdir().unwrap();
        let missing = gh(Path::new("/nonexistent/gh"), cache.path(), false);
        let error = missing.check().unwrap_err();
        assert_eq!(error, GhError::NotInstalled);
        assert!(
            error
                .to_string()
                .contains("install gh: https://cli.github.com"),
            "{error}"
        );

        // As gh says it when no account is signed in: no HTTP answer, exit 4.
        let (_dir, signed_out) = fake_gh(
            "echo 'To get started with GitHub CLI, please run:  gh auth login' >&2; exit 4",
        );
        let error = gh(&signed_out, cache.path(), false).check().unwrap_err();
        assert_eq!(error, GhError::NotSignedIn);
        assert!(error.to_string().contains("run gh auth login"), "{error}");

        let (_dir, bad) = fake_gh(&format!(
            "{}\nexit 1",
            answer("401 Unauthorized", &[], "{\"message\":\"Bad credentials\"}")
        ));
        assert_eq!(
            gh(&bad, cache.path(), false).check(),
            Err(GhError::NotSignedIn)
        );

        // Offline, gh isn't needed at all.
        assert_eq!(missing_offline(cache.path()), Ok(None));
    }

    fn missing_offline(cache: &Path) -> Result<Option<RateLimit>, GhError> {
        gh(Path::new("/nonexistent/gh"), cache, true).check()
    }

    // covers: C-211
    #[test]
    fn the_check_reads_the_rate_limit_and_never_prompts() {
        let cache = tempfile::tempdir().unwrap();
        let (dir, program) = fake_gh(&answer(
            "200 OK",
            &["X-Ratelimit-Remaining: 4990"],
            r#"{"resources":{"core":{"limit":5000,"remaining":4990,"reset":1790003600,"used":10}}}"#,
        ));
        let limit = gh(&program, cache.path(), false).check().unwrap().unwrap();
        assert_eq!(
            limit,
            RateLimit {
                limit: 5000,
                remaining: 4990,
                resets: Time::from_millis(1_790_003_600_000).unwrap(),
            }
        );
        assert_eq!(
            calls(dir.path()),
            ["1 1|api --hostname github.com --include -X GET rate_limit"]
        );
    }

    // covers: C-211
    #[test]
    fn answers_come_from_the_cache_once_kept() {
        let cache = tempfile::tempdir().unwrap();
        let (dir, program) = fake_gh(&answer(
            "200 OK",
            &[
                "X-Ratelimit-Remaining: 4000",
                "X-Ratelimit-Reset: 1790003600",
            ],
            "{\"id\":1}",
        ));
        let online = gh(&program, cache.path(), false);
        let path = "repos/acme/shop/actions/runs/1/jobs?filter=all&per_page=100&page=1";
        let forever = |_: &str| Keep::Forever;
        assert_eq!(
            online.get(path, "attempt=1", &forever).unwrap(),
            "{\"id\":1}"
        );
        assert_eq!(
            online.get(path, "attempt=1", &forever).unwrap(),
            "{\"id\":1}"
        );
        // Another attempt is another answer.
        online.get(path, "attempt=2", &|_| Keep::Never).unwrap();
        online.get(path, "attempt=2", &|_| Keep::Never).unwrap();
        assert_eq!(calls(dir.path()).len(), 3);
        assert_eq!(online.cache().counts(), (1, 3));

        // Offline: the cache only; a miss is its own error, and gh is never started.
        let offline = gh(Path::new("/nonexistent/gh"), cache.path(), true);
        assert_eq!(
            offline.get(path, "attempt=1", &forever).unwrap(),
            "{\"id\":1}"
        );
        assert_eq!(
            offline.get(path, "attempt=2", &forever),
            Err(GhError::NotCached { path: path.into() })
        );
    }

    // covers: C-211
    #[test]
    fn a_spent_rate_limit_stops_with_when_it_resets() {
        let cache = tempfile::tempdir().unwrap();
        let (_dir, program) = fake_gh(&format!(
            "{}\nexit 1",
            answer(
                "403 Forbidden",
                &["X-Ratelimit-Remaining: 0", "X-Ratelimit-Reset: 1790003600"],
                r#"{"message":"API rate limit exceeded for user ID 1.","documentation_url":"https://docs.github.com/rest/overview/rate-limits-for-the-rest-api","status":"403"}"#,
            )
        ));
        let error = gh(&program, cache.path(), false)
            .get("repos/acme/shop", "", &|_| Keep::Forever)
            .unwrap_err();
        let resets = Time::from_millis(1_790_003_600_000).unwrap();
        assert_eq!(
            error,
            GhError::RateLimited {
                resets: Some(resets)
            }
        );
        assert!(error.to_string().contains("resets at 2026-"), "{error}");

        // A secondary rate limit: 429 with Retry-After.
        let (_dir, program) = fake_gh(&format!(
            "{}\nexit 1",
            answer(
                "429 Too Many Requests",
                &["Retry-After: 60"],
                r#"{"message":"You have exceeded a secondary rate limit."}"#,
            )
        ));
        let error = gh(&program, cache.path(), false)
            .get("repos/acme/shop", "", &|_| Keep::Forever)
            .unwrap_err();
        assert!(matches!(error, GhError::RateLimited { resets: Some(_) }));

        // A 403 for another reason (here, a proxy's) is not a rate limit.
        let (_dir, program) = fake_gh(&format!(
            "{}\nexit 1",
            answer(
                "403 Forbidden",
                &[],
                r#"{"message":"Resource not accessible by integration"}"#
            )
        ));
        assert_eq!(
            gh(&program, cache.path(), false).get("repos/acme/shop", "", &|_| Keep::Forever),
            Err(GhError::Failed {
                path: "repos/acme/shop".into(),
                why: "HTTP 403: Resource not accessible by integration".into()
            })
        );
    }

    // covers: C-211
    #[test]
    fn near_the_limit_it_stops_asking() {
        let cache = tempfile::tempdir().unwrap();
        // Far in the future, so the count hasn't reset yet.
        let (dir, program) = fake_gh(&answer(
            "200 OK",
            &["X-Ratelimit-Remaining: 10", "X-Ratelimit-Reset: 4102444800"],
            "{}",
        ));
        let online = gh(&program, cache.path(), false);
        online
            .get("repos/acme/shop/a", "", &|_| Keep::Never)
            .unwrap();
        let error = online
            .get("repos/acme/shop/b", "", &|_| Keep::Never)
            .unwrap_err();
        assert!(matches!(error, GhError::RateLimited { resets: Some(_) }));
        assert_eq!(calls(dir.path()).len(), 1);
    }

    // covers: C-211
    #[test]
    fn a_deleted_run_is_not_found() {
        let cache = tempfile::tempdir().unwrap();
        // As GitHub answers for a run that isn't there (verified on hushrun/hushrun, run 1).
        let (_dir, program) = fake_gh(&format!(
            "{}\necho 'gh: Not Found (HTTP 404)' >&2; exit 1",
            answer(
                "404 Not Found",
                &["X-Ratelimit-Remaining: 4000"],
                r#"{"message":"Not Found","documentation_url":"https://docs.github.com/rest/actions/workflow-jobs#list-jobs-for-a-workflow-run","status":"404"}"#,
            )
        ));
        let path = "repos/acme/shop/actions/runs/1/jobs?filter=all&per_page=100&page=1";
        assert_eq!(
            gh(&program, cache.path(), false).get(path, "", &|_| Keep::Forever),
            Err(GhError::NotFound { path: path.into() })
        );
        // gh failing before any answer: its own words.
        let (_dir, program) = fake_gh("echo 'error connecting to api.github.com' >&2; exit 1");
        assert_eq!(
            gh(&program, cache.path(), false).get("x", "", &|_| Keep::Forever),
            Err(GhError::Failed {
                path: "x".into(),
                why: "error connecting to api.github.com".into()
            })
        );
    }

    #[test]
    fn answers_parse_with_either_line_ending() {
        let unix =
            parse("HTTP/1.1 200 OK\nX-RateLimit-Remaining: 7\n\n{\"a\":\"\\n\\n\"}").unwrap();
        assert_eq!((unix.status, unix.remaining), (200, Some(7)));
        assert_eq!(unix.body, "{\"a\":\"\\n\\n\"}");
        let crlf = parse("HTTP/2.0 404 Not Found\r\nx-ratelimit-reset: 9\r\n\r\n{}\n").unwrap();
        assert_eq!((crlf.status, crlf.resets), (404, Some(9)));
        assert_eq!(crlf.body, "{}");
        assert!(parse("").is_none());
        assert!(parse("{\"not\":\"http\"}\n\n").is_none());
    }
}
