//! \[ADR 0141\] A sandbox's credentials (C-141, C-142): `HUSHRUN_AUTH=proxy`, where the network adds
//! the credential; a placeholder in `HUSHRUN_TOKEN` that the network replaces; `HUSHRUN_AUTH=bearer`;
//! and session tokens, which `hushrun login --session` swaps an agent token, a Cursor cloud agent's
//! ID token or a GitHub Actions job's ID token for, and which runs then read from `sessions.json`.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use hushrun_testkit::fake_results::FakeResults;
use hushrun_testkit::git;
use serde_json::Value;

/// What a test must never inherit: CI's, hushrun's, and what says an agent or a sandbox runs it.
const CLEARED: &[&str] = &[
    "CI",
    "GITHUB_ACTIONS",
    "GITLAB_CI",
    "BUILDKITE",
    "CIRCLECI",
    "ACTIONS_ID_TOKEN_REQUEST_URL",
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "HUSHRUN_AGENT",
    "HUSHRUN_AUTH",
    "HUSHRUN_BACKEND",
    "HUSHRUN_HOST",
    "HUSHRUN_TOKEN",
    "HUSHRUN_MACHINE_KEY",
    "HUSHRUN_MACHINE_KEY_FILE",
    "HUSHRUN_CONFIG",
    "HUSHRUN_FORMAT",
    "HUSHRUN_PROVIDER",
    "HUSHRUN_SANDBOX",
    "HUSHRUN_INSIDE_RUN",
    "HUSHRUN_INVOKED_BY",
    "HUSHRUN_BUILD",
    "HUSHRUN_BUILD_SESSION",
    "RUSTC_WRAPPER",
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE",
    "CLAUDE_CODE_REMOTE",
    "CURSOR_AGENT",
    "CURSOR_AGENT_SOCKET",
    "CURSOR_EXTENSION_HOST_ROLE",
    "COPILOT_AGENT_SESSION_ID",
    "COPILOT_MODEL",
    "COPILOT_ALLOW_ALL",
    "COPILOT_GITHUB_TOKEN",
    "CODEX_SANDBOX",
    "CODEX_CI",
    "CODEX_THREAD_ID",
    "CODEX_PROXY_CERT",
    "OPENCODE",
    "OPENCODE_CLIENT",
    "GEMINI_CLI",
    "AUGMENT_AGENT",
    "ANTIGRAVITY_AGENT",
];

/// A repository whose package.json names the fake's org, and a home of its own.
struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    backend: String,
}

impl Repo {
    fn new(fake: &FakeResults) -> Repo {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let repo = root.join("shop");
        std::fs::create_dir_all(&repo).unwrap();
        let backend = fake.url();
        std::fs::write(
            repo.join("package.json"),
            format!(r#"{{"name": "shop", "hushrun": {{"backend": "{backend}"}}}}"#),
        )
        .unwrap();
        git::init(&repo, "sha1");
        git::run(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/acme/shop.git",
            ],
            None,
        );
        git::commit_all(&repo, "one");
        Repo {
            _dir: dir,
            root,
            repo,
            backend,
        }
    }

    fn origin(&self) -> String {
        self.backend.trim_end_matches("/o/acme").to_string()
    }

    fn sessions(&self) -> PathBuf {
        self.root.join("config/sessions.json")
    }

    fn hushrun(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        self.command(args, vars).output().unwrap()
    }

    /// `hushrun ARGS` in the repository, with its own home and cache, and `vars`.
    fn command(&self, args: &[&str], vars: &[(&str, &str)]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hushrun"));
        cmd.env("HUSHRUN_TEST_AUDIT", "at-least-one");
        for var in CLEARED {
            cmd.env_remove(var);
        }
        cmd.current_dir(&self.repo)
            .env("HUSHRUN_CACHE_DIR", self.root.join("cache"))
            .env(
                "HUSHRUN_CREDENTIALS",
                self.root.join("config/credentials.json"),
            )
            .env("HUSHRUN_NO_UPDATE_CHECK", "1")
            .env("HOME", &self.root)
            .args(args);
        for (name, value) in vars {
            cmd.env(name, value);
        }
        cmd
    }

    fn run(&self, vars: &[(&str, &str)]) -> Output {
        self.hushrun(&["run", "unit", "--force", "--", "git", "--version"], vars)
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The bearer each request to record a result carried, and whether it was signed.
fn posts(fake: &FakeResults) -> Vec<(Option<String>, bool)> {
    fake.raw_requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("/v0/results/"))
        .map(|r| {
            (
                r.header("authorization").map(str::to_string),
                r.header("hushrun-signature").is_some(),
            )
        })
        .collect()
}

// covers: C-141
#[test]
fn with_proxy_auth_requests_carry_no_token_and_a_401_says_the_network_added_none() {
    let fake = FakeResults::start();
    fake.add_credentials_as_a_proxy();
    let r = Repo::new(&fake);
    let vars = [
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_AUTH", "proxy"),
        ("CLAUDE_CODE_REMOTE", "true"),
    ];
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(fake.recorded().len(), 1, "{}", stderr(&run));
    assert_eq!(posts(&fake), [(None, false)]);
    let whoami = r.hushrun(&["whoami", "--format", "json"], &vars);
    let json: Value = serde_json::from_slice(&whoami.stdout).unwrap();
    assert_eq!(json["credential"], "proxy", "{json}");

    // A network that adds nothing: the check runs, and the run says what is missing.
    let bare = FakeResults::start();
    let r = Repo::new(&bare);
    let run = r.run(&[
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_AUTH", "proxy"),
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("this network added no credential for 127.0.0.1"),
        "{}",
        stderr(&run)
    );
    assert!(bare.recorded().is_empty());
}

// covers: C-141
#[test]
fn a_placeholder_goes_to_hushruns_host_only_in_a_hosted_sandbox_and_unsigned() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let origin = r.origin();
    // In Codex cloud's sandbox, the repository's backend on hushrun's host gets it.
    let run = r.run(&[
        ("HUSHRUN_HOST", origin.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::PLACEHOLDER),
        ("HUSHRUN_SANDBOX", "codex-cloud"),
        ("CI", "true"),
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        posts(&fake),
        [(Some(format!("Bearer {}", FakeResults::PLACEHOLDER)), false)],
        "{}",
        stderr(&run)
    );

    // On a person's machine it is a token like any other, which a repository's file never gets.
    let other = FakeResults::start();
    let r = Repo::new(&other);
    let origin = r.origin();
    let run = r.run(&[
        ("HUSHRUN_HOST", origin.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::PLACEHOLDER),
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(
        other.requests().iter().all(|seen| !seen
            .authorization
            .as_deref()
            .is_some_and(|a| a.contains(FakeResults::PLACEHOLDER))),
        "{:?}",
        other.requests()
    );
}

// covers: C-141
#[test]
fn a_bearer_agent_token_records_with_no_key_when_auth_says_so() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let run = r.run(&[
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::BEARER_TOKEN),
        ("HUSHRUN_AUTH", "bearer"),
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        posts(&fake),
        [(Some(format!("Bearer {}", FakeResults::BEARER_TOKEN)), false)]
    );
    // Without it, an agent token wants its key, and nothing is sent.
    let before = posts(&fake).len();
    let run = r.run(&[
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::BEARER_TOKEN),
    ]);
    assert!(
        stderr(&run).contains("HUSHRUN_MACHINE_KEY"),
        "{}",
        stderr(&run)
    );
    assert_eq!(posts(&fake).len(), before);
}

// covers: C-142
#[test]
fn login_session_swaps_an_agent_token_and_runs_use_the_saved_session() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let login = r.hushrun(
        &["login", "--session", "--hours", "6", &r.backend],
        &[("HUSHRUN_TOKEN", FakeResults::BEARER_TOKEN)],
    );
    assert!(login.status.success(), "{}", stderr(&login));
    let said = String::from_utf8_lossy(&login.stdout).into_owned();
    assert!(
        said.contains("Session for github.com/acme/shop as agent:fleet-a"),
        "{said}"
    );
    assert!(
        !said.contains(FakeResults::SESSION_TOKEN),
        "a token is never printed"
    );
    let swapped = fake.sessions();
    assert_eq!(swapped.len(), 1);
    assert_eq!(swapped[0].0, FakeResults::BEARER_TOKEN);
    assert_eq!(swapped[0].1["hours"], 6);
    assert_eq!(swapped[0].1["repository"], "github.com/acme/shop");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(r.sessions())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // A run with nothing else reads it, and records unsigned.
    let run = r.run(&[]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        posts(&fake),
        [(
            Some(format!("Bearer {}", FakeResults::SESSION_TOKEN)),
            false
        )],
        "{}",
        stderr(&run)
    );
    let whoami = r.hushrun(&["whoami", "--format", "json"], &[]);
    let json: Value = serde_json::from_slice(&whoami.stdout).unwrap();
    assert_eq!(json["credential"], "session", "{json}");

    // Nothing to swap: it says what would do, and saves nothing new.
    let bare = FakeResults::start();
    let r = Repo::new(&bare);
    let login = r.hushrun(&["login", "--session", &r.backend], &[]);
    assert!(!login.status.success());
    assert!(
        stderr(&login).contains("nothing here to swap"),
        "{}",
        stderr(&login)
    );
    assert!(!r.sessions().exists());
}

/// An ID token Cursor mints for an agent of a team: `exp` in 2099, so the cache keeps it.
#[cfg(unix)]
const TEAM_TOKEN: &str =
    "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjQwNzA5MDg4MDAsInRlYW1faWQiOiJ0ZWFtXzEifQ.signature";

/// One answer of Cursor's fake socket.
#[cfg(unix)]
#[derive(Clone)]
struct Answer {
    status: u16,
    /// Header lines, each ending `\r\n`.
    headers: &'static str,
    body: String,
}

#[cfg(unix)]
impl Answer {
    /// 200, with `token` and `expires_at` as Cursor answers them.
    fn token(token: &str) -> Answer {
        Answer {
            status: 200,
            headers: "",
            body: format!(r#"{{"token":"{token}","expires_at":4070908800}}"#),
        }
    }

    /// `status`, with `{"error": code}`.
    fn error(status: u16, headers: &'static str, code: &str) -> Answer {
        Answer {
            status,
            headers,
            body: format!(
                r#"{{"error":"{code}","usage":"POST /v1/tokens/oidc {{\"aud\":\"...\"}}"}}"#
            ),
        }
    }
}

/// A request read whole: its head, and its body by `Content-Length`.
#[cfg(unix)]
fn read_request(stream: &mut std::os::unix::net::UnixStream) -> String {
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if body.len() >= length {
                return text;
            }
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return String::from_utf8_lossy(&seen).into_owned(),
            Ok(n) => seen.extend_from_slice(&buf[..n]),
        }
    }
}

/// Whether a request is one Cursor's socket takes: a POST to `/v1/tokens/oidc` with a JSON
/// content type and a body that names `aud`.
#[cfg(unix)]
fn as_cursor_takes(request: &str) -> bool {
    let Some((head, body)) = request.split_once("\r\n\r\n") else {
        return false;
    };
    let json = head.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("content-type")
                && value.trim().starts_with("application/json")
        })
    });
    head.starts_with("POST /v1/tokens/oidc ")
        && json
        && serde_json::from_str::<Value>(body).is_ok_and(|v| v["aud"].is_string())
}

/// A unix socket that answers Cursor's `POST /v1/tokens/oidc` as Cursor does: 400 `invalid_json`
/// to a request it doesn't take (`as_cursor_takes`), else the next of `answers`, the last over
/// and over. With `hold`, the first request's answer waits until another connection comes, or
/// 2 s pass, so that processes that don't wait their turn ask more than once. What each request
/// asked.
#[cfg(unix)]
fn cursor_socket_answering(
    dir: &Path,
    answers: Vec<Answer>,
    hold: bool,
) -> (PathBuf, std::sync::mpsc::Receiver<String>) {
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Condvar, Mutex};
    let path = dir.join("cursor.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let connections = Arc::new((Mutex::new(0usize), Condvar::new()));
    let answers = Arc::new(Mutex::new(std::collections::VecDeque::from(answers)));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let nth = {
                let mut count = connections.0.lock().unwrap();
                *count += 1;
                connections.1.notify_all();
                *count
            };
            let (tx, connections, answers) = (tx.clone(), connections.clone(), answers.clone());
            std::thread::spawn(move || {
                let request = read_request(&mut stream);
                let _ = tx.send(request.clone());
                if hold && nth == 1 {
                    let count = connections.0.lock().unwrap();
                    let _ = connections
                        .1
                        .wait_timeout_while(count, std::time::Duration::from_secs(2), |n| *n == 1)
                        .unwrap();
                }
                let answer = if as_cursor_takes(&request) {
                    let mut answers = answers.lock().unwrap();
                    if answers.len() > 1 {
                        answers.pop_front().unwrap()
                    } else {
                        answers.front().cloned().unwrap()
                    }
                } else {
                    Answer::error(400, "", "invalid_json")
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {} X\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    answer.status,
                    answer.headers,
                    answer.body.len(),
                    answer.body
                );
            });
        }
    });
    (path, rx)
}

/// Cursor's socket answering `token`, each request.
#[cfg(unix)]
fn cursor_socket(dir: &Path, token: &str) -> (PathBuf, std::sync::mpsc::Receiver<String>) {
    cursor_socket_answering(dir, vec![Answer::token(token)], false)
}

// covers: C-142
#[cfg(unix)]
#[test]
fn a_cursor_cloud_agent_gets_a_session_by_itself_and_keeps_it() {
    const ID_TOKEN: &str = TEAM_TOKEN;
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket(&r.root, ID_TOKEN);
    let socket = socket.to_str().unwrap().to_string();
    let origin = r.origin();
    // The repository names a backend on hushrun's host.
    let vars = [
        ("CURSOR_AGENT_SOCKET", socket.as_str()),
        ("CI", "true"),
        ("HUSHRUN_HOST", origin.as_str()),
    ];
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    let request = asked.recv().unwrap();
    assert!(request.starts_with("POST /v1/tokens/oidc"), "{request}");
    assert!(
        request.ends_with(&format!(r#"{{"aud":"{}"}}"#, r.origin())),
        "{request}"
    );
    assert_eq!(fake.sessions()[0].0, ID_TOKEN);
    assert_eq!(
        posts(&fake),
        [(
            Some(format!("Bearer {}", FakeResults::SESSION_TOKEN)),
            false
        )],
        "{}",
        stderr(&run)
    );
    // The next run reads the saved session: no new token, no new session.
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(fake.sessions().len(), 1);
    assert!(asked.try_recv().is_err());
}

/// GitHub's ID token endpoint: answers `{"value": token}`; what each request asked.
fn github_endpoint(token: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/token?api-version=2.0",
        listener.local_addr().unwrap()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            let body = format!(r#"{{"value":"{token}"}}"#);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, rx)
}

// covers: C-142
#[test]
fn copilots_setup_step_and_its_sandbox_swap_the_jobs_id_token_for_a_session() {
    const ID_TOKEN: &str = "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjQwNzA5MDg4MDB9.github";
    let (url, asked) = github_endpoint(ID_TOKEN);
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // In the agent's job, as hushrun knows it: the ID token is set aside for this only.
    let vars = [
        ("COPILOT_AGENT_SESSION_ID", "s-1"),
        ("GITHUB_ACTIONS", "true"),
        ("CI", "true"),
        ("ACTIONS_ID_TOKEN_REQUEST_URL", url.as_str()),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "request-token"),
    ];
    let login = r.hushrun(&["login", "--session", &r.backend], &vars);
    assert!(login.status.success(), "{}", stderr(&login));
    let request = asked.recv().unwrap();
    assert!(
        request.contains("authorization: bearer request-token")
            || request.contains("Authorization: bearer request-token")
            || request
                .to_ascii_lowercase()
                .contains("bearer request-token"),
        "{request}"
    );
    assert_eq!(fake.sessions()[0].0, ID_TOKEN);
    // Its run records with the session, never with the job's ID token.
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        posts(&fake),
        [(
            Some(format!("Bearer {}", FakeResults::SESSION_TOKEN)),
            false
        )],
        "{}",
        stderr(&run)
    );
}

// covers: C-143
#[test]
fn a_result_the_backend_couldnt_take_waits_skips_here_and_goes_with_the_next_run() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The run does its own work here (C-172): where it leaves a process behind, that process
    // sends what waited, and the run says nothing of it.
    let vars = [
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::SESSION_TOKEN),
        ("HUSHRUN_DETACH", "off"),
    ];
    let unit = ["run", "unit", "--", "git", "--version"];
    // The server fails the record: the result waits on this machine.
    fake.answer("POST", "v0/results", 503, serde_json::json!({}), 4);
    let run = r.hushrun(&unit, &vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("the result waits on this machine"),
        "{}",
        stderr(&run)
    );
    let outbox = r.root.join("cache/outbox");
    let entries: Vec<Value> = std::fs::read_dir(&outbox)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap())
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["state"], "pending");
    assert!(fake.recorded().is_empty());

    // The next run sends it first; with the server failing its lookup, this machine's pass skips.
    fake.answer("GET", "v0/results", 503, serde_json::json!({}), 4);
    let run = r.hushrun(&unit, &vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("sent 1 result that waited on this machine"),
        "{}",
        stderr(&run)
    );
    assert!(stderr(&run).contains("skipped"), "{}", stderr(&run));
    let passes = fake
        .recorded()
        .iter()
        .filter(|r| r["result"] == "pass")
        .count();
    assert_eq!(passes, 1, "{:?}", fake.recorded());
    // One file a key and server, `<key>-<server>.json`; once the server took the pass it is
    // this machine's own (C-171), and its entry is gone.
    let key = entries[0]["key"].as_str().unwrap();
    let named = |dir: &Path| {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{key}-"))
            })
    };
    assert!(!named(&outbox));
    assert!(named(&r.root.join("cache/passes")));

    // Nothing waits now; and in CI nothing is kept at all.
    let flush = r.hushrun(&["flush", "--format", "json"], &vars);
    let json: Value = serde_json::from_slice(&flush.stdout).unwrap();
    assert_eq!(json["waiting"], 0, "{json}");
    assert_eq!(json["sent"], 0, "{json}");
    fake.answer("POST", "v0/results", 503, serde_json::json!({}), 10);
    let ci = r.hushrun(
        &["run", "unit", "--force", "--", "git", "--version"],
        &[
            ("HUSHRUN_BACKEND", r.backend.as_str()),
            ("HUSHRUN_TOKEN", FakeResults::TOKEN),
            ("CI", "true"),
        ],
    );
    assert!(
        !stderr(&ci).contains("waits on this machine"),
        "{}",
        stderr(&ci)
    );
}

// covers: C-13, C-142
#[cfg(unix)]
#[test]
fn a_backend_a_repositorys_file_chose_gets_no_sandbox_credential_for_a_session() {
    const ID_TOKEN: &str = TEAM_TOKEN;
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket(&r.root, ID_TOKEN);
    let socket = socket.to_str().unwrap().to_string();
    // package.json names a server that isn't hushrun's host, nor named by the environment.
    let vars = [
        ("CURSOR_AGENT_SOCKET", socket.as_str()),
        ("CI", "true"),
        ("HUSHRUN_TOKEN", FakeResults::BEARER_TOKEN),
    ];
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(fake.sessions().is_empty(), "{:?}", fake.sessions());
    assert!(asked.try_recv().is_err(), "Cursor's socket wasn't asked");
    assert!(
        fake.requests().iter().all(|seen| !seen
            .authorization
            .as_deref()
            .is_some_and(|a| a.contains(FakeResults::BEARER_TOKEN) || a.contains(ID_TOKEN))),
        "{:?}",
        fake.requests()
    );
    // Nor does login --session take it there unless someone names it.
    let login = r.hushrun(&["login", "--session"], &vars);
    assert_eq!(login.status.code(), Some(2), "{}", stderr(&login));
    assert!(
        stderr(&login).contains("isn't on hushrun's host"),
        "{}",
        stderr(&login)
    );
    assert!(fake.sessions().is_empty());
    // HUSHRUN_AGENT, which holds a key, is never swapped.
    let login = r.hushrun(
        &["login", "--session", &r.backend],
        &[("HUSHRUN_AGENT", "hushrun_agent_v1_not-a-real-string")],
    );
    assert!(!login.status.success());
    assert!(fake.sessions().is_empty());
}

// covers: C-144
#[test]
fn what_fetch_kept_skips_a_check_once_the_backend_is_out_of_reach() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    std::fs::write(
        r.repo.join("package.json"),
        format!(
            r#"{{"name": "shop", "scripts": {{"test": "hushrun run unit -- git --version"}}, "hushrun": {{"backend": "{}"}}}}"#,
            r.backend
        ),
    )
    .unwrap();
    git::commit_all(&r.repo, "scripts");
    let vars = [
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_TOKEN", FakeResults::SESSION_TOKEN),
    ];
    // Another machine passed it.
    let other = r.root.join("other-cache");
    let unit = ["run", "unit", "--", "git", "--version"];
    let mut with_other: Vec<(&str, &str)> = vars.to_vec();
    with_other.push(("HUSHRUN_CACHE_DIR", other.to_str().unwrap()));
    let run = r.hushrun(&unit, &with_other);
    assert!(run.status.success(), "{}", stderr(&run));
    // Setup fetches, then the network goes.
    let fetch = r.hushrun(&["fetch"], &vars);
    assert!(fetch.status.success(), "{}", stderr(&fetch));
    assert!(
        stderr(&fetch).contains("1 of 1 checks have a newest result"),
        "{}",
        stderr(&fetch)
    );
    fake.answer("GET", "v0/results", 503, serde_json::json!({}), 4);
    let run = r.hushrun(&unit, &vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(stderr(&run).contains("skipped"), "{}", stderr(&run));
    // `build fetch` still works as it did.
    let build = r.hushrun(&["build", "fetch", "--help"], &vars);
    assert!(build.status.success());
}

/// What doctor's `--format json` says of `check`: each `(status, detail)`.
fn checks(doctor: &Output, check: &str) -> Vec<(String, String)> {
    let json: Value = serde_json::from_slice(&doctor.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&doctor.stdout)));
    json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["check"] == check)
        .map(|c| {
            (
                c["status"].as_str().unwrap().to_string(),
                c["detail"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Whether `text` tells an agent in a hosted sandbox to sign in, or to set `HUSHRUN_TOKEN`.
fn says_sign_in(text: &str) -> bool {
    text.contains("hushrun login") || text.contains("HUSHRUN_TOKEN")
}

// covers: C-140, C-142
#[cfg(unix)]
#[test]
fn a_cursor_agent_with_no_linked_team_is_told_what_cursor_and_the_server_said() {
    const ID_TOKEN: &str = TEAM_TOKEN;
    const UNLINKED: &str = "Cursor team team_1 isn't linked to acme: an owner or admin links it on the dashboard's Agents page";
    let fake = FakeResults::start();
    fake.answer(
        "POST",
        "v0/sessions",
        403,
        serde_json::json!({"error": {"code": "forbidden", "message": UNLINKED}}),
        100,
    );
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket(&r.root, ID_TOKEN);
    let socket = socket.to_str().unwrap().to_string();
    // As in Cursor's sandbox: its markers, no CI, and the org named by the environment.
    let vars = [
        ("CURSOR_AGENT", "1"),
        ("CURSOR_AGENT_SOCKET", socket.as_str()),
        ("HUSHRUN_BACKEND", r.backend.as_str()),
    ];

    // whoami: what was asked, what the server answered, and what links the team.
    let whoami = r.hushrun(&["whoami"], &vars);
    let said = String::from_utf8_lossy(&whoami.stdout).into_owned();
    assert!(
        asked.try_recv().is_ok(),
        "Cursor's socket was asked: {said}"
    );
    assert!(said.contains(UNLINKED), "{said}");
    assert!(said.contains("CURSOR_AGENT_SOCKET"), "{said}");
    assert!(!says_sign_in(&said), "{said}");

    // doctor: no credential is a warning with the platform's fix, and nothing is shared.
    let doctor = r.hushrun(&["doctor", "--format", "json"], &vars);
    let all = String::from_utf8_lossy(&doctor.stdout).into_owned();
    assert!(!says_sign_in(&all), "{all}");
    let ci = checks(&doctor, "ci");
    assert_eq!(
        ci[0].1, "local run (not CI): Cursor cloud agents' sandbox",
        "{all}"
    );
    let credential = &checks(&doctor, "credential")[0];
    assert_eq!(credential.0, "warning", "{all}");
    assert!(credential.1.contains(UNLINKED), "{all}");
    assert!(credential.1.contains("Agents page"), "{all}");
    let results = &checks(&doctor, "results")[0];
    assert_eq!(results.0, "warning", "{all}");
    let shared = &checks(&doctor, "shared")[0];
    assert_eq!(shared.0, "warning", "{all}");
    assert!(shared.1.starts_with("nothing"), "{all}");

    // run: the check runs, records nothing, and says why in the same words.
    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(stderr(&run).contains(UNLINKED), "{}", stderr(&run));
    assert!(!says_sign_in(&stderr(&run)), "{}", stderr(&run));
    assert!(fake.recorded().is_empty());
    // login --session shows the server's refusal, once.
    let login = r.hushrun(&["login", "--session", &r.backend], &vars);
    assert!(!login.status.success());
    assert_eq!(
        stderr(&login).matches(UNLINKED).count(),
        1,
        "{}",
        stderr(&login)
    );

    // A socket that doesn't answer is kept and shown too.
    let gone = r.root.join("gone.sock");
    let cache = r.root.join("other-cache");
    let vars = [
        ("CURSOR_AGENT", "1"),
        ("CURSOR_AGENT_SOCKET", gone.to_str().unwrap()),
        ("HUSHRUN_BACKEND", r.backend.as_str()),
        ("HUSHRUN_CACHE_DIR", cache.to_str().unwrap()),
    ];
    let whoami = r.hushrun(&["whoami"], &vars);
    let said = String::from_utf8_lossy(&whoami.stdout).into_owned();
    assert!(said.contains("Cursor's socket"), "{said}");
    assert!(!says_sign_in(&said), "{said}");
}

// covers: C-141
#[test]
fn a_hosted_sandbox_with_no_credential_is_told_its_platforms_credential() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let vars = [
        ("CLAUDE_CODE_REMOTE", "true"),
        ("CLAUDECODE", "1"),
        ("HUSHRUN_BACKEND", r.backend.as_str()),
    ];
    let whoami = r.hushrun(&["whoami"], &vars);
    let said = String::from_utf8_lossy(&whoami.stdout).into_owned();
    assert!(said.contains("HUSHRUN_AGENT"), "{said}");
    assert!(!says_sign_in(&said), "{said}");
    let run = r.run(&vars);
    assert!(stderr(&run).contains("HUSHRUN_AGENT"), "{}", stderr(&run));
    assert!(!says_sign_in(&stderr(&run)), "{}", stderr(&run));
    // On a person's machine, signing in is still what it says.
    let whoami = r.hushrun(&["whoami"], &[("HUSHRUN_BACKEND", r.backend.as_str())]);
    assert!(says_sign_in(&String::from_utf8_lossy(&whoami.stdout)));
}

/// Each `POST {base}/v0/sessions` the fake got, whatever it answered.
#[cfg(unix)]
fn session_posts(fake: &FakeResults) -> usize {
    fake.raw_requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("/v0/sessions"))
        .count()
}

/// As in Cursor's sandbox: its markers, no CI, and the org named by the environment.
#[cfg(unix)]
fn in_cursor<'a>(r: &'a Repo, socket: &'a str) -> [(&'a str, &'a str); 3] {
    [
        ("CURSOR_AGENT", "1"),
        ("CURSOR_AGENT_SOCKET", socket),
        ("HUSHRUN_BACKEND", r.backend.as_str()),
    ]
}

// covers: C-142
#[cfg(unix)]
#[test]
fn the_code_cursors_socket_answers_an_error_with_is_in_doctors_credential_line() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) =
        cursor_socket_answering(&r.root, vec![Answer::error(400, "", "invalid_aud")], false);
    let socket = socket.to_str().unwrap().to_string();
    let doctor = r.hushrun(&["doctor", "--format", "json"], &in_cursor(&r, &socket));
    let all = String::from_utf8_lossy(&doctor.stdout).into_owned();
    let credential = &checks(&doctor, "credential")[0];
    assert_eq!(credential.0, "warning", "{all}");
    assert!(
        credential
            .1
            .contains("Cursor's socket answered 400 (invalid_aud) for an ID token"),
        "{all}"
    );
    // The code alone: nothing else of the body.
    assert!(!all.contains("usage"), "{all}");
    // A 400 is not asked again.
    assert_eq!(asked.try_iter().count(), 1);
    assert_eq!(session_posts(&fake), 0);
}

// covers: C-142
#[cfg(unix)]
#[test]
fn a_429_from_cursors_socket_is_asked_again_after_its_retry_after() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket_answering(
        &r.root,
        vec![
            Answer::error(429, "Retry-After: 1\r\n", "rate_limited"),
            Answer::token(TEAM_TOKEN),
        ],
        false,
    );
    let socket = socket.to_str().unwrap().to_string();
    let run = r.run(&in_cursor(&r, &socket));
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(asked.try_iter().count(), 2, "{}", stderr(&run));
    assert_eq!(fake.sessions().len(), 1, "{}", stderr(&run));
    assert_eq!(fake.sessions()[0].0, TEAM_TOKEN);
    assert_eq!(
        posts(&fake),
        [(
            Some(format!("Bearer {}", FakeResults::SESSION_TOKEN)),
            false
        )],
        "{}",
        stderr(&run)
    );
}

// covers: C-142
#[cfg(unix)]
#[test]
fn runs_started_together_in_a_cursor_agent_mint_once_and_make_one_session() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The first answer waits for a second request, or 2 s: runs that don't wait their turn ask
    // again meanwhile.
    let (socket, asked) = cursor_socket_answering(&r.root, vec![Answer::token(TEAM_TOKEN)], true);
    let socket = socket.to_str().unwrap().to_string();
    let vars = in_cursor(&r, &socket);
    let runs: Vec<_> = (0..12)
        .map(|_| {
            r.command(&["run", "unit", "--force", "--", "git", "--version"], &vars)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for run in runs {
        let run = run.wait_with_output().unwrap();
        assert!(run.status.success(), "{}", stderr(&run));
    }
    assert_eq!(
        asked.try_iter().count(),
        1,
        "one request to Cursor's socket"
    );
    assert_eq!(session_posts(&fake), 1, "{:?}", fake.sessions());
    assert_eq!(posts(&fake).len(), 12);
    assert!(posts(&fake).iter().all(|(bearer, signed)| {
        bearer.as_deref() == Some(&format!("Bearer {}", FakeResults::SESSION_TOKEN)) && !signed
    }));
}

// covers: C-142
#[cfg(unix)]
#[test]
fn sessions_asked_for_together_share_one_id_token() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket_answering(&r.root, vec![Answer::token(TEAM_TOKEN)], true);
    let socket = socket.to_str().unwrap().to_string();
    let logins: Vec<_> = (0..12)
        .map(|_| {
            r.command(
                &["login", "--session", &r.backend],
                &[("CURSOR_AGENT_SOCKET", socket.as_str())],
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
        })
        .collect();
    for login in logins {
        let login = login.wait_with_output().unwrap();
        assert!(login.status.success(), "{}", stderr(&login));
    }
    // Each login makes its session, all with the one ID token.
    assert_eq!(
        asked.try_iter().count(),
        1,
        "one request to Cursor's socket"
    );
    assert_eq!(fake.sessions().len(), 12);
    assert!(
        fake.sessions()
            .iter()
            .all(|(bearer, _)| bearer == TEAM_TOKEN)
    );
}

// covers: C-140, C-142
#[cfg(unix)]
#[test]
fn a_cursor_id_token_that_names_no_team_is_said_so_and_never_sent() {
    // A personal account's token: claims, but no team_id.
    // In pieces, so that a scanner for secrets doesn't take this made-up token for a real one.
    const PERSONAL: &str = concat!(
        "eyJhbGciOiJSUzI1NiJ9",
        ".",
        "eyJleHAiOjQwNzA5MDg4MDAsImlzcyI6Imh0dHBzOi8vYXBpLmN1cnNvci5jb20iLCJyZXBvX3VybCI6Imh0dHBzOi8vZ2l0aHViLmNvbS9hY21lL3Nob3AiLCJvd25lcl9lbWFpbCI6ImFAYi5jIn0",
        ".",
        "personalsig",
    );
    const WORDS: &str = "Cursor's ID token names no team, so a personal Cursor account can't be linked: a person stores the string `hushrun token create --agent cursor` prints as the secret HUSHRUN_AGENT";
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (socket, asked) = cursor_socket(&r.root, PERSONAL);
    let socket = socket.to_str().unwrap().to_string();
    let vars = in_cursor(&r, &socket);

    let doctor = r.hushrun(&["doctor", "--format", "json"], &vars);
    let all = String::from_utf8_lossy(&doctor.stdout).into_owned();
    let credential = &checks(&doctor, "credential")[0];
    assert_eq!(credential.0, "warning", "{all}");
    assert!(credential.1.contains(WORDS), "{all}");
    assert!(!says_sign_in(&all), "{all}");
    // Neither the token nor a claim's value is shown.
    for secret in [PERSONAL, "a@b.c", "personalsig"] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }

    let whoami = r.hushrun(&["whoami"], &vars);
    let said = String::from_utf8_lossy(&whoami.stdout).into_owned();
    assert!(said.contains(WORDS), "{said}");

    let run = r.run(&vars);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(stderr(&run).contains(WORDS), "{}", stderr(&run));
    assert!(fake.recorded().is_empty());

    let login = r.hushrun(&["login", "--session", &r.backend], &vars);
    assert!(!login.status.success());
    assert!(stderr(&login).contains(WORDS), "{}", stderr(&login));
    assert!(!stderr(&login).contains(PERSONAL), "{}", stderr(&login));

    // The server was never asked; Cursor's socket once, its token cached.
    assert_eq!(session_posts(&fake), 0, "{:?}", fake.raw_requests());
    assert_eq!(asked.try_iter().count(), 1);
}
