//! What `hushrun run NAME -- COMMAND` remembers: one result per run of a check's command on
//! some content, in a backend that only appends.
//!
//! A run's key is the SHA-256 of what decides whether it can stand in for another: the check's
//! name, its command, the directory it ran in (relative to the repository root), the scope's
//! source digest, \[ADR 0037\] those of what the scope declares outside the repository and
//! \[ADR 0045\] the rule `hushrun.yaml` gives the check. The machine and the CI provider aren't
//! part of it, so a pass on a laptop and a run in CI on the same files share a key.
//!
//! The backend is a server that speaks the results protocol, `hushrun-results/v0`, at an org's
//! URL such as `https://host/o/acme`, or, when none is configured, a directory in hushrun's
//! cache, which only this machine reads:
//!
//! - `GET {base}/v0/results/{key}`: `{"result": …}`, the newest result for the key's 64 hex
//!   characters, or `{"result": null}`, with `"ciOnly": true` when the server answered from CI's
//!   results only; \[ADR 0049\] with `?job=<job>[&variant=<key>]`, the newest that counts in that
//!   job, which a server from before the query ignores;
//! - `POST {base}/v0/results/{key}`: records one; \[ADR 0032\] a server may refuse it for the
//!   org's plan (402 `quota_exceeded`), and the result then isn't recorded;
//! - `GET {base}/v0`: the protocol, the org, and who the caller is to it;
//! - \[ADR 0032\] `GET {base}/v0/usage`, optional: the org's plan and this period's recorded
//!   checks, for `hushrun repository usage`.
//!
//! Requests carry `HUSHRUN_TOKEN` when `HUSHRUN_BACKEND` names the backend, else the token
//! `hushrun login` saved for the host, else in GitHub Actions an ID token whose audience is the
//! base URL. A backend that the repository's `package.json` or `hushrun.yaml` names never gets
//! `HUSHRUN_TOKEN`, so a change to a file in the repository can't send a CI secret elsewhere; except an agent
//! token (`hra_…`) when that backend is on hushrun's host, which the environment names and the
//! repository can't (ADR 0027). \[ADR 0046\] `HUSHRUN_AGENT` names the backend and its token
//! together, and that token goes to that backend's origin and nowhere else.
//!
//! \[ADR 0067\] [`Backend::select`] alone decides whether results are shared, stay on this machine
//! or are off: outside CI, a backend the repository's files name that nothing here has a
//! credential for at all is this machine's directory, until someone signs in; and in CI, where a
//! runner's directory is shared with no one and a cache of it could be forged, the directory is
//! off. This machine's directory forgets a run 30 days after it ([`Backend::sweep`]).
//!
//! \[ADR 0052\] In GitHub Actions with none of these, as in a pull request from a fork, which
//! GitHub gives no ID token, a lookup asks as the repository's CI, `?as=ci&repository=` of
//! `GITHUB_REPOSITORY`, with no credential: a server answers it for a public repository in its
//! open-source program, from what that repository's CI recorded. Such a run records nothing, and
//! sends no `POST`.
//!
//! \[ADR 0028, amended 2026-10-28\] A result recorded with a person's or an agent's token always
//! carries the signature of a machine (`Hushrun-Signature`): a person's, registered at sign-in,
//! or the agent's, the key `hushrun token create --agent` made with its token, which the
//! environment names. Without a key, the result isn't sent, and the run says what to do; a
//! server's 401 `machine_required` or `machine_unknown` says the same. CI's ID tokens never sign.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::json;

use hushrun_ci::Env;
use hushrun_core::counts_from::Rule;
use hushrun_core::digest::Digest;
use hushrun_core::ledger_url::LedgerUrl;
use hushrun_core::names::{CheckName, ScopeName};
use hushrun_core::policy::Policy;
use hushrun_core::run::Provider;
use hushrun_core::time::Time;
use hushrun_ledger::{
    FileLedger, HttpLedger, Ledger, LedgerError, OidcEndpoint, Options, Quota, Secret,
};

use crate::credentials::Credentials;
use crate::hosted;

/// Changing it gives every run a new key, so no earlier result counts.
const KEY_SCHEMA: &str = "hushrun.run-key/v0";

/// \[ADR 0052\] Why a GitHub Actions job with no credential records nothing, as a server would say
/// it, for the job's own repository.
pub const NO_ID_TOKEN: &str = "no token: give the job `permissions: id-token: write`";

/// \[C-12\] What a lookup of results sends besides its key: the query and headers every key of one
/// lookup is asked with, whether it asks one key (`GET {base}/v0/results/{key}`) or several (`POST
/// {base}/v0/lookup`), and whether what this machine keeps may answer it out of reach (C-143).
struct Asking {
    query: Option<String>,
    headers: Vec<(&'static str, String)>,
    /// \[ADR 0142\] What this machine keeps answers it while the server is out of reach.
    offline: bool,
}

impl Asking {
    fn of(server: &Server, query: Option<String>, for_ci: bool) -> Asking {
        // \[ADR 0052\] With no credential, as the repository's CI, unless it asks so already.
        let query = match (&server.reads_as, query) {
            (Some(repository), query)
                if !query.as_deref().is_some_and(|q| q.starts_with("as=ci&")) =>
            {
                let asked = format!("as=ci&repository={}", query_value(repository));
                Some(match query {
                    Some(query) => format!("{asked}&{query}"),
                    None => asked,
                })
            }
            (_, query) => query,
        };
        // B-31: a person's or an agent's token in CI says so, and names its repository,
        // so the answer's `Hushrun-Build` is CI's and not the token's. \[ADR 0210\] Outside CI, a
        // lookup names the repository too, so the server says whether it is in watch mode
        // (C-210).
        let says_ci = server.says_ci();
        let query = match (server.ci_repository.borrow().as_deref(), query) {
            (Some(repository), query)
                if (says_ci || !server.in_ci)
                    && !query.as_deref().is_some_and(|q| q.contains("repository=")) =>
            {
                let named = format!("repository={}", query_value(repository));
                Some(match query {
                    Some(query) => format!("{query}&{named}"),
                    None => named,
                })
            }
            (_, query) => query,
        };
        // \[ADR 0142\] What this machine keeps answers no lookup of CI's results (C-143).
        let offline = !server.in_ci
            && !for_ci
            && server.reads_as.is_none()
            && !query
                .as_deref()
                .is_some_and(|q| q.split('&').any(|p| p == "as=ci"));
        let mut headers = Vec::new();
        if says_ci {
            headers.push((hushrun_core::blocks::CI_HEADER, "1".to_string()));
        }
        // B-48: a GitLab job's ID token beside the token that is the lookup's bearer, so
        // the answer's `Hushrun-Build` is CI's for the job's project.
        if let (Some(_), Some(token)) = (&server.token, server.gitlab_id_token()) {
            headers.push((hushrun_core::blocks::ID_TOKEN_HEADER, token.text().into()));
        }
        Asking {
            query,
            headers,
            offline,
        }
    }
}

/// When a lookup was sent: for this machine's own pass (C-171) and the wait a run set (C-174).
struct Asked {
    at_ms: i64,
    at: std::time::Instant,
}

impl Asked {
    fn now() -> Asked {
        Asked {
            at_ms: crate::outbox::now_ms(),
            at: std::time::Instant::now(),
        }
    }
}

/// \[C-12\] The one reading of a server's answer about one key, `answer` being what `GET
/// {base}/v0/results/{key}` answered, or what a batch lookup answered of that key in the same
/// shape: the newest result, kept fetched (C-144) and told to this machine's own pass (C-171); or,
/// out of reach, what this machine keeps (C-143).
fn read_newest(
    server: &Server,
    key: &Digest,
    answer: Result<(u16, Vec<u8>), LedgerError>,
    asking: &Asking,
    asked: &Asked,
    for_job: bool,
    counts: &dyn Fn(&RunResult) -> bool,
) -> anyhow::Result<Latest> {
    let offline = asking.offline;
    let asked_at = asked.at_ms;
    if match &answer {
        Err(LedgerError::Unavailable(_)) => true,
        Ok((status, _)) => {
            (retryable(*status) && *status != 429) || matches!(status, 401 | 403 | 407)
        }
        Err(_) => false,
    } {
        LOOKUP_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let (status, body) = match answer {
        Ok(answer) => answer,
        // \[ADR 0142\] Out of reach: what this machine passed and keeps for it (C-143).
        Err(LedgerError::Unavailable(why)) if offline => {
            // \[ADR 0174\] Given up for the wait a run set, not out of reach.
            let gave_up = server
                .wait
                .get()
                .is_some_and(|(wait, _)| asked.at.elapsed() >= wait);
            server.gave_up.set(gave_up);
            let kept = kept_here(key, &server.base, counts, !gave_up);
            match kept {
                Some(result) => {
                    return Ok(Latest {
                        result: Some(result),
                        ci_only: false,
                        recorded_by: Some("this machine".into()),
                        for_job,
                        ..Latest::default()
                    });
                }
                None => return Err(plain(LedgerError::Unavailable(why))),
            }
        }
        Err(err) => return Err(plain(err)),
    };
    // \[ADR 0142\] A server that fails is as out of reach (C-143).
    if retryable(status)
        && status != 429
        && offline
        && let Some(result) = kept_here(key, &server.base, counts, true)
    {
        return Ok(Latest {
            result: Some(result),
            ci_only: false,
            recorded_by: Some("this machine".into()),
            for_job,
            ..Latest::default()
        });
    }
    if status != 200 {
        return Err(server.refused(status, &body, "reading the newest result"));
    }
    if server.reads_as.is_some() {
        server.answered.set(true);
    }
    #[derive(Deserialize)]
    struct Newest {
        result: Option<serde_json::Value>,
        #[serde(default, rename = "ciOnly")]
        ci_only: bool,
        #[serde(default, rename = "recordedBy")]
        recorded_by: Option<String>,
        #[serde(default, rename = "forJob")]
        for_job: bool,
        /// \[ADR 0194\] How long the repository's checks take, as the server says (C-12).
        #[serde(default, rename = "checkTimes")]
        check_times: Option<serde_json::Value>,
        /// \[ADR 0210\] Watch mode is on for the repository: no result is reused (C-210).
        #[serde(default)]
        watch: bool,
        /// \[ADR 0210\] What would have been reused, in watch mode.
        #[serde(default, rename = "wouldReuse")]
        would_reuse: Option<serde_json::Value>,
    }
    let newest: Newest = serde_json::from_slice(&body)
        .map_err(|e| anyhow!("{}: the answer isn't a result: {e}", server.base))?;
    let reads = |value: Option<serde_json::Value>| {
        value
            .and_then(|value| serde_json::from_value::<RunResult>(value).ok())
            .filter(|result| result.schema == RESULT_SCHEMA && result.result != Verdict::Skip)
    };
    let result = reads(newest.result);
    // \[ADR 0210\] In watch mode nothing is reused, whatever the answer holds (C-210).
    let (result, would_reuse) = if newest.watch {
        (None, reads(newest.would_reuse).or(result))
    } else {
        (result, None)
    };
    // \[ADR 0171\] Whatever asked, the answer is news of this machine's own pass of the
    // key, if it has one: checked again, or contested (C-171). Never in CI.
    if !server.in_ci
        && let Some(dir) = crate::passes::directory()
    {
        let said = crate::passes::Said {
            newest: result.as_ref().map(|result| result.result),
            ci_only: newest.ci_only,
            watch: newest.watch,
        };
        if let Err(err) = crate::passes::observed(&dir, key, &server.base, said, asked_at) {
            tracing::debug!("this machine's own pass wasn't updated: {err}");
        }
        // \[ADR 0210\] Whether watch mode is on, for the repository the lookup named, else the
        // one of what would have been reused (C-210).
        let repository = server
            .ci_repository
            .borrow()
            .clone()
            .or_else(|| would_reuse.as_ref().and_then(|w| w.repository.clone()));
        if let Err(err) = crate::passes::heard(
            &dir,
            &server.base,
            repository.as_deref(),
            newest.watch,
            asked_at,
        ) {
            tracing::debug!("what the server said of watch mode wasn't kept: {err}");
        }
    }
    // \[ADR 0194\] How long the check took where the result came from, and how long the
    // repository's checks take, as the server says: what a check this machine never ran waits
    // by (C-194). Never in CI.
    if !server.in_ci {
        if let Some(result) = &result
            && let Some(repository) = &result.repository
        {
            server.told.borrow_mut().push((
                repository.clone(),
                result.check.to_string(),
                result.duration_ms,
            ));
        }
        if let Some(times) = &newest.check_times {
            server.told.borrow_mut().extend(check_times(times));
        }
    }
    // \[ADR 0142\] `hushrun fetch` keeps the answers, for a sandbox whose network goes
    // (C-144). Never in CI.
    if FETCHING.load(std::sync::atomic::Ordering::Relaxed)
        && !server.in_ci
        && let (Some(result), Some(dir)) = (&result, crate::outbox::fetched_directory())
    {
        match crate::outbox::save_fetched(&dir, &server.base, key, result) {
            Ok(()) => {
                FETCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Err(err) => tracing::debug!("keeping a fetched result: {err}"),
        }
    }
    Ok(Latest {
        result,
        ci_only: newest.ci_only,
        recorded_by: newest.recorded_by,
        for_job: newest.for_job,
        watch: newest.watch,
        would_reuse,
    })
}

/// \[ADR 0194\] What a lookup's `checkTimes` says (C-12): `{"repository": "<host/owner/name>",
/// "checks": [{"check": "<name>", "durationMs": <ms>}, …]}`, each `(repository, check,
/// milliseconds)`. What doesn't read, a check whose name isn't one or a time that isn't a whole
/// number above 0, is left out; so is all of it past [`MOST_CHECK_TIMES`] checks.
fn check_times(times: &serde_json::Value) -> Vec<(String, String, u64)> {
    let Some(repository) = times["repository"]
        .as_str()
        .filter(|r| r.split('/').count() == 3)
    else {
        return Vec::new();
    };
    let Some(checks) = times["checks"].as_array() else {
        return Vec::new();
    };
    checks
        .iter()
        .take(MOST_CHECK_TIMES)
        .filter_map(|item| {
            let check = CheckName::new(item["check"].as_str()?).ok()?;
            let ms = item["durationMs"].as_u64().filter(|ms| *ms > 0)?;
            Some((repository.to_string(), check.to_string(), ms))
        })
        .collect()
}

/// \[ADR 0194\] The most checks of a `checkTimes` that are read.
const MOST_CHECK_TIMES: usize = 100;

/// \[ADR 0183\] The most keys one `POST {base}/v0/lookup` asks for (C-12).
pub const MOST_LOOKUP_KEYS: usize = 100;
/// \[ADR 0183\] The largest answer to it that is read: 100 results of 64 KiB, and room.
const MOST_LOOKUP_ANSWER: usize = 8 << 20;

/// \[ADR 0183\] Each key's answer in a `POST {base}/v0/lookup`'s `answer`, in the shape `GET
/// {base}/v0/results/{key}` answers it: the item without its `key`, with the answer's `ciOnly`,
/// `forJob` and \[ADR 0210\] `watch`, which hold for every key. `None` when it doesn't read, or doesn't answer `keys`
/// once each, in order.
fn each_answer(keys: &[Digest], answer: &[u8]) -> Option<Vec<Vec<u8>>> {
    #[derive(Deserialize)]
    struct Many {
        results: Vec<serde_json::Map<String, serde_json::Value>>,
        #[serde(default, rename = "ciOnly")]
        ci_only: bool,
        #[serde(default, rename = "forJob")]
        for_job: bool,
        /// \[ADR 0210\] Watch mode is on, for every key.
        #[serde(default)]
        watch: bool,
    }
    let many: Many = serde_json::from_slice(answer).ok()?;
    if many.results.len() != keys.len() {
        return None;
    }
    keys.iter()
        .zip(many.results)
        .map(|(key, mut item)| {
            (item.remove("key")?.as_str()? == key.hex()).then_some(())?;
            if many.ci_only {
                item.insert("ciOnly".into(), json!(true));
            }
            if many.for_job {
                item.insert("forJob".into(), json!(true));
            }
            if many.watch {
                item.insert("watch".into(), json!(true));
            }
            serde_json::to_vec(&item).ok()
        })
        .collect()
}

/// A lookup's answer (C-12).
#[derive(Debug, Default, Clone)]
pub struct Latest {
    /// The newest pass or fail recorded for the key.
    pub result: Option<RunResult>,
    /// Whether the server answered from CI's results only: the repository's setting that CI
    /// reuses only CI's results, for a CI caller (`"ciOnly": true`).
    pub ci_only: bool,
    /// \[ADR 0045\] Who recorded it, as the server says: unlike the result's own fields, no machine
    /// wrote this.
    pub recorded_by: Option<String>,
    /// \[ADR 0049\] The answer is for the job asked (`"forJob": true`): a server from before the
    /// query answers the newest for the key instead.
    pub for_job: bool,
    /// \[ADR 0210\] Watch mode is on for the repository (`"watch": true`): `result` is none,
    /// whatever the server sent, and every check runs (C-210).
    pub watch: bool,
    /// \[ADR 0210\] In watch mode, the newest pass or fail that would have been reused
    /// (`wouldReuse`), as `result` would be.
    pub would_reuse: Option<RunResult>,
}

/// The schema of a stored result.
pub const RESULT_SCHEMA: &str = "hushrun.run-result/v0";
/// Where results live in a directory: `results/v0/<key hex>/<ULID>.json`, and skips apart,
/// under `skips/v0/`, so that they never answer a lookup.
const PREFIX: &str = "results/v0";
const SKIP_PREFIX: &str = "skips/v0";
/// How many of a key's newest results a lookup reads, looking for one it can parse.
const LOOKUP_LIMIT: usize = 10;
/// A day, in milliseconds.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// \[ADR 0067\] How long this machine keeps a result or a skip, by its ULID's time.
const KEPT_FOR_MS: i64 = 30 * DAY_MS;
/// \[ADR 0067\] How often this machine sweeps its directory at most, and the file, in the directory,
/// that says when it last began to: an RFC 3339 time.
const SWEEP_EVERY_MS: i64 = DAY_MS;
const SWEPT: &str = "swept";
/// The most a server's requests may take in one run: past it, the command just runs.
const SERVER_BUDGET: Duration = Duration::from_secs(10);
/// How much of a mark `hushrun ready` reads.
const MARK_LIMIT: u64 = 1000;

/// What this machine keeps of its own last run of a key that nothing records (C-22), for
/// `hushrun ready`, which starts no tool: `<cache dir>/unrecorded/<key hex>`, absent when there
/// is nothing to say. \[ADR 0060\] [`ran_here`] makes every move, and [`mark`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// Its last run here passed, and couldn't be recorded, say for the org's plan: an empty
    /// file. Nothing recorded it, so `hushrun ready` would otherwise ask for the same run for ever.
    Unrecorded,
    /// \[ADR 0045\] Its last run here was under a rule that didn't count, pass or fail: the file
    /// holds why. `hushrun ready` starts no tool, so this is how it learns, and it stops asking.
    DidntCount(String),
}

/// How a run of a key here ended, for its mark (C-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended<'a> {
    /// Its result, or its check event, was recorded: newer than any run of its own that wasn't.
    Recorded,
    /// It passed, and nothing recorded it.
    Unrecorded,
    /// It failed, recorded or not: \[ADR 0060\] a failure here outranks an earlier pass here
    /// that nothing recorded, so `hushrun ready` asks for the run again.
    Failed,
    /// \[ADR 0045\] It ran under a rule this machine doesn't meet, pass or fail, for this reason.
    DidntCount(&'a str),
}

/// \[ADR 0060\] The one place a mark moves: what a run here that `ended` so leaves of `key`.
/// Why the mark couldn't be kept, when it couldn't. One recorded elsewhere leaves the file:
/// `hushrun ready` reads a mark only when there is no result.
pub fn ran_here(key: &Digest, ended: Ended<'_>) -> Result<(), String> {
    match ended {
        Ended::Recorded | Ended::Failed => {
            if let Some(path) = unrecorded_mark(key) {
                let _ = std::fs::remove_file(path);
            }
            Ok(())
        }
        Ended::Unrecorded => write_mark(key, ""),
        Ended::DidntCount(why) => write_mark(key, why),
    }
}

fn write_mark(key: &Digest, text: &str) -> Result<(), String> {
    let path = unrecorded_mark(key).ok_or_else(no_cache)?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|err| {
            tracing::debug!("{}: {err}", path.display());
            format!("{}: {err}", path.display())
        })
}

fn no_cache() -> String {
    "there is no cache directory".to_string()
}

/// \[ADR 0045\] Whether marks can be kept here, or why not: with no mark, `hushrun ready` could never
/// learn that a run didn't count, and would ask for it for ever.
pub fn marks_stay() -> Result<(), String> {
    let dir = crate::context::cache_dir()
        .ok_or_else(no_cache)?
        .join("unrecorded");
    std::fs::create_dir_all(&dir)
        .and_then(|()| tempfile::NamedTempFile::new_in(&dir).map(|_| ()))
        .map_err(|err| format!("{}: {err}", dir.display()))
}

/// The mark of `key`, when a run here left one. \[ADR 0045\] A reason is one line, of a length that
/// fits one, whatever the file holds, since a tool's words get into it.
pub fn mark(key: &Digest) -> Option<Mark> {
    let mut bytes = Vec::new();
    std::fs::File::open(unrecorded_mark(key)?)
        .and_then(|file| file.take(MARK_LIMIT).read_to_end(&mut bytes))
        .ok()?;
    let text: String = String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let text = text.trim();
    Some(match text.is_empty() {
        true => Mark::Unrecorded,
        false => Mark::DidntCount(text.to_string()),
    })
}

fn unrecorded_mark(key: &Digest) -> Option<PathBuf> {
    crate::context::cache_dir().map(|dir| dir.join("unrecorded").join(key.hex()))
}

/// What marks hushrun.yaml's `check` (`hushrun run CHECK`) on `scope` at `digest` as a pass that
/// wasn't recorded: a key of no command, which no `hushrun run NAME -- COMMAND` has (C-9). The
/// formula is the one a run of hushrun.yaml's checks used before 0.9, so marks made then still
/// read (ADR 0062).
pub fn ledger_check_key(
    check: &CheckName,
    scope: &ScopeName,
    digest: &Digest,
) -> anyhow::Result<Digest> {
    key(check, &[], "", scope, digest, &[], None, None, None)
}

/// \[ADR 0037\] What a scope declares outside the repository, digested: a key's and a result's
/// `external`, by path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalInput {
    pub path: String,
    pub digest: Digest,
}

/// \[ADR 0045\] Where a run happened, in E-7's shape: the platform, which every result has, and the
/// tools a rule made hushrun measure. It informs: only the key decides. A machine's own word.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEnvironment {
    pub platform: String,
    /// The version of each tool measured, by the name `counts_from` gives it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, String>,
}

/// \[ADR 0045\] The key of a run and the rule in it, as `policy` says (C-9, C-25). `hushrun run` and
/// `hushrun ready` both call this, so they can't look for a pass in different places, and a run
/// that holds this key knows the rule it has to meet.
#[allow(clippy::too_many_arguments)]
pub fn run_key(
    policy: Option<&Policy>,
    check: &CheckName,
    command: &[String],
    cwd: &str,
    scope: &ScopeName,
    digest: &Digest,
    external: &[ExternalInput],
) -> anyhow::Result<(Digest, Option<Rule>)> {
    let rule = policy
        .and_then(|policy| policy.counts_from.resolve(check, scope))
        .cloned();
    // B-67: what the run trusts of a baked store is part of what its result rests on.
    let baked = policy.and_then(|policy| policy.build_baked.key());
    // B-63: and a store the person accepts unverified, by the very bytes of its baked.json.
    let accepted = baked_say_so(&|name| hushrun_ci::var_os(name));
    let key = key(
        check,
        command,
        cwd,
        scope,
        digest,
        external,
        rule.as_ref(),
        baked.as_ref(),
        accepted.as_deref(),
    )?;
    Ok((key, rule))
}

/// B-63: what a run's key holds of a baked store the person accepts unverified
/// (`HUSHRUN_BUILD_LOWER_UNTRUSTED=1` with a store named, or at `/hushrun`): the SHA-256 of its
/// `baked.json`, or `unreadable`. A run that may reuse blocks nothing verified rests on them, so
/// its result has a key of its own, which no run without that say-so (CI's among them) finds,
/// whatever the run then decides of the store. `None` without the say-so: every key stays as it was.
pub fn baked_say_so(env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<String> {
    use hushrun_build::baked;
    if env(baked::LOWER_UNTRUSTED).is_none_or(|v| v != "1") {
        return None;
    }
    let folder = baked::named(env)?;
    Some(
        baked::baked_json_digest(&folder)
            .map_or_else(|| "unreadable".to_string(), |digest| digest.to_string()),
    )
}

/// The key of a run of `command` for `check`, started in `cwd`, on `scope` at `digest`, with what
/// the scope declares outside the repository at `external`, by path, under `rule`. A scope that
/// declares nothing and a check with no rule have the key they always had: `external` and the rule
/// are only in the key when there is one. The key holds the rule and never what a machine
/// measured, so every machine that meets the rule computes it, and `ready` needs no server for it.
/// `baked` is hushrun.yaml's `build: baked:` (B-67), in the key only when it names anything: a
/// pull request that adds a signer gets results of its own, which its base never reuses.
/// `accepted` is [`baked_say_so`]'s, in the key only when there is one.
#[allow(clippy::too_many_arguments)]
fn key(
    check: &CheckName,
    command: &[String],
    cwd: &str,
    scope: &ScopeName,
    digest: &Digest,
    external: &[ExternalInput],
    rule: Option<&Rule>,
    baked: Option<&serde_json::Value>,
    accepted: Option<&str>,
) -> anyhow::Result<Digest> {
    let mut input = json!({
        "schema": KEY_SCHEMA,
        "check": check,
        "command": command,
        "cwd": cwd,
        "scope": scope,
        "digest": digest,
    });
    if !external.is_empty() {
        input["external"] = json!(external);
    }
    if let Some(rule) = rule {
        input["counts_from"] = rule.normal();
    }
    if let Some(baked) = baked {
        input["baked"] = baked.clone();
    }
    if let Some(accepted) = accepted {
        input["baked_accepted"] = json!(accepted);
    }
    let canonical = hushrun_core::jcs::canonicalize(&input)?;
    Ok(Digest::of(canonical.as_bytes()))
}

/// How a run ended; or `Skip`, a run that didn't happen because the same code had passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    Skip,
}

/// One run, as a backend keeps it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub schema: String,
    pub check: CheckName,
    pub result: Verdict,
    pub exit_code: Option<i32>,
    pub command: Vec<String>,
    /// The directory the command ran in, relative to the repository root: `""` at the root.
    pub cwd: String,
    pub scope: ScopeName,
    pub digest: Digest,
    /// \[ADR 0037\] What the scope declares outside the repository, part of the key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<ExternalInput>,
    /// The commit checked out, when there was one. It informs; the digest decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// `host/owner/name`, for the dashboard to tell repositories apart. It informs too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub started_at: Time,
    /// How long the command ran; for a skip, how long hushrun took.
    pub duration_ms: u64,
    /// A skip's: how long the run it stood in for took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_ms: Option<u64>,
    /// Where it ran: `local`, or the CI provider.
    pub provider: Provider,
    /// \[ADR 0044\] The CI job that ran it and the system it ran on, `<job>@<platform>`, when CI
    /// names a job: whose runs its pass stands in for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// \[ADR 0049\] Which variant of its job it was, when the job has several and says which
    /// (`HUSHRUN_VARIANT`): its pass stands in for that variant's runs only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "variant"
    )]
    pub variant: Option<Variant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_url: Option<String>,
    /// The hushrun that recorded it.
    pub tool: String,
    /// Who ran it, from `HUSHRUN_INVOKED_BY` (`agent:<id>` or `human:<id>`): a label that tells
    /// a fleet's runs apart, when they share a token. It informs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoked_by: Option<String>,
    /// \[ADR 0045\] Where it ran. It informs, and a result from before this has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<RunEnvironment>,
    /// \[ADR 0048\] The summary of the test and coverage reports the run wrote (C-27); a skip's is
    /// the one of the pass it stood in for.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "summary"
    )]
    pub reports: Option<hushrun_reports::Reports>,
    /// Why it ran although a pass of its key would have skipped it: the one rule that stopped the
    /// skip, a [`RanAnyway`]'s word, or another client's. Left out when no such pass was found,
    /// and of a skip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_anyway: Option<String>,
    /// \[ADR 0068\] A run's test files, when its check's `tests` isn't off (C-10, C-33): how many
    /// it had, ran and reused, and \[ADR 0069\] why none was reused when something stopped it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "unit_counts"
    )]
    pub units: Option<crate::units::Counts>,
}

/// Why a run ran although a pass of its key would have skipped it (`ranAnyway`): what the
/// dashboard counts as runs that could have skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RanAnyway {
    /// \[ADR 0044\] The job has several variants, and the run doesn't say which it is.
    Variants,
    /// \[ADR 0049\] The job is a called workflow's, and the run can't tell which.
    Reusable,
    /// \[ADR 0047\] A later step of the job reads the check's reports (C-26).
    Reports,
    /// The pass doesn't count in this job: another job's, another variant's, or from outside CI
    /// in a job with variants (C-10).
    Rule,
    /// `--force`.
    Force,
    /// \[ADR 0210\] Watch mode is on for the repository (C-210).
    Watch,
    /// \[ADR 0044\] It runs inside another run, in a job with several variants.
    InsideRun,
    /// hushrun can't read the job.
    CantTell,
}

impl RanAnyway {
    /// The word a record says.
    pub fn word(self) -> &'static str {
        match self {
            RanAnyway::Variants => "variants",
            RanAnyway::Reusable => "reusable",
            RanAnyway::Reports => "reports",
            RanAnyway::Rule => "rule",
            RanAnyway::Force => "force",
            RanAnyway::Watch => "watch",
            RanAnyway::InsideRun => "inside-run",
            RanAnyway::CantTell => "cant-tell",
        }
    }
}

/// \[ADR 0049\] A run's variant of its job (C-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    /// `sha256:` of what tells the variant apart, as JCS writes it: what a lookup asks for.
    pub key: String,
    /// Its values, for people to read: at most 100 characters.
    pub label: String,
}

/// A result's `variant`, or none when it doesn't read as one, as another client's might not.
fn variant<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Variant>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// A result's `reports`, or none when it doesn't read as a summary, as another client's might
/// not: readers take what they know of a result (C-10), and a summary never stops a lookup.
fn summary<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<hushrun_reports::Reports>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// A result's `units`, or none when they don't read, as another client's might not.
fn unit_counts<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::units::Counts>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl RunResult {
    /// \[ADR 0044\] Whether this pass stands in for a run in the CI job `job` (C-10), `None` for a
    /// run no CI names a job for. A CI pass belongs to its job, so a job is never skipped on what
    /// another job ran on another system. A pass from before results named their job can't say
    /// whose it is, but on a CI that names none. \[ADR 0049\] In a job of several variants, a
    /// run of one, `variant` its key, counts only its own variant's CI passes: no pass from
    /// outside CI ran as any one of them (D3).
    pub fn counts_in(&self, job: Option<&str>, variant: Option<&str>) -> bool {
        let ours = self.variant.as_ref().map(|variant| variant.key.as_str());
        match (job, self.provider, self.job.as_deref()) {
            (None, ..) => true,
            (_, Provider::Local, _) => variant.is_none(),
            (Some(job), _, Some(recorded)) => recorded == job && ours == variant,
            (Some(_), provider, None) => provider == Provider::Generic && variant.is_none(),
        }
    }

    /// When the run finished.
    pub fn finished_at(&self) -> Time {
        let duration = i64::try_from(self.duration_ms).unwrap_or(i64::MAX);
        Time::from_millis(self.started_at.millis().saturating_add(duration))
            .unwrap_or(self.started_at)
    }
}

/// The prefix of an agent token, which an org admin creates for agents in sandboxes and for CI
/// outside GitHub (ADR 0027).
pub const AGENT_TOKEN_PREFIX: &str = hushrun_core::agent::TOKEN_PREFIX;

/// The prefix of personal tokens that `hushrun login` saves.
pub const USER_TOKEN_PREFIX: &str = "hru_";

/// What a person whose results no registered machine can sign does (C-18).
pub const PERSON_NEEDS_A_MACHINE: &str = "this machine isn't registered: run `hushrun login`";
/// \[ADR 0060\] What a CI job whose personal token no key it names can sign for does (C-18).
pub const CI_NEEDS_A_NAMED_KEY: &str = "in CI, a personal token's results are signed with the key the job names: set HUSHRUN_MACHINE_KEY or HUSHRUN_MACHINE_KEY_FILE";
/// What an agent whose results its token's key doesn't sign does (C-17, C-18).
pub const AGENT_NEEDS_ITS_KEY: &str =
    "set `HUSHRUN_MACHINE_KEY` to the key `hushrun token create --agent` printed";
/// \[ADR 0046\] What an agent whose string holds a key that can't sign does: `HUSHRUN_MACHINE_KEY`
/// wouldn't help, since the string wins over it.
pub const STRING_NEEDS_REPLACING: &str = "HUSHRUN_AGENT's key can't sign for its token: make a new string with `hushrun token create --agent`";

/// Where results are kept.
pub struct Backend {
    store: Store,
}

enum Store {
    /// A directory only this machine reads, where it is, and \[ADR 0067\] why results stay there.
    File(FileLedger, PathBuf, Local),
    Server(Box<Server>),
}

/// A server that speaks `hushrun-results/v0`, at an org's URL.
struct Server {
    ledger: HttpLedger,
    base: String,
    named_by: NamedBy,
    /// What goes with its requests.
    credential: Credential,
    /// \[ADR 0141\] With no credential, in a hosted sandbox: what lines say in the platform's
    /// words ([`sandbox_no_credential`]), what was tried included, in place of the server's
    /// "sign in" (C-141, C-142).
    no_credential: Option<String>,
    /// `HUSHRUN_TOKEN` is set, and this backend doesn't get it.
    withheld: bool,
    /// Why the server last refused a request, when it was for the caller (401, 403) or for
    /// writing too fast (429).
    refusal: RefCell<Option<Refusal>>,
    /// \[ADR 0028\] The personal or agent token the requests carry, to register this machine
    /// with.
    token: Option<String>,
    /// The key id the login's sign-in registered, when it did.
    signed_in_machine: Option<String>,
    /// The machine that signs its results, once found: `None` when nobody signs (CI, another
    /// server's token); an error, what to do, when a person or an agent has no key to sign with.
    machine: OnceCell<Result<Option<crate::machine::Machine>, String>>,
    /// \[ADR 0060\] Whether this is CI, where no login goes, and a person's token signs with the
    /// key the job names only.
    in_ci: bool,
    /// Whether this is GitHub Actions, where a build credential is the job's ID token or none
    /// (B-31).
    in_github: bool,
    /// \[ADR 0052\] With no credential in GitHub Actions, the repository its lookups ask as, and
    /// then it records nothing.
    reads_as: Option<String>,
    /// Whether such a lookup was answered.
    answered: Cell<bool>,
    /// B-31: the repository this run's lookups name when they say they come from CI
    /// ([`Server::says_ci`]): what the CI provider says, else what the run read
    /// ([`Backend::names_repository`]).
    ci_repository: RefCell<Option<String>>,
    /// In GitHub Actions: the ID token endpoint and the request token (B-31).
    oidc: Option<(String, String)>,
    /// B-48: in GitLab CI, what `HUSHRUN_ID_TOKEN` is for this backend; `None` elsewhere.
    gitlab: Option<crate::gitlab_job::Token>,
    /// \[C-38\] It answered 404 or 405 to a request about hints: a server from before them, which
    /// this run asks nothing more of them, and says so once.
    keeps_no_hints: Cell<bool>,
    /// \[ADR 0183\] It answered 404 or 405 to a lookup of several keys: a server from before it,
    /// which this process asks one key at a time.
    no_batch: Cell<bool>,
    /// \[ADR 0172\] It answered 404 or 405 to several results in one request: a server from
    /// before it, to which this process sends each alone.
    no_results_batch: Cell<bool>,
    /// \[ADR 0174\] The most a lookup waits for its answer now, and why, when a run set it
    /// (C-174).
    wait: Cell<Option<(Duration, WaitFor)>>,
    /// \[ADR 0174\] The last lookup was given up for that wait.
    gave_up: Cell<bool>,
    /// \[ADR 0194\] How long checks take, as the answers read since the last were kept said it,
    /// each `(repository, check, milliseconds)` (C-194): kept once a lookup is read.
    told: RefCell<Vec<(String, String, u64)>>,
}

/// Who signs the results a server records (ADR 0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signer {
    /// A personal token: this machine, registered at sign-in.
    Person,
    /// An agent token: the key made with it, which the environment names.
    Agent,
    /// CI's ID token, no token, or a token that isn't hushrun's.
    Nobody,
}

/// The credential a server's requests carry (C-13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// `HUSHRUN_TOKEN`; `agent` when it is an agent token.
    Token { agent: bool },
    /// \[ADR 0046\] The agent token in `HUSHRUN_AGENT`.
    Agent,
    /// The personal token `hushrun login` saved for the backend's origin, and its email.
    Login { email: String },
    /// A GitHub Actions ID token whose audience is the backend.
    GithubOidc,
    /// \[ADR 0141\] A session token (C-142): `HUSHRUN_TOKEN`'s, or the one `hushrun login --session`
    /// saved (`saved`). Its results carry no machine's signature.
    Session { saved: bool },
    /// \[ADR 0141\] `HUSHRUN_TOKEN` sent with no key: `HUSHRUN_AUTH=bearer` says it is a bearer
    /// agent token, or it isn't hushrun's shape in a hosted sandbox, as a placeholder the
    /// platform's network replaces is (C-141).
    Bearer,
    /// \[ADR 0141\] `HUSHRUN_AUTH=proxy`: requests carry no token, and the sandbox's network adds
    /// the credential for the backend's host (C-141).
    Proxy,
    /// No token at all.
    Nothing,
}

impl Credential {
    /// How a line names it: `acme refused HUSHRUN_TOKEN`.
    pub fn named(&self) -> &'static str {
        match self {
            Credential::Token { .. } => "HUSHRUN_TOKEN",
            Credential::Agent => hushrun_core::agent::VARIABLE,
            Credential::Login { .. } => "your login",
            Credential::GithubOidc => "this job's ID token",
            Credential::Session { saved: true } => "the session hushrun login --session saved",
            Credential::Session { saved: false } => "HUSHRUN_TOKEN, a session token",
            Credential::Bearer => "HUSHRUN_TOKEN, sent with no key",
            Credential::Proxy => "the credential this network adds (HUSHRUN_AUTH=proxy)",
            Credential::Nothing => "a request without a token",
        }
    }
}

/// Why a server refused a request, as `hushrun run` tells it (C-14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It carried no token, and the server wants one (401).
    NoToken(String),
    /// It refused the credential the request carried (401 or 403).
    Credential(String),
    /// The token wrote more than its limit allows (429).
    Limited(String),
    /// \[ADR 0032\] The org's plan records no more checks this period (402 `quota_exceeded`).
    Quota(Box<Quota>),
    /// \[ADR 0028\] A person's or an agent's result that no machine could sign, so it wasn't
    /// sent, or that the server refused for its machine (401 `machine_required`,
    /// `machine_unknown`): what to do.
    Machine(String),
    /// \[ADR 0048\] A result the server found invalid (400 `invalid`), in its words: the CLI
    /// sends none, but another server may judge a field, such as a summary (C-27), otherwise.
    Invalid(String),
}

/// \[ADR 0032\] What a backend says of the org's usage (C-19).
#[derive(Debug, Clone)]
pub enum Usage {
    /// Results stay in a directory on this machine: nothing is metered.
    Directory,
    /// The server's answer to `GET {base}/v0/usage`.
    Reported(serde_json::Value),
    /// The server doesn't report usage: it answered this status, 404 or 405.
    Unreported(u16),
}

/// Where results go, as `hushrun whoami` tells it.
#[derive(Debug, Clone)]
pub enum Place {
    /// A directory only this machine reads, and \[ADR 0067\] why results stay there.
    Directory { dir: PathBuf, local: Local },
    /// A server.
    Server {
        base: String,
        /// What named it (C-11).
        named_by: NamedBy,
        credential: Credential,
        /// `HUSHRUN_TOKEN` is set, and this backend doesn't get it.
        withheld: bool,
    },
}

/// What named the backend (C-11). It decides which tokens go with requests (C-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedBy {
    /// `HUSHRUN_BACKEND`, which lives outside the code, with the CI's other settings.
    Environment,
    /// \[ADR 0046\] The backend in `HUSHRUN_AGENT`, as much the environment's.
    Agent,
    /// `"hushrun": {"backend": …}` in the `package.json` at the repository's root.
    Repository,
    /// \[ADR 0037\] `backend:` in the `hushrun.yaml` at the repository's root. It is a file in
    /// the repository too, so it gets what package.json's gets, and nothing more (C-13).
    Policy,
    /// `hushrun login`.
    Login,
}

impl NamedBy {
    pub fn source(self) -> &'static str {
        match self {
            NamedBy::Environment => "HUSHRUN_BACKEND",
            NamedBy::Agent => hushrun_core::agent::VARIABLE,
            NamedBy::Repository => "package.json's hushrun.backend",
            NamedBy::Policy => "hushrun.yaml's backend",
            NamedBy::Login => "the backend hushrun login saved",
        }
    }
}

/// \[ADR 0067\] Why results stay on this machine (C-11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Local {
    /// Nothing names a server: no variable, no file of the repository, no login.
    Unnamed,
    /// The repository's files name `base`, `named_by` package.json or hushrun.yaml, and nothing
    /// here signs in to it: no login for it, no token that goes there, no ID token, outside CI.
    /// \[ADR 0141\] In a hosted sandbox, what lines say of it in the platform's words.
    SignedOut {
        base: String,
        named_by: NamedBy,
        no_credential: Option<String>,
    },
}

impl Local {
    /// The org the repository names, `acme` in `https://host/o/acme`, else its URL; `None` when it
    /// names none.
    pub fn org(&self) -> Option<String> {
        match self {
            Local::Unnamed => None,
            Local::SignedOut { base, .. } => {
                Some(hosted::org_of(base).unwrap_or_else(|| base.clone()))
            }
        }
    }
}

/// Why results are off (C-11): nothing is looked up, and nothing is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Off {
    /// `HUSHRUN_BACKEND` is set, and empty.
    EmptyBackend,
    /// There is no cache directory for this machine's results.
    NoCache,
    /// \[ADR 0067\] In CI, and nothing names a server: a runner's own directory is shared with no
    /// one, and whoever can write a cache CI restores could forge what it holds.
    InCi,
}

impl Off {
    /// Why, as a line ends with it.
    pub fn reason(self) -> &'static str {
        match self {
            Off::EmptyBackend => "HUSHRUN_BACKEND is empty",
            Off::NoCache => "there is no cache directory (HUSHRUN_CACHE_DIR is empty)",
            Off::InCi => {
                "in CI, nothing names a backend, and a runner's own directory isn't shared: run hushrun init to share results with CI, or set HUSHRUN_BACKEND"
            }
        }
    }
}

/// \[ADR 0067\] Where results go, as [`Backend::select`] decides it, the one place that does
/// (C-11): a server's, shared; this machine's directory, local; or nowhere, off. Every command
/// that says where results go reads it from here.
pub enum Selection {
    /// A server, or this machine's directory: [`Backend::place`] says which.
    On(Backend),
    /// Results are off.
    Off(Off),
}

/// \[ADR 0142\] Whether this command is `hushrun fetch`, whose lookups keep their answers (C-144).
static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// How many answers it kept.
static FETCHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// \[ADR 0142\] Makes this command's lookups keep their answers, as `hushrun fetch` does.
pub fn keep_fetched() {
    FETCHING.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// How many answers this command kept.
pub fn fetched_count() -> usize {
    FETCHED.load(std::sync::atomic::Ordering::Relaxed)
}

/// \[C-168\] Whether a lookup of this command's got no answer from its server, a failure (5xx,
/// 408) or a refusal (401, 403, 407): a hosted sandbox's network may refuse the backend's host.
static LOOKUP_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// \[C-168\] Whether a lookup of this command's failed, as [`LOOKUP_FAILED`] says.
pub fn lookups_failed() -> bool {
    LOOKUP_FAILED.load(std::sync::atomic::Ordering::Relaxed)
}

/// \[ADR 0142\] What this machine has for `key` from `base` while the server is out of reach:
/// a result it passed and keeps in the outbox, else what `hushrun fetch` saved (C-143, C-144).
fn kept_here(
    key: &Digest,
    base: &str,
    counts: &dyn Fn(&RunResult) -> bool,
    own: bool,
) -> Option<RunResult> {
    crate::outbox::directory()
        .and_then(|dir| crate::outbox::local(&dir, key, base, counts))
        // \[ADR 0171\] A pass the server took from this machine, and has said nothing against:
        // for a server out of reach, never for one that is only slow (C-174), which would let
        // a slow server stand in for the window C-171 sets.
        .or_else(|| {
            if !own {
                return None;
            }
            let entry = crate::passes::read(&crate::passes::directory()?, &key.hex(), base)?;
            (entry.state == crate::passes::State::Trusted && counts(&entry.result))
                .then_some(entry.result)
        })
        .or_else(|| {
            crate::outbox::fetched_directory()
                .and_then(|dir| crate::outbox::fetched(&dir, key, base, counts))
        })
}

/// \[ADR 0141\] `HUSHRUN_AUTH` (C-141): unset, `proxy` or `bearer`. A value hushrun doesn't know
/// is ignored (§10.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Auth {
    Default,
    /// The network adds the credential: requests carry none.
    Proxy,
    /// `HUSHRUN_TOKEN` is a bearer agent token, sent with no key.
    Bearer,
}

impl Auth {
    fn of(value: Option<&str>) -> Auth {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("proxy") => Auth::Proxy,
            Some("bearer") => Auth::Bearer,
            _ => Auth::Default,
        }
    }
}

/// Whether `token` has the shape of one of hushrun's own: a personal, an agent, a session or a
/// repository API token. Anything else in a hosted sandbox is a placeholder the platform's network
/// replaces (C-141).
fn hushrun_shaped(token: &str) -> bool {
    [
        USER_TOKEN_PREFIX,
        AGENT_TOKEN_PREFIX,
        crate::session::PREFIX,
        "hrl_",
    ]
    .iter()
    .any(|prefix| token.starts_with(prefix))
}

/// \[ADR 0141\] The saved session for `url`'s origin, good now; in a Cursor cloud agent's sandbox,
/// one it gets now, with Cursor's ID token, when none is saved and `trusted`: the backend is on
/// hushrun's host or the environment named it (C-142). An error says why the one it asked for
/// wasn't had.
fn saved_session(
    env: &Env,
    url: &LedgerUrl,
    trusted: bool,
) -> Result<Option<crate::session::Session>, crate::session::NoSession> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    match crate::session::load_for(&crate::credentials::origin(url), now) {
        Some(session) => Ok(Some(session)),
        None if trusted => crate::session::for_cursor(env, url, now),
        None => Ok(None),
    }
}

/// \[ADR 0141\] The hosted platform's sandbox this runs in (C-140): a platform row, never an
/// agent's on someone's machine.
pub fn hosted_sandbox(env: &Env) -> Option<&'static hushrun_ci::platforms::Platform> {
    hushrun_ci::sandbox(env).filter(|p| p.kind == hushrun_ci::platforms::Kind::Platform)
}

/// \[ADR 0141\] What a line says of a hosted sandbox with no credential for a server, in the
/// platform's words (C-141): what was tried and what came of it (`tried`, such as Cursor's ID
/// token and the server's answer, whose words say what to do), else where that platform's
/// credential comes from. Never `hushrun login` nor `HUSHRUN_TOKEN`: an agent there can't sign
/// in, and its platform's credential is another. `None` outside a hosted platform's sandbox.
pub fn sandbox_no_credential(
    env: &Env,
    tried: Option<&crate::session::NoSession>,
) -> Option<String> {
    let how = hushrun_ci::platforms::credential(hosted_sandbox(env)?)?;
    Some(match tried {
        Some(tried) if tried.tells_what_to_do => tried.why.clone(),
        Some(tried) => format!("{}; {how}", tried.why),
        None => format!("this sandbox has no credential for it: {how}"),
    })
}

/// Whether results are shared here: the one answer doctor's `shared` and `results` lines,
/// `whoami`, `ready`'s note and the session-start hook give (C-17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shared {
    /// A server, with a credential it hasn't refused: results go there, and passes there skip
    /// checks here.
    Yes,
    /// A server that gets no credential from here, or refused this one (401, 403): nothing is
    /// shared, for this reason.
    No(String),
    /// This machine's directory: nothing is shared.
    Local,
}

/// Where this machine keeps its results, `<cache dir>/results` (C-11), whether or not a backend
/// sends them elsewhere; `None` without a cache directory.
pub fn local_directory() -> Option<PathBuf> {
    crate::context::cache_dir().map(|cache| cache.join("results"))
}

impl Backend {
    /// Where results go (C-11): \[ADR 0046\] the backend in `HUSHRUN_AGENT`; `HUSHRUN_BACKEND`;
    /// else the backend the `package.json` or the `hushrun.yaml` at the repository's `root` names;
    /// else the one `hushrun login` signed in to; else `<cache dir>/results`. Off when
    /// `HUSHRUN_BACKEND` is empty, or there is no cache directory. \[ADR 0067\] The repository's
    /// backend with no credential at all for it, outside CI, is this machine's directory too, and
    /// in CI the directory is off.
    pub fn select(root: Option<&Path>) -> anyhow::Result<Selection> {
        let env = Env::from_process();
        let in_ci = hushrun_ci::in_ci(&env);
        match hushrun_ci::var("HUSHRUN_BACKEND") {
            Ok(text) if text.trim().is_empty() => return Ok(Selection::Off(Off::EmptyBackend)),
            Ok(text) => {
                let named_by = match env.agent() {
                    Some(_) => NamedBy::Agent,
                    None => NamedBy::Environment,
                };
                return Backend::server(text.trim(), named_by).map(Selection::On);
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(err) => return Err(anyhow!("HUSHRUN_BACKEND: {err}")),
        }
        if let Some((url, named_by)) = root.and_then(hosted::named_backend) {
            let server = Backend::server(&url, named_by)?;
            // Nothing here could share a result with that server, and asking it would only be
            // refused: this machine keeps them, until someone signs in. Never in CI, never for
            // an agent, and never beside a token, however it fares.
            let signed_out = !in_ci
                && !env.agent_set()
                && matches!(&server.store, Store::Server(s) if s.signed_out());
            if let (true, Some(dir)) = (signed_out, local_directory()) {
                let (base, no_credential) = match server.store {
                    Store::Server(s) => (s.base, s.no_credential),
                    Store::File(..) => (url, None),
                };
                let local = Local::SignedOut {
                    base,
                    named_by,
                    no_credential,
                };
                return Backend::directory(dir, local).map(Selection::On);
            }
            return Ok(Selection::On(server));
        }
        if let Some(url) = Credentials::load()?.backend {
            return Backend::server(&url, NamedBy::Login).map(Selection::On);
        }
        if in_ci {
            return Ok(Selection::Off(Off::InCi));
        }
        match local_directory() {
            Some(dir) => Backend::directory(dir, Local::Unnamed).map(Selection::On),
            None => Ok(Selection::Off(Off::NoCache)),
        }
    }

    /// \[ADR 0041\] Registers this machine in the org at `base`, for the login there, unless it
    /// is registered: `init` does, for an org no sign-in was approved for, since signed events
    /// need it as much as results do. Says what to do when the server refuses. An agent token in
    /// the environment takes the login's place here, and its machine is the one made with it.
    pub fn register_machine(base: &str) -> Result<(), String> {
        let backend = Backend::server(base, NamedBy::Login).map_err(|e| format!("{e:#}"))?;
        match &backend.store {
            Store::Server(server) if matches!(server.signer(), Signer::Person) => {
                server.machine().map(|_| ())
            }
            _ => Ok(()),
        }
    }

    fn directory(dir: PathBuf, local: Local) -> anyhow::Result<Backend> {
        // A missing directory is an empty backend: the most it costs is a run.
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Backend {
            store: Store::File(FileLedger::new(dir.clone()), dir, local),
        })
    }

    /// \[ADR 0067\] Forgets what this machine's directory holds of runs that finished 30 days or
    /// more before `now`, the command's clock, at most once a day. It never fails, and a server
    /// keeps its own: what goes wrong is only logged.
    pub fn sweep(&self, now: Time) {
        if let Store::File(_, dir, _) = &self.store {
            sweep(dir, now);
        }
    }

    /// \[ADR 0067\] Why results stay on this machine, when they do.
    pub fn local(&self) -> Option<&Local> {
        match &self.store {
            Store::File(_, _, local) => Some(local),
            Store::Server(_) => None,
        }
    }

    fn server(text: &str, named_by: NamedBy) -> anyhow::Result<Backend> {
        let url = LedgerUrl::parse(text).map_err(|e| anyhow!("{}: {e}", named_by.source()))?;
        let var = |name: &str| {
            hushrun_ci::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        // A CI secret goes only where the CI's own settings send it: the repository's files
        // could name any server. An agent token also goes to hushrun's host, which the
        // environment names (HUSHRUN_HOST) and the server binds the token's org at (ADR 0027).
        let env = Env::from_process();
        // \[ADR 0046\] Beside a string hushrun can't read, an agent runs here, and a personal token
        // doesn't speak for it, as no login does (`Credentials::login_at`).
        let given = var("HUSHRUN_TOKEN")
            .filter(|token| !(env.agent_unreadable() && token.starts_with(USER_TOKEN_PREFIX)));
        // \[ADR 0141\] How the sandbox authenticates (C-141): HUSHRUN_AUTH, and what the token is.
        let auth = Auth::of(var("HUSHRUN_AUTH").as_deref());
        let in_sandbox = hushrun_ci::sandbox(&env).is_some();
        let bearer = given.as_deref().is_some_and(|token| {
            crate::session::is_session_token(token)
                || (auth == Auth::Bearer
                    && env.agent().is_none()
                    && !token.starts_with(USER_TOKEN_PREFIX))
                || (in_sandbox && !hushrun_shaped(token))
        });
        let agent = given.as_deref().is_some_and(is_agent_token) && !bearer;
        // An agent token, a session or a bearer token goes to hushrun's host, as C-13 says of
        // agent tokens, whoever named the backend.
        let sends = named_by == NamedBy::Environment
            || ((agent || bearer)
                && hosted::agent_token_goes_to(&env, &crate::credentials::origin(&url)));
        // \[ADR 0060\] CI takes no person's login, as the repository's ledger doesn't (C-13): on a
        // runner where someone signed in, a job's results aren't that person's.
        let in_ci = hushrun_ci::is_ci(hushrun_ci::detect(&env));
        let in_github = hushrun_ci::detect(&env) == Provider::Github;
        // GitHub sets both when the job has `permissions: id-token: write`. The ID token names
        // this URL as its audience, so no other server can use it.
        let oidc = match (
            var("ACTIONS_ID_TOKEN_REQUEST_URL"),
            var("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
        ) {
            (Some(url), Some(token)) => Some((url, token)),
            _ => None,
        };
        // C-13, B-31: in GitHub Actions the job's ID token, when it has one, comes before any
        // token the environment holds, as the repository's ledger takes it (L-10): what the
        // backend answers, `Hushrun-Build` included, is an answer to the job itself.
        let id_token_first = in_github && oidc.is_some();
        let withheld = given.is_some() && !sends && !id_token_first;
        let mut signed_in_machine = None;
        // \[ADR 0141\] Why the session a Cursor cloud agent asked for wasn't had (C-142).
        let mut no_session = None;
        let (token, mut credential) = match given.filter(|_| sends && !id_token_first) {
            Some(token) if env.agent().is_some() => (Some(token), Credential::Agent),
            Some(token) if crate::session::is_session_token(&token) => {
                (Some(token), Credential::Session { saved: false })
            }
            Some(token) if bearer => (Some(token), Credential::Bearer),
            Some(token) => (Some(token), Credential::Token { agent }),
            None if auth == Auth::Proxy && !id_token_first => (None, Credential::Proxy),
            None if in_ci => (None, Credential::Nothing),
            None => match Credentials::load()?.login_for(&url) {
                Some(login) => {
                    // The key its sign-in registered counts in the org of that sign-in only.
                    if login.machine_org.is_some()
                        && login.machine_org == hosted::org_of(&url.to_string())
                    {
                        signed_in_machine.clone_from(&login.machine);
                    }
                    (
                        Some(login.token.clone()),
                        Credential::Login {
                            email: login.email.clone(),
                        },
                    )
                }
                // \[ADR 0141\] The session `hushrun login --session` saved for this origin (C-142);
                // in a Cursor cloud agent's sandbox, one got now, but only from hushrun's host or
                // a backend the environment names: never one a repository's file chose, which
                // would get the sandbox's credential or Cursor's ID token.
                None => {
                    let trusted = matches!(named_by, NamedBy::Environment | NamedBy::Agent)
                        || crate::credentials::origin(&url) == hosted::origin();
                    match saved_session(&env, &url, trusted) {
                        Ok(Some(session)) => {
                            (Some(session.token), Credential::Session { saved: true })
                        }
                        Ok(None) => (None, Credential::Nothing),
                        Err(why) => {
                            no_session = Some(why);
                            (None, Credential::Nothing)
                        }
                    }
                }
            },
        };
        // B-48: in GitLab CI the job's ID token, read from its variable alone, for this backend
        // only: one whose audience is another URL goes nowhere.
        let gitlab = crate::gitlab_job::is_job(&env).then(|| {
            crate::gitlab_job::read(
                &|name| hushrun_ci::var_os(name),
                &url.to_string(),
                std::time::SystemTime::now(),
            )
        });
        let github_oidc = oidc.clone().map(|(url, token)| OidcEndpoint {
            url,
            token: Secret::new(token),
        });
        if credential == Credential::Nothing && github_oidc.is_some() {
            credential = Credential::GithubOidc;
        }
        // \[ADR 0052\] Nothing to send, in GitHub Actions, as in a pull request from a fork.
        let reads_as = (credential == Credential::Nothing)
            .then(|| hushrun_ci::github::asks_as(&env))
            .flatten();
        let no_credential = (credential == Credential::Nothing)
            .then(|| sandbox_no_credential(&env, no_session.as_ref()))
            .flatten();
        let options = Options {
            budget: Some(SERVER_BUDGET),
            token: token.clone().map(Secret::new),
            token_command: None,
            github_oidc,
        };
        Ok(Backend {
            store: Store::Server(Box::new(Server {
                ledger: HttpLedger::open(&url, &options).map_err(plain)?,
                base: url.to_string(),
                named_by,
                credential,
                no_credential,
                withheld,
                refusal: RefCell::new(None),
                token,
                signed_in_machine,
                machine: OnceCell::new(),
                in_ci,
                in_github,
                reads_as,
                answered: Cell::new(false),
                ci_repository: RefCell::new(hushrun_ci::context(&env).repository),
                oidc,
                gitlab,
                keeps_no_hints: Cell::new(false),
                no_batch: Cell::new(false),
                no_results_batch: Cell::new(false),
                wait: Cell::new(None),
                gave_up: Cell::new(false),
                told: RefCell::new(Vec::new()),
            })),
        })
    }

    /// The backend's URL, when `HUSHRUN_TOKEN` is set but doesn't go there: only the backend
    /// `HUSHRUN_BACKEND` names gets it, and an agent token also one on hushrun's host (C-13).
    pub fn withheld_token(&self) -> Option<&str> {
        match &self.store {
            Store::Server(server) if server.withheld => Some(&server.base),
            _ => None,
        }
    }

    /// B-31: the repository this run is of, as a result it records would name it, for the
    /// lookups of a CI job whose credential is a token. What the CI provider says stays.
    pub fn names_repository(&self, repository: Option<&str>) {
        if let Store::Server(server) = &self.store {
            let mut named = server.ci_repository.borrow_mut();
            if named.is_none() {
                *named = repository.map(str::to_string);
            }
        }
    }

    /// Where results go, and with which credential.
    pub fn place(&self) -> Place {
        match &self.store {
            Store::File(_, dir, local) => Place::Directory {
                dir: dir.clone(),
                local: local.clone(),
            },
            Store::Server(server) => Place::Server {
                base: server.base.clone(),
                named_by: server.named_by,
                credential: server.credential.clone(),
                withheld: server.withheld,
            },
        }
    }

    /// The org a server backend is, `acme` in `https://host/o/acme`, else its URL; `None` for
    /// a directory.
    pub fn org(&self) -> Option<String> {
        match &self.store {
            Store::Server(server) => {
                Some(hosted::org_of(&server.base).unwrap_or_else(|| server.base.clone()))
            }
            Store::File(..) => None,
        }
    }

    /// \[ADR 0052\] Whether this backend only reads: a server, with no credential, in GitHub
    /// Actions, as in a pull request from a fork. Its lookups ask as the repository's CI, and it
    /// records nothing.
    pub fn reads_only(&self) -> bool {
        matches!(&self.store, Store::Server(server) if server.reads_as.is_some())
    }

    /// Whether a lookup of a backend that [only reads](Backend::reads_only) was answered.
    pub fn answered_without_a_token(&self) -> bool {
        matches!(&self.store, Store::Server(server) if server.answered.get())
    }

    /// Why the server last refused a request for who sent it, or for writing too fast.
    pub fn refusal(&self) -> Option<Refusal> {
        match &self.store {
            Store::Server(server) => server.refusal.borrow().clone(),
            Store::File(..) => None,
        }
    }

    /// Whether results are shared here, the one definition every command reads (C-17): with a
    /// server, unless it refused this run's credential (401, 403, a machine it wants), or gets
    /// none from here; never from this machine's directory.
    pub fn shared(&self) -> Shared {
        let Store::Server(server) = &self.store else {
            return Shared::Local;
        };
        if let Some(Refusal::NoToken(why) | Refusal::Credential(why) | Refusal::Machine(why)) =
            server.refusal.borrow().as_ref()
        {
            return Shared::No(why.clone());
        }
        if server.credential == Credential::Nothing && server.gitlab_id_token().is_none() {
            return Shared::No(
                server
                    .no_credential
                    .clone()
                    .unwrap_or_else(|| "requests carry no token".to_string()),
            );
        }
        Shared::Yes
    }

    /// The credential a server backend's requests carry.
    pub fn credential(&self) -> Option<&Credential> {
        match &self.store {
            Store::Server(server) => Some(&server.credential),
            Store::File(..) => None,
        }
    }

    /// Whether a person at a terminal can fix a refusal for want of a token by signing in: the
    /// backend is the repository's or the login's, not one the environment named (C-11), and
    /// \[ADR 0046\] no `HUSHRUN_AGENT` refuses the sign-in.
    pub fn sign_in_helps(&self) -> bool {
        let named_here = match &self.store {
            Store::Server(server) => server.named_by != NamedBy::Environment,
            // \[ADR 0067\] The repository names a backend that nobody here signed in to.
            Store::File(_, _, local) => matches!(local, Local::SignedOut { .. }),
        };
        // \[ADR 0141\] Nor does an agent in a hosted sandbox sign in (C-141).
        let env = Env::from_process();
        named_here && !env.agent_set() && hosted_sandbox(&env).is_none()
    }

    /// `GET {base}/v0`: the org, who the credential is to it, and, for an agent token, the
    /// token (C-12). `None` for a directory.
    pub fn info(&self) -> anyhow::Result<Option<serde_json::Value>> {
        let Store::Server(server) = &self.store else {
            return Ok(None);
        };
        let (status, body) = server
            .ledger
            .json_request("GET", "v0", None)
            .map_err(plain)?;
        if status != 200 {
            return Err(server.refused(status, &body, "checking access"));
        }
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|e| anyhow!("{}: the answer isn't JSON: {e}", server.base))
    }

    /// \[ADR 0032\] `GET {base}/v0/usage`: the org's plan and what it recorded this period
    /// (C-12). A directory meters nothing; a server without the request answers 404 or 405. A
    /// server that can't be reached, refuses the credential or answers anything else is an
    /// error, in its own words.
    pub fn usage(&self, repository: Option<&str>) -> anyhow::Result<Usage> {
        let server = match &self.store {
            Store::File(..) => return Ok(Usage::Directory),
            Store::Server(server) => server,
        };
        // \[ADR 0210\] The repository whose watch mode the answer says (C-19).
        let (status, body) = match repository {
            Some(repository) => server.ledger.json_get_query(
                "v0/usage",
                &format!("repository={}", query_value(repository)),
            ),
            None => server.ledger.json_request("GET", "v0/usage", None),
        }
        .map_err(plain)?;
        match status {
            200 => serde_json::from_slice(&body)
                .map(Usage::Reported)
                .map_err(|e| anyhow!("{}: the usage answer isn't JSON: {e}", server.base)),
            404 | 405 => Ok(Usage::Unreported(status)),
            _ => Err(server.refused(status, &body, "reading the org's usage")),
        }
    }

    /// \[C-167\] `GET {base}/v0/units/flaky` for `check` in `repository`: the units the org saw
    /// fail and pass on the same files in the last 30 days, by key. `None` from a directory, a
    /// server from before it (404, 405), or any answer that doesn't read: then nothing is said.
    pub fn flaky_units(
        &self,
        check: &str,
        repository: Option<&str>,
    ) -> Option<BTreeMap<Digest, Told>> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        let query = format!(
            "check={}&repository={}",
            query_value(check),
            query_value(&repository.unwrap_or_default().to_lowercase())
        );
        let (status, body) = server
            .ledger
            .json_get_query("v0/units/flaky", &query)
            .ok()?;
        if status != 200 || body.len() > MOST_ANSWER_BYTES * 16 {
            return None;
        }
        #[derive(Deserialize)]
        struct Item {
            key: String,
            #[serde(flatten)]
            told: Told,
        }
        #[derive(Deserialize)]
        struct Listed {
            flaky: Vec<serde_json::Value>,
        }
        let listed: Listed = serde_json::from_slice(&body).ok()?;
        Some(
            listed
                .flaky
                .into_iter()
                .filter_map(|item| {
                    let item: Item = serde_json::from_value(item).ok()?;
                    Some((Digest::from_hex(&item.key).ok()?, item.told))
                })
                .filter(|(_, told)| told.events > 0)
                .collect(),
        )
    }

    /// Why a result recorded now would be refused for want of a machine to sign it, when this
    /// machine can tell (C-18). \[ADR 0060\] It sends nothing and registers nothing, so that
    /// `hushrun ready` and the pre-push hook spend no machine of the person's in the org: the
    /// first result registers it.
    pub fn cannot_sign(&self) -> Option<String> {
        match &self.store {
            Store::Server(server) => match server.machine.get() {
                Some(found) => found.as_ref().err().cloned(),
                None => server.key().err(),
            },
            Store::File(..) => None,
        }
    }

    /// \[ADR 0049\] The newest result recorded for `key` that this hushrun can read and that counts
    /// in the CI job `job`, of the variant `variant` (C-10): `None` outside CI. A server from
    /// before the query answers the newest for the key, which [`RunResult::counts_in`] checks
    /// again: a pass of another job then runs the check, as before.
    pub fn latest_for_job(
        &self,
        key: &Digest,
        job: Option<&str>,
        variant: Option<&str>,
    ) -> anyhow::Result<Latest> {
        let Some(job) = job else {
            return self.latest(key);
        };
        let mut query = format!("job={}", query_value(job));
        if let Some(variant) = variant {
            query.push_str(&format!("&variant={}", query_value(variant)));
        }
        self.lookup(key, Some(query), true, false, &|result| {
            result.counts_in(Some(job), variant)
        })
    }

    /// The newest result recorded for `key` that this hushrun can read, whatever job recorded it.
    pub fn latest(&self, key: &Digest) -> anyhow::Result<Latest> {
        self.lookup(key, None, false, false, &|_| true)
    }

    /// \[ADR 0037\] What `repository`'s CI would find for `key`, asked from anywhere: a server
    /// answers from CI's results only, with `ci_only`, when the repository's CI reuses nothing
    /// else (C-12). A server from before this asks nothing of the query, and answers as to anyone.
    pub fn latest_for_ci(&self, key: &Digest, repository: Option<&str>) -> anyhow::Result<Latest> {
        let query =
            repository.map(|repository| format!("as=ci&repository={}", query_value(repository)));
        self.lookup(key, query, false, true, &|_| true)
    }

    /// \[ADR 0183\] The newest result recorded for each of `keys`, in order, as [`Self::latest`]
    /// answers one, asked in as few requests as the server takes (C-12).
    pub fn latest_many(&self, keys: &[Digest]) -> Vec<anyhow::Result<Latest>> {
        self.lookup_many(keys, None, false, false, &|_| true)
    }

    /// \[ADR 0183\] What `repository`'s CI would find for each of `keys`, in order, as
    /// [`Self::latest_for_ci`] answers one, asked in as few requests as the server takes (C-12).
    pub fn latest_many_for_ci(
        &self,
        keys: &[Digest],
        repository: Option<&str>,
    ) -> Vec<anyhow::Result<Latest>> {
        let query =
            repository.map(|repository| format!("as=ci&repository={}", query_value(repository)));
        self.lookup_many(keys, query, false, true, &|_| true)
    }

    /// \[ADR 0183\] [`Self::lookup`] of each of `keys`, in order: `POST {base}/v0/lookup` with up
    /// to [`MOST_LOOKUP_KEYS`] distinct keys a request, each key's answer read by
    /// [`read_newest`] as a `GET`'s is. One key at a time, as before, in a directory, with no
    /// credential (ADR 0052, whose limits are per key), for one key, and once the server answered
    /// the batch 404 or 405, for the rest of the process. A batch that fails as a whole fails each
    /// of its keys as a `GET` that failed so would.
    fn lookup_many(
        &self,
        keys: &[Digest],
        query: Option<String>,
        for_job: bool,
        for_ci: bool,
        counts: &dyn Fn(&RunResult) -> bool,
    ) -> Vec<anyhow::Result<Latest>> {
        let one_by_one = || {
            keys.iter()
                .map(|key| self.lookup(key, query.clone(), for_job, for_ci, counts))
                .collect::<Vec<_>>()
        };
        let Store::Server(server) = &self.store else {
            return one_by_one();
        };
        let mut distinct: Vec<Digest> = Vec::new();
        for key in keys {
            if !distinct.contains(key) {
                distinct.push(*key);
            }
        }
        if server.reads_as.is_some() || server.no_batch.get() || distinct.len() < 2 {
            return one_by_one();
        }
        let asking = Asking::of(server, query.clone(), for_ci);
        let mut found: BTreeMap<Digest, anyhow::Result<Latest>> = BTreeMap::new();
        for chunk in distinct.chunks(MOST_LOOKUP_KEYS) {
            let hex: Vec<String> = chunk.iter().map(Digest::hex).collect();
            let body = serde_json::to_vec(&json!({ "keys": hex })).unwrap_or_default();
            let asked = Asked::now();
            let answer = server.ledger.json_post_with(
                "v0/lookup",
                asking.query.as_deref(),
                &body,
                &asking.headers,
                MOST_LOOKUP_ANSWER,
            );
            match answer {
                Ok((404 | 405, _)) => {
                    server.no_batch.set(true);
                    return one_by_one();
                }
                Ok((200, answer)) => match each_answer(chunk, &answer) {
                    Some(each) => {
                        // \[ADR 0194\] Said once for every key (C-12, C-194).
                        if !server.in_ci
                            && let Ok(many) = serde_json::from_slice::<serde_json::Value>(&answer)
                        {
                            server
                                .told
                                .borrow_mut()
                                .extend(check_times(&many["checkTimes"]));
                        }
                        for (key, item) in chunk.iter().zip(each) {
                            let latest = read_newest(
                                server,
                                key,
                                Ok((200, item)),
                                &asking,
                                &asked,
                                for_job,
                                counts,
                            );
                            found.insert(*key, latest);
                        }
                    }
                    None => {
                        for key in chunk {
                            found.insert(
                                *key,
                                Err(anyhow!(
                                    "{}: the lookup of several results didn't answer the keys asked, in order",
                                    server.base
                                )),
                            );
                        }
                    }
                },
                failed => {
                    for key in chunk {
                        let latest = read_newest(
                            server,
                            key,
                            failed.clone(),
                            &asking,
                            &asked,
                            for_job,
                            counts,
                        );
                        found.insert(*key, latest);
                    }
                }
            }
        }
        server.keep_told();
        keys.iter()
            .map(|key| match found.get(key) {
                Some(Ok(latest)) => Ok(latest.clone()),
                Some(Err(err)) => Err(anyhow!("{err:#}")),
                None => Err(anyhow!("{}: no answer for this key", server.base)),
            })
            .collect()
    }

    /// The newest result for `key`, asked with `query`; in a directory, the newest of those that
    /// `counts` takes, as a server answers the query, `for_job` when it asks for a job's;
    /// `for_ci` when it asks what CI would find, which nothing this machine keeps answers.
    fn lookup(
        &self,
        key: &Digest,
        query: Option<String>,
        for_job: bool,
        for_ci: bool,
        counts: &dyn Fn(&RunResult) -> bool,
    ) -> anyhow::Result<Latest> {
        let ledger = match &self.store {
            Store::File(ledger, ..) => ledger,
            Store::Server(server) => {
                let path = format!("v0/results/{}", key.hex());
                let asking = Asking::of(server, query, for_ci);
                let asked = Asked::now();
                let answer =
                    server
                        .ledger
                        .json_get_with(&path, asking.query.as_deref(), &asking.headers);
                let latest = read_newest(server, key, answer, &asking, &asked, for_job, counts);
                server.keep_told();
                return latest;
            }
        };
        let objects = ledger
            .list(&format!("{PREFIX}/{}/", key.hex()))
            .map_err(plain)?;
        for object in objects.iter().rev().take(LOOKUP_LIMIT) {
            let parsed = ledger
                .get(object)
                .map(|bytes| serde_json::from_slice::<RunResult>(&bytes));
            match parsed {
                Ok(Ok(result))
                    if result.schema == RESULT_SCHEMA
                        && result.result != Verdict::Skip
                        && counts(&result) =>
                {
                    return Ok(Latest {
                        result: Some(result),
                        ci_only: false,
                        recorded_by: None,
                        for_job,
                        ..Latest::default()
                    });
                }
                Ok(Ok(result)) => tracing::debug!(
                    "{object}: no answer here: {} {:?} in {:?}",
                    result.schema,
                    result.result,
                    result.job
                ),
                Ok(Err(err)) => tracing::debug!("{object}: {err}"),
                Err(err) => tracing::debug!("{object}: {err}"),
            }
        }
        Ok(Latest {
            for_job,
            ..Latest::default()
        })
    }

    /// Puts `result` in the outbox and returns without sending it (C-171): a skip of a pass the
    /// server already took, which `hushrun flush`, `hushrun ready` or the stop hook sends. A local
    /// ledger, CI, and a backend with nothing to send as record it now, as [`Self::record`] does.
    pub fn enqueue(&self, key: &Digest, result: &RunResult) -> anyhow::Result<()> {
        let Store::Server(server) = &self.store else {
            return self.record(key, result);
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return self.record(key, result);
        }
        let Some(dir) = crate::outbox::directory() else {
            return self.record(key, result);
        };
        crate::outbox::keep(&dir, key, &server.base, &server.outbox_credential(), result)
            .map_err(|err| anyhow!("keeping the result to send later: {err}"))
    }

    /// Records `result` under `key`.
    pub fn record(&self, key: &Digest, result: &RunResult) -> anyhow::Result<()> {
        match &self.store {
            Store::File(ledger, ..) => {
                let name = hushrun_ledger::new_ulid(result.finished_at().millis());
                let prefix = if result.result == Verdict::Skip {
                    SKIP_PREFIX
                } else {
                    PREFIX
                };
                let object = format!("{prefix}/{}/{name}.json", key.hex());
                let mut bytes = serde_json::to_vec_pretty(result)?;
                bytes.push(b'\n');
                ledger.append(&object, &bytes).map_err(plain)?;
            }
            Store::Server(server) => {
                // \[ADR 0052\] With no credential, nothing is sent: the server would refuse it.
                if server.reads_as.is_some() {
                    return Err(anyhow!("{}: not recorded: {NO_ID_TOKEN}", server.base));
                }
                let path = format!("v0/results/{}", key.hex());
                // \[ADR 0069\] `units`, the run's counts, goes with it (C-10). \[ADR 0080\] A
                // server from before tests as the unit refuses `savedMs` with no test file
                // reused: the result goes again without it, so that it is never lost to that.
                let mut result = std::borrow::Cow::Borrowed(result);
                loop {
                    let (status, answer) = match self.post_result(server, key, &path, &result) {
                        Ok(answer) => answer,
                        Err(err) => return Err(self.kept_for_later(key, &result, &[], err)),
                    };
                    if (200..300).contains(&status) {
                        server.took_a_record();
                        return Ok(());
                    }
                    server.refused_for_the_plan(status, &answer);
                    if retryable(status) && status != 429 {
                        let err = server.refused(status, &answer, "recording the result");
                        let err = anyhow::Error::new(Unreachable(format!("{err:#}")));
                        return Err(self.kept_for_later(key, &result, &[], err));
                    }
                    if refuses_saved(status, &answer)
                        && let Some(without) = without_saved(&result)
                    {
                        result = std::borrow::Cow::Owned(without);
                        continue;
                    }
                    let err = server.refused(status, &answer, "recording the result");
                    if status == 400 && error_code(&answer).as_deref() == Some("invalid") {
                        *server.refusal.borrow_mut() = Some(Refusal::Invalid(
                            error_message(&answer).unwrap_or_else(|| "400 invalid".to_string()),
                        ));
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    /// `POST {base}/{path}` with `result`, signed (ADR 0028): the status and the answer.
    fn post_result(
        &self,
        server: &Server,
        key: &Digest,
        path: &str,
        result: &RunResult,
    ) -> anyhow::Result<(u16, Vec<u8>)> {
        {
            {
                let body = serde_json::to_vec(result)?;
                // ADR 0028: a person's or an agent's result carries this machine's signature,
                // and without a key to sign with it isn't sent.
                let machine = server.machine().map_err(|why| {
                    *server.refusal.borrow_mut() = Some(Refusal::Machine(why.clone()));
                    anyhow!("{}: not recorded: {why}", server.base)
                })?;
                let signature = machine.map(|machine| {
                    (
                        "Hushrun-Signature",
                        machine.result_signature(&key.hex(), &body),
                    )
                });
                let sent_at = crate::outbox::now_ms();
                let answer = server
                    .ledger
                    .json_request_with("POST", path, Some(&body), signature)
                    .map_err(plain_or_unreachable)?;
                if (200..300).contains(&answer.0) {
                    server.took(key, result, sent_at);
                }
                Ok(answer)
            }
        }
    }

    /// \[ADR 0142\] Keeps `result` of `key` in the outbox when `err` says the server was out of
    /// reach (C-143), outside CI: the error the run then says, which tells where it waits. \[ADR
    /// 0198\] With `units`, the results of test files and tests it went with, which go with it.
    fn kept_for_later(
        &self,
        key: &Digest,
        result: &RunResult,
        units: &[crate::units::store::UnitRecord],
        err: anyhow::Error,
    ) -> anyhow::Error {
        let Store::Server(server) = &self.store else {
            return err;
        };
        if err.downcast_ref::<Unreachable>().is_none() || server.in_ci || server.reads_as.is_some()
        {
            return err;
        }
        let Some(dir) = crate::outbox::directory() else {
            return err;
        };
        let units: Vec<serde_json::Value> = units.iter().map(unit_json).collect();
        match crate::outbox::keep_with_units(
            &dir,
            key,
            &server.base,
            &server.outbox_credential(),
            result,
            &units,
        ) {
            Ok(()) => anyhow::Error::new(Delayed {
                base: server.base.clone(),
                why: format!("{err:#}"),
            }),
            Err(io) => {
                tracing::debug!("keeping the result in the outbox: {io}");
                err
            }
        }
    }

    /// \[ADR 0171\] The pass of `key` this machine recorded on this server with this credential,
    /// when it skips the key now without a request (C-171): the server took it, has said nothing
    /// against it since, and was last asked within the window. Never in CI, nor for a backend
    /// that only reads or carries no credential.
    pub fn own_pass(&self, key: &Digest) -> Option<RunResult> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return None;
        }
        let entry = crate::passes::own(
            &crate::passes::directory()?,
            key,
            &server.base,
            &server.outbox_credential(),
            crate::outbox::now_ms(),
            crate::passes::window(),
        )?;
        Some(entry.result)
    }

    /// \[ADR 0174\] Whether this machine holds a `trusted` pass of its own of `key`, recorded on
    /// this server with this credential, whatever its window (C-171): the server took it and has
    /// said nothing against it, so a lookup finds it there, though it no longer skips unasked.
    /// Never in CI, nor for a backend that only reads or carries no credential.
    pub fn passed_here(&self, key: &Digest) -> bool {
        let Store::Server(server) = &self.store else {
            return false;
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return false;
        }
        crate::passes::directory()
            .and_then(|dir| crate::passes::read(&dir, &key.hex(), &server.base))
            .is_some_and(|entry| {
                entry.state == crate::passes::State::Trusted
                    && entry.result.result == Verdict::Pass
                    && entry.credential == server.outbox_credential()
            })
    }

    /// \[ADR 0171\] Asks the server about `key` when this machine has a pass of its own for it
    /// that isn't contested, so that the answer checks it again or contests it (C-171): what the
    /// process a skip leaves behind does.
    pub fn refresh_own_pass(&self, key: &Digest) {
        let Store::Server(server) = &self.store else {
            return;
        };
        let trusted = crate::passes::directory()
            .and_then(|dir| crate::passes::read(&dir, &key.hex(), &server.base))
            .is_some_and(|entry| {
                entry.state == crate::passes::State::Trusted
                    && entry.credential == server.outbox_credential()
            });
        if server.in_ci || !trusted {
            return;
        }
        // The lookup itself tells the entry what the server said.
        if let Err(err) = self.latest(key) {
            tracing::debug!("this machine's own pass wasn't checked again: {err:#}");
        }
    }

    /// \[ADR 0142\] Sends what the outbox holds for this server (C-143): a server, outside CI, with
    /// a credential. `None` otherwise, or when another flush is under way.
    pub fn flush(&self, check: Check<'_>) -> Option<crate::outbox::Flushed> {
        self.flush_matching(true, None, check)
    }

    /// As [`Self::flush`], once a flush under way is done, for [`FLUSH_WAIT`] at most: what
    /// `hushrun ready` and `hushrun flush` do, since what they say next is about what was sent.
    pub fn flush_waiting(&self, check: Check<'_>) -> Option<crate::outbox::Flushed> {
        self.flush_matching(true, Some(FLUSH_WAIT), check)
    }

    /// As [`Self::flush`], leaving a pending skip where it is (C-171): what `hushrun run` does
    /// before it decides, so the next check doesn't pay for the last skip's record.
    pub fn flush_decisions(&self, check: Check<'_>) -> Option<crate::outbox::Flushed> {
        self.flush_matching(false, None, check)
    }

    /// \[ADR 0174\] From now on a lookup waits for its answer as long as [`lookup_wait`] says, for
    /// code another machine may or may not have run the check on (`elsewhere`), a check that
    /// took `known` ms when it last ran here and a run that has spent `spent`, and is given up
    /// then, with no retry (C-174); \[ADR 0174\] and whether this machine holds a pass of its own
    /// of `key` the server took ([`Self::passed_here`]); \[ADR 0194\] and `told`, how long the
    /// server last said the check takes ([`Self::told_duration`]); \[ADR 0201\] and how long the
    /// server's last first answer took here ([`Self::answer_here`]), read at `now`. Called when
    /// the lookup starts: what decides the wait is read then. [`Self::end_lookup_wait`] undoes it.
    #[allow(clippy::too_many_arguments)]
    pub fn wait_for_lookup(
        &self,
        key: &Digest,
        elsewhere: Elsewhere,
        known: Option<u64>,
        told: Option<u64>,
        now: i64,
        spent: Duration,
    ) {
        let Store::Server(server) = &self.store else {
            return;
        };
        let wait = lookup_wait(
            server.in_ci,
            elsewhere,
            self.passed_here(key),
            known,
            told,
            self.answer_here(now),
            hushrun_ci::var(LOOKUP_WAIT_VARIABLE).ok().as_deref(),
            spent,
        );
        server.wait.set(wait);
        server.ledger.wait_at_most(wait.map(|(wait, _)| wait));
    }

    /// \[ADR 0194\] How long this server last said the check of `like` takes, within 30 days of
    /// `now` (C-194): from the results its lookups answered, and their `checkTimes` (C-12). `None`
    /// in CI, outside a repository, and for a backend that isn't a server.
    pub fn told_duration(&self, like: &RunResult, now: i64) -> Option<u64> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        if server.in_ci {
            return None;
        }
        crate::check_here::told_duration(
            &crate::check_here::directory()?,
            &server.base,
            like.repository.as_deref()?,
            like.check.as_str(),
            now,
        )
    }

    /// \[ADR 0201\] How long this server's last first answer took here, a new process's first
    /// request, within a day of `now` (C-201). `None` in CI and for a backend that isn't a server.
    pub fn answer_here(&self, now: i64) -> Option<u64> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        if server.in_ci {
            return None;
        }
        crate::check_here::answer_here(&crate::check_here::directory()?, &server.base, now)
    }

    /// \[ADR 0204\] COMMAND ended: the requests that follow, the run's record first, have a
    /// budget of their own (L-4), whatever the requests before COMMAND took (the lookup, a
    /// plan's lookups and hints, what waited in the outbox).
    pub fn command_ended(&self) {
        if let Store::Server(server) = &self.store {
            server.ledger.renew_budget();
        }
    }

    /// \[ADR 0174\] The lookup is over: requests wait as long as the budget allows again.
    pub fn end_lookup_wait(&self) {
        if let Store::Server(server) = &self.store {
            server.wait.set(None);
            server.ledger.wait_at_most(None);
        }
    }

    /// \[ADR 0174\] How long the last lookup waited before it was given up, and why it waited
    /// that long, when it was given up.
    pub fn gave_up_after(&self) -> Option<(Duration, WaitFor)> {
        match &self.store {
            Store::Server(server) if server.gave_up.get() => server.wait.get(),
            _ => None,
        }
    }

    /// \[ADR 0173\] Whether a run may end before its result is recorded, leaving it to a flush
    /// (C-173): a server, outside CI, with a credential, and a result that needs no machine's
    /// signature or has a key the server already knows, so that nothing a person must be told
    /// at once (no key, a machine to register) is left to a process that says nothing.
    pub fn leaves_records(&self) -> bool {
        let Store::Server(server) = &self.store else {
            return false;
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return false;
        }
        // \[ADR 0190\] The server refused a record for the org's plan, and that still holds: the
        // run records its result itself, and says what the server answers.
        if let Some(dir) = crate::outbox::directory()
            && crate::outbox::refused_until(&dir, &server.base, crate::outbox::now_ms()).is_some()
        {
            return false;
        }
        match (server.signer(), server.key()) {
            (Signer::Nobody, _) | (Signer::Agent, Ok(Some(_))) => true,
            (Signer::Person, Ok(Some(machine))) => server.registered(&machine),
            _ => false,
        }
    }

    /// \[ADR 0173\] Leaves `result` of `key`, with which a run just ended, to a flush (C-173):
    /// `files` says where its files are when they could have changed under it. Whether it was
    /// kept; when it wasn't, the run records it itself.
    pub fn leave(
        &self,
        key: &Digest,
        result: &RunResult,
        files: Option<crate::outbox::Files>,
    ) -> bool {
        let Store::Server(server) = &self.store else {
            return false;
        };
        let Some(dir) = crate::outbox::directory() else {
            return false;
        };
        match crate::outbox::leave(
            &dir,
            key,
            &server.base,
            &server.outbox_credential(),
            result,
            files,
        ) {
            Ok(()) => true,
            Err(err) => {
                tracing::debug!("the result wasn't left for after the run: {err}");
                false
            }
        }
    }

    /// \[ADR 0173, ADR 0190\] What came of the results earlier runs in `like`'s repository left
    /// for this server (C-173) that nobody was told, any check's: each with its line, without the
    /// check's name. The caller prints them, then calls [`Self::told`].
    pub fn untold(&self, like: &RunResult) -> Vec<(crate::outbox::Entry, String)> {
        let Store::Server(server) = &self.store else {
            return Vec::new();
        };
        let Some(dir) = crate::outbox::directory() else {
            return Vec::new();
        };
        let mine = |entry: &crate::outbox::Entry| {
            entry.base == server.base && entry.result.repository == like.repository
        };
        let org = self.org().unwrap_or_default();
        crate::outbox::untold(&dir, &mine)
            .into_iter()
            .map(|entry| {
                let line = outcome_line(&entry, &org);
                (entry, line)
            })
            .collect()
    }

    /// The server's org URL, for a backend that is a server.
    pub fn base(&self) -> Option<String> {
        match &self.store {
            Store::Server(server) => Some(server.base.clone()),
            Store::File(..) => None,
        }
    }

    /// \[ADR 0190\] Marks told what [`Self::untold`] gave, once it was printed.
    pub fn told(&self, printed: &[crate::outbox::Entry]) {
        if let Some(dir) = crate::outbox::directory() {
            crate::outbox::told(&dir, printed);
        }
    }

    /// Whether the outbox holds anything a flush for this server would send (C-143): what a run
    /// looks at before it leaves a flush to a process of its own (C-172).
    pub fn waits(&self) -> bool {
        let Store::Server(server) = &self.store else {
            return false;
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return false;
        }
        let now = crate::outbox::now_ms();
        crate::outbox::directory().is_some_and(|dir| {
            crate::outbox::entries(&dir).iter().any(|entry| {
                entry.base == server.base
                    && matches!(
                        crate::outbox::decide(entry.state, entry.created_at, now, None),
                        crate::outbox::State::Pending | crate::outbox::State::Ran
                    )
            })
        })
    }

    fn flush_matching(
        &self,
        skips: bool,
        wait: Option<Duration>,
        check: Check<'_>,
    ) -> Option<crate::outbox::Flushed> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        if server.in_ci || server.reads_as.is_some() || server.credential == Credential::Nothing {
            return None;
        }
        let dir = crate::outbox::directory()?;
        if crate::outbox::entries(&dir).is_empty() {
            return None;
        }
        let mut send = |entry: &crate::outbox::Entry| -> (crate::outbox::Outcome, Option<String>) {
            use crate::outbox::Outcome;
            let Ok(key) = Digest::from_hex(&entry.key) else {
                return (
                    Outcome::Refused,
                    Some("the entry's key doesn't read".into()),
                );
            };
            let path = format!("v0/results/{}", key.hex());
            // \[ADR 0060\] What `hushrun ready` reads of a key nothing recorded (C-22) moves
            // with what comes of the result, as it does when the run records it itself.
            let pass = entry.result.result == Verdict::Pass;
            // \[ADR 0198\] A run's results of test files and tests go with it, for its first
            // tries: answered, or out of reach, that is what came of it. Any other answer (a
            // server from before them, 404 or 405; past an older server's limits) and the result
            // goes alone, as it does after those tries.
            let units = entry.units_to_send();
            let sent = if units.is_empty() {
                None
            } else {
                match self.post_run(server, &key, &entry.result, units) {
                    Ok((status, answer)) if (200..300).contains(&status) || retryable(status) => {
                        Some(Ok((status, answer)))
                    }
                    Ok(_) => None,
                    Err(err) => Some(Err(err)),
                }
            };
            let sent = sent.unwrap_or_else(|| self.post_result(server, &key, &path, &entry.result));
            match sent {
                Ok((status, _)) if (200..300).contains(&status) => {
                    server.took_a_record();
                    if entry.result.result != Verdict::Skip {
                        let _ = ran_here(&key, Ended::Recorded);
                    }
                    (Outcome::Accepted, None)
                }
                Ok((status, answer)) if retryable(status) => (
                    Outcome::Unreachable,
                    Some(error_message(&answer).unwrap_or_else(|| format!("{status}"))),
                ),
                Ok((status, answer)) => {
                    server.refused_for_the_plan(status, &answer);
                    if pass {
                        let _ = ran_here(&key, Ended::Unrecorded);
                    }
                    (
                        Outcome::Refused,
                        Some(error_message(&answer).unwrap_or_else(|| format!("{status}"))),
                    )
                }
                Err(err) if err.downcast_ref::<Unreachable>().is_some() => {
                    (Outcome::Unreachable, Some(format!("{err:#}")))
                }
                // No key to sign with, and the like: nothing changes until someone fixes it.
                Err(err) => (Outcome::Unreachable, Some(format!("{err:#}"))),
            }
        };
        // \[ADR 0172\] Several skips go in one request, where the server takes one.
        let mut send_skips = |entries: &[crate::outbox::Entry]| self.post_skips(server, entries);
        // \[ADR 0173\] A pass whose files changed is never recorded: `hushrun ready` mustn't ask
        // for the same run for ever (C-22).
        let mut check = |entry: &crate::outbox::Entry| {
            let found = check(entry);
            if found == crate::outbox::Outcome::Changed
                && entry.result.result == Verdict::Pass
                && let Ok(key) = Digest::from_hex(&entry.key)
            {
                let _ = ran_here(&key, Ended::Unrecorded);
            }
            found
        };
        match crate::outbox::flush_with(
            &dir,
            &server.base,
            &server.outbox_credential(),
            crate::outbox::Sender {
                skips,
                wait,
                check: &mut check,
                send: &mut send,
                send_skips: &mut send_skips,
            },
        ) {
            Ok(flushed) => flushed,
            Err(err) => {
                tracing::debug!("flushing the outbox: {err}");
                None
            }
        }
    }
}

/// \[ADR 0174\] The variable that sets how long a run's lookup waits, in milliseconds; 0 waits as
/// long as the budget allows (L-4).
pub const LOOKUP_WAIT_VARIABLE: &str = "HUSHRUN_LOOKUP_WAIT_MS";

/// \[ADR 0142\] A result whose request didn't reach `base`, kept in the outbox (C-143): its
/// record is delayed, not lost, and the next run, `hushrun ready` or `hushrun flush` sends it.
/// `why` is what kept it from the server.
#[derive(Debug)]
pub struct Delayed {
    pub base: String,
    pub why: String,
}

impl Delayed {
    /// Where it waits, and what sends it.
    pub const WAITS: &'static str = "the result waits on this machine, and the next run, hushrun ready or hushrun flush sends it";
}

impl Delayed {
    /// What kept it from the server, with the server's URL once.
    pub fn cause(&self) -> String {
        if self.why.starts_with(&self.base) {
            self.why.clone()
        } else {
            format!("{}: {}", self.base, self.why)
        }
    }
}

impl std::fmt::Display for Delayed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}; {}", self.base, self.why, Self::WAITS)
    }
}

impl std::error::Error for Delayed {}

/// \[ADR 0174\] What a run keeps of its budget for what follows the lookup: starting COMMAND,
/// keeping the result and leaving.
pub const AFTER_THE_LOOKUP: Duration = Duration::from_millis(30);

/// \[ADR 0174\] The least a lookup waits, however much of its budget the run has spent.
pub const LEAST_LOOKUP_WAIT: Duration = Duration::from_millis(10);

/// \[ADR 0174\] The budget of a check this machine never ran, and the least a lookup waits for
/// code another machine may have run the check on.
pub const FIRST_LOOKUP_BUDGET: Duration = Duration::from_secs(1);

/// \[ADR 0201\] The most a lookup waits by how long an answer from its server takes here: a
/// check of a few seconds is never made to wait longer than this by a slow network alone (C-201).
pub const MOST_ANSWER_WAIT: Duration = Duration::from_secs(3);

/// \[ADR 0201\] The least a lookup waits that may decide a skip (a check this machine never ran,
/// code another machine may have passed): [`FIRST_LOOKUP_BUDGET`], or twice how long the last
/// first answer from the server took here (`answer_here`, ms), when that is more, up to
/// [`MOST_ANSWER_WAIT`]; and whether the answer's time decided it.
pub fn least_deciding_wait(answer_here: Option<u64>) -> (Duration, bool) {
    match answer_here.map(|ms| Duration::from_millis(ms.saturating_mul(2))) {
        Some(twice) if twice > FIRST_LOOKUP_BUDGET => (twice.min(MOST_ANSWER_WAIT), true),
        _ => (FIRST_LOOKUP_BUDGET, false),
    }
}

/// \[ADR 0174\] Whether another machine may hold a pass of the code a run looks up (C-174).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elsewhere {
    /// The scope's files are as a commit holds them, and a remote-tracking ref reaches that
    /// commit: it was pushed, so CI or another machine may have run the check on it.
    Possible,
    /// The scope holds changes no commit has, or a commit no remote has: only this machine has
    /// the code, and a pass of it is this machine's own or none.
    Unlikely,
}

/// \[ADR 0174\] Why a lookup waits as long as it does: what its line says when the answer
/// doesn't come in time (C-174).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitFor {
    /// [`LOOKUP_WAIT_VARIABLE`] says how long.
    Variable,
    /// This machine never ran the check: nothing says what its 5% is.
    NeverRanHere,
    /// \[ADR 0194\] This machine never ran the check, and the server said how long it takes:
    /// 100 ms and a twentieth of that.
    TimeElsewhere,
    /// The code was pushed: another machine may have passed it.
    Pushed,
    /// \[ADR 0174\] This machine passed the code, and the server took the pass, past the window
    /// in which that skips without asking (C-171): the server holds it.
    PassedHere,
    /// What is left of the check's budget: 100 ms and a twentieth of its time here.
    Budget,
    /// \[ADR 0201\] Twice how long the server's last first answer took here, up to 3 s: the
    /// least a lookup that may decide a skip waits, where that is more than its other reasons.
    AnswerHere,
}

impl WaitFor {
    /// What the line says after the wait, when the answer didn't come within it.
    pub fn says(self) -> &'static str {
        match self {
            WaitFor::Variable => "as HUSHRUN_LOOKUP_WAIT_MS says",
            WaitFor::NeverRanHere => "as long as a check this machine never ran waits",
            WaitFor::TimeElsewhere => {
                "as long as a check waits that this machine never ran, by the time it takes elsewhere"
            }
            WaitFor::Pushed => "as long as a check waits on pushed code",
            WaitFor::PassedHere => "as long as a check waits on code this machine passed",
            WaitFor::Budget => "as long as this check waits on code that isn't pushed",
            WaitFor::AnswerHere => "as long as a check waits by how long its last answer here took",
        }
    }
}

/// \[ADR 0174\] How long a run waits for its lookup's answer before it runs COMMAND (C-174),
/// and why: the one function that decides it, given what holds when the lookup starts. `None`
/// is the budget alone (L-4):
///
/// - `in_ci`: `None`, whatever else is said;
/// - `variable`, what [`LOOKUP_WAIT_VARIABLE`] holds, when it is a whole number: that length,
///   whatever was spent, and 0 is `None`; anything else is no value;
/// - else what is left, after the `spent` since the run began and [`AFTER_THE_LOOKUP`], of
///   100 ms and a twentieth of `known`, how long the check took when it last ran here, \[ADR
///   0194\] or with no `known` of `told`, how long the server last said it takes (C-194), or of
///   [`FIRST_LOOKUP_BUDGET`] with neither, or of the more of the two when another machine
///   may have run the check on this code (`elsewhere`), or, \[ADR 0174\] as may be,
///   `passed_here`: this machine holds a trusted pass of its own of the key, past the window in
///   which it skips without asking (C-171), which the server has; [`LEAST_LOOKUP_WAIT`] at least.
///   \[ADR 0201\] Wherever the lookup may decide a skip (no `known`, or another machine may hold
///   a pass), never less than [`least_deciding_wait`] of `answer_here`, how long the server's
///   last first answer took here: a check never run here does so on code only this machine has
///   too, since another sandbox may have made the same change.
///
/// Never more than the run's budget for its requests (L-4).
#[allow(clippy::too_many_arguments)]
pub fn lookup_wait(
    in_ci: bool,
    elsewhere: Elsewhere,
    passed_here: bool,
    known: Option<u64>,
    told: Option<u64>,
    answer_here: Option<u64>,
    variable: Option<&str>,
    spent: Duration,
) -> Option<(Duration, WaitFor)> {
    if in_ci {
        return None;
    }
    if let Some(text) = variable.map(str::trim).filter(|v| !v.is_empty()) {
        match text.parse::<u64>() {
            Ok(0) => return None,
            Ok(ms) => {
                return Some((
                    Duration::from_millis(ms).min(SERVER_BUDGET),
                    WaitFor::Variable,
                ));
            }
            Err(_) => {}
        }
    }
    let possible = match (elsewhere, passed_here) {
        (Elsewhere::Possible, _) => Some(WaitFor::Pushed),
        (Elsewhere::Unlikely, true) => Some(WaitFor::PassedHere),
        (Elsewhere::Unlikely, false) => None,
    };
    let budget = |ms: u64| Duration::from_millis(100) + Duration::from_millis(ms / 20);
    // \[ADR 0201\] The least a lookup that may decide a skip waits, and its reason when it
    // decides.
    let (least, measured) = least_deciding_wait(answer_here);
    let at_least = |wait: Duration, why: WaitFor, plain: WaitFor| {
        if wait >= least {
            (wait, why)
        } else if measured {
            (least, WaitFor::AnswerHere)
        } else {
            (least, plain)
        }
    };
    let (whole, why) = match (known, told, possible) {
        (None, None, _) => at_least(Duration::ZERO, WaitFor::NeverRanHere, WaitFor::NeverRanHere),
        // \[ADR 0194\] By the time elsewhere; \[ADR 0201\] never under the least, wherever the
        // code is.
        (None, Some(ms), _) => at_least(budget(ms), WaitFor::TimeElsewhere, WaitFor::TimeElsewhere),
        (Some(ms), _, Some(why)) => at_least(budget(ms), why, why),
        (Some(ms), _, None) => (budget(ms), WaitFor::Budget),
    };
    let wait = whole
        .saturating_sub(spent)
        .saturating_sub(AFTER_THE_LOOKUP)
        .max(LEAST_LOOKUP_WAIT)
        .min(SERVER_BUDGET);
    Some((wait, why))
}

/// \[ADR 0174\] Where a hushrun before ADR 0175 kept how long a check took when it last ran here:
/// one small file a check, `<cache dir>/durations/<id>`, with the id of the check's record. Read
/// for one release, when the record has nothing; nothing writes it any more.
fn duration_file(like: &RunResult) -> Option<PathBuf> {
    Some(
        crate::context::cache_dir()?
            .join("durations")
            .join(crate::check_here::Name::of(like).id()),
    )
}

/// \[ADR 0174\] How long the check of `like` took when it last ran on this machine, in
/// milliseconds, when it ran here (C-174): \[ADR 0175\] as its record says at `now` (C-175), else
/// as `durations/<id>` does.
pub fn known_duration(like: &RunResult, now: i64) -> Option<u64> {
    crate::check_here::known_duration(like, now).or_else(|| {
        let text = std::fs::read_to_string(duration_file(like)?).ok()?;
        text.trim().parse().ok()
    })
}

/// \[ADR 0173\] Whether the files of an outbox entry a run left are still the ones the run
/// started on: what a flush asks before it sends the entry (C-173).
pub type Check<'a> = &'a mut dyn FnMut(&crate::outbox::Entry) -> crate::outbox::Outcome;

/// \[ADR 0173, ADR 0190\] What came of an outbox entry that ended without `org` taking it, as a
/// line says it after the check's name.
pub fn outcome_line(entry: &crate::outbox::Entry, org: &str) -> String {
    let ended = match entry.result.result {
        Verdict::Pass => "passed",
        Verdict::Skip => "was skipped",
        _ => "failed",
    };
    match entry.state {
        crate::outbox::State::Dropped => format!(
            "its last run here {ended}, but files changed while it ran or right after, so it wasn't recorded. If {} writes files, list them in .gitignore",
            entry.result.check
        ),
        crate::outbox::State::Expired => format!(
            "its last run here {ended}, and its record waited 7 days for {org} and was given up"
        ),
        _ => format!(
            "its last run here {ended}, and {org} didn't record it: {}",
            entry
                .last_error
                .clone()
                .unwrap_or_else(|| "it refused the result".into())
        ),
    }
}

/// How long `hushrun ready` and `hushrun flush` wait for a flush under way: what a process a
/// run left behind may take (C-172), and a little more.
pub const FLUSH_WAIT: Duration = Duration::from_secs(35);

/// \[ADR 0172\] The schema of several results sent in one request (C-12).
pub const BATCH_SCHEMA: &str = "hushrun.results-batch/v0";

/// The most results one such request carries.
pub const MOST_IN_A_BATCH: usize = 100;

impl Backend {
    /// \[ADR 0172\] `POST {base}/v0/results:batch` with `entries`' results, each as its own text
    /// and signed as it would be alone (ADR 0028), in requests of [`MOST_IN_A_BATCH`]: what the
    /// server made of each, in order. `None` for each a request didn't settle, which then goes
    /// alone and says why itself: where the server has no such request (404, 405, after which this
    /// process asks no more), takes less than the request (413), answers anything this can't read,
    /// or a result can't be signed. Out of reach, or failing, every one left waits.
    fn post_skips(
        &self,
        server: &Server,
        entries: &[crate::outbox::Entry],
    ) -> Vec<Option<crate::outbox::Tried>> {
        use crate::outbox::Outcome;
        let mut found: Vec<Option<crate::outbox::Tried>> = vec![None; entries.len()];
        if server.no_results_batch.get() {
            return found;
        }
        let Ok(machine) = server.machine() else {
            return found;
        };
        for (n, chunk) in entries.chunks(MOST_IN_A_BATCH).enumerate() {
            let first = n * MOST_IN_A_BATCH;
            let Some(body) = batch_body(chunk, machine) else {
                continue;
            };
            let answer =
                server
                    .ledger
                    .json_request_with("POST", "v0/results:batch", Some(&body), None);
            let (status, answer) = match answer {
                Ok(answer) => answer,
                Err(err) => {
                    // Out of reach: every one that is left waits.
                    let why = format!("{:#}", plain_or_unreachable(err));
                    found[first..].fill(Some((Outcome::Unreachable, Some(why))));
                    return found;
                }
            };
            if retryable(status) {
                let why = error_message(&answer).unwrap_or_else(|| format!("{status}"));
                found[first..].fill(Some((Outcome::Unreachable, Some(why))));
                return found;
            }
            if matches!(status, 404 | 405) {
                // A server from before it: each goes alone, now and for the rest of the process.
                server.no_results_batch.set(true);
                return found;
            }
            if status != 200 {
                // A batch it takes less of (413), or anything else: each of these goes alone.
                continue;
            }
            #[derive(Deserialize)]
            struct Item {
                status: u16,
                #[serde(default)]
                error: Option<serde_json::Value>,
            }
            #[derive(Deserialize)]
            struct Answer {
                results: Vec<Item>,
            }
            let Some(answer) = serde_json::from_slice::<Answer>(&answer)
                .ok()
                .filter(|answer| answer.results.len() == chunk.len())
            else {
                continue;
            };
            for (i, item) in answer.results.into_iter().enumerate() {
                let why = item
                    .error
                    .as_ref()
                    .and_then(|error| error["message"].as_str())
                    .map(str::to_string);
                found[first + i] = Some(match item.status {
                    200..300 => (Outcome::Accepted, None),
                    status if retryable(status) => {
                        (Outcome::Unreachable, why.or(Some(format!("{status}"))))
                    }
                    status => (Outcome::Refused, why.or(Some(format!("{status}")))),
                });
            }
        }
        found
    }
}

/// \[ADR 0172\] The body of `POST {base}/v0/results:batch` for `entries`, each result as its own
/// text with `machine`'s signature over it, when one signs; `None` when one doesn't serialize.
fn batch_body(
    entries: &[crate::outbox::Entry],
    machine: Option<&crate::machine::Machine>,
) -> Option<Vec<u8>> {
    let mut results = Vec::with_capacity(entries.len());
    for entry in entries {
        let body = serde_json::to_vec(&entry.result).ok()?;
        let mut item = json!({
            "key": entry.key,
            "body": String::from_utf8(body.clone()).ok()?,
        });
        if let Some(machine) = machine {
            item["signature"] = json!(machine.result_signature(&entry.key, &body));
        }
        results.push(item);
    }
    serde_json::to_vec(&json!({"schema": BATCH_SCHEMA, "results": results})).ok()
}

/// \[RFC 0004 §3.8\] Whether a server refused a result's `savedMs` because no test file was
/// reused, as one from before tests as the unit does: 400 `invalid`, its message on `units` and
/// `savedMs`, ending `0 when none was reused`.
fn refuses_saved(status: u16, answer: &[u8]) -> bool {
    status == 400
        && error_code(answer).as_deref() == Some("invalid")
        && error_message(answer).is_some_and(|m| {
            m.starts_with("a result's `units` is ") && m.ends_with("0 when none was reused")
        })
}

/// `result` without `units.savedMs`, when it has one to drop.
fn without_saved(result: &RunResult) -> Option<RunResult> {
    let mut result = result.clone();
    let units = result.units.as_mut()?;
    units.saved_ms.take()?;
    Some(result)
}

/// \[RFC 0004 §3.8\] Whether a run's results met a smaller limit than this hushrun's: any 413, since
/// the body sent fits [`MOST_RUN_BYTES`] ([`fitting`]), so whoever answered (an older server, whose
/// limit is 1 MiB, or a proxy in front of a server, nginx's 1 MiB by default) takes less; or an
/// older server's 400 `invalid` for more than 5,000. The caller sends the first 5,000 once more, and
/// a second refusal is one.
fn older_limit(status: u16, answer: &[u8]) -> bool {
    status == 413
        || (status == 400
            && error_code(answer).as_deref() == Some("invalid")
            && error_message(answer)
                .is_some_and(|m| m.starts_with("a run records at most 5000 test files' results")))
}

/// \[RFC 0004 §3.8\] The most results of test files and tests a run sends.
pub const MOST_RESULTS: usize = 50_000;
/// \[RFC 0004 §3.8\] The most a server from before tests as the unit takes.
pub const OLDER_MOST_RESULTS: usize = 5_000;
/// \[RFC 0004 §3.8\] The largest run's body a server takes.
pub const MOST_RUN_BYTES: usize = 8 << 20;

/// \[RFC 0004 §3.8\] How many of `units`, from the first, a run's body sends with `result`: at
/// most [`MOST_RESULTS`], and no more than fit a body of `limit` bytes as [`Backend::post_units`]
/// writes it. What is cut is cut from the last, tests' passes first, as past the count.
fn fitting(result: &RunResult, units: &[crate::units::store::UnitRecord], limit: usize) -> usize {
    let base = serde_json::to_vec(&json!({
        "schema": RUN_UNITS_SCHEMA,
        "result": result,
        "units": [],
    }))
    .map_or(usize::MAX, |body| body.len());
    let mut size = base;
    let mut fit = 0;
    for (i, unit) in units.iter().take(MOST_RESULTS).enumerate() {
        let one = unit_json(unit).to_string().len() + usize::from(i > 0);
        size = size.saturating_add(one);
        if size > limit {
            break;
        }
        fit = i + 1;
    }
    fit
}

/// One result of a test file or a test as a run's body carries it: its key as 64 lowercase hex,
/// and \[C-160 to C-162\] what it is, how its second run ended and whether the
/// runner retried it, each only when present.
fn unit_json(unit: &crate::units::store::UnitRecord) -> serde_json::Value {
    let mut out =
        json!({"key": unit.key.hex(), "result": unit.result, "durationMs": unit.duration_ms});
    let fields = out.as_object_mut().expect("an object");
    if let Some(level) = unit.level {
        fields.insert("level".into(), json!(level));
    }
    if let Some(again) = unit.again {
        fields.insert("again".into(), json!(again));
    }
    if unit.retried {
        fields.insert("retried".into(), json!(true));
    }
    out
}

/// \[RFC 0004 §3.8\] What became of a run's results of test files and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitsKept {
    /// The server keeps them: false for one from before test files' results.
    pub kept: bool,
    /// How many of them weren't kept: past [`MOST_RESULTS`], or an older server's limit.
    pub dropped: usize,
    /// \[C-164\] What the server's answer said of the run's failed units, by key: empty for an
    /// answer that says nothing, doesn't read, or a server from before it.
    pub told: BTreeMap<Digest, Told>,
}

/// \[C-164\] What a server holds of one failed unit: how often, in the last 30 days, it failed
/// and passed on the same files in the same place, how many of those within one run, and when
/// last.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Told {
    pub events: u64,
    #[serde(default)]
    pub in_one_run: u64,
    #[serde(default)]
    pub last_at: String,
}

/// \[C-164\] The most bytes of a record's answer hushrun reads for what it says of flaky units.
pub const MOST_ANSWER_BYTES: usize = 64 * 1024;

/// \[C-164\] What a record's answer, `{"flaky": {"<key>": {"events", "inOneRun", "lastAt",
/// "by"}}, "duplicate"?: true}`, says of the run's failed units: nothing from an answer past
/// [`MOST_ANSWER_BYTES`], one that doesn't read as that, or an item that doesn't.
pub fn told(answer: &[u8]) -> BTreeMap<Digest, Told> {
    if answer.len() > MOST_ANSWER_BYTES {
        return BTreeMap::new();
    }
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        flaky: BTreeMap<String, serde_json::Value>,
    }
    let Ok(answer) = serde_json::from_slice::<Answer>(answer) else {
        return BTreeMap::new();
    };
    answer
        .flaky
        .into_iter()
        .filter_map(|(key, told)| {
            let key = Digest::from_hex(&key).ok()?;
            let told: Told = serde_json::from_value(told).ok()?;
            (told.events > 0).then_some((key, told))
        })
        .collect()
}

/// What a run's relay needs to talk to an org's shared store of build blocks (the build protocol, B-26):
/// where, as whom, and whether the org said it shares.
pub struct BuildAccess {
    /// The org's base URL.
    pub base: String,
    /// The backend's origin.
    pub host: String,
    /// The org, as in the URL.
    pub org: String,
    /// What the requests carry: a person's or an agent's token, or in GitHub Actions the job's
    /// ID token, minted for each request as it nears its expiry. `None`: nothing to send (CI
    /// with no ID token), and the run shares nothing.
    pub credential: Option<BuildCredential>,
    /// Whether the token is an agent token.
    pub agent: bool,
    /// The machine that signs a `begin`, when one is here. It is not registered from here: the
    /// results a run records do that, and a `begin` before it is refused and waits.
    pub machine: Option<crate::machine::Machine>,
    /// Whether an answer of this run carried `Hushrun-Build: on`.
    pub shares: bool,
    /// Whether the server answered any request of this run: without, whether the org shares is
    /// unknown, which a CI job says (B-2).
    pub answered: bool,
}

impl BuildAccess {
    /// Whether the run has a credential its build requests can carry (B-26).
    pub fn sends(&self) -> bool {
        self.credential.as_ref().is_some_and(BuildCredential::sends)
    }

    /// \[ADR 0202\] The run can send, and no answer of this run's said whether the org shares:
    /// its results lookup got no answer, or none yet when the wait for a check ran out (a
    /// sandbox's first request through its network's proxy is slower than that wait; C-174, ADR
    /// 0201). Silence is no "the org doesn't share": outside CI `open` says
    /// ([`crate::cmd::wrap`]), the one place that decides it; nothing remembered stands in.
    pub fn unanswered(&self) -> bool {
        self.sends() && !self.answered && !self.shares
    }

    /// B-25, B-48: no results lookup of this run said whether the org shares, though the run can
    /// send (a GitLab job with its ID token and no token to look results up with): `open` does.
    pub fn open_decides(&self) -> bool {
        matches!(
            self.credential,
            Some(BuildCredential::Gitlab(GitlabCi::Usable {
                looked_up: false,
                ..
            }))
        )
    }
}

/// The backend a run's results go to, as a saved fetch is compared with (B-36): its origin and
/// org, as a relay names them, and whether it answered any request of this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlace {
    pub host: String,
    pub org: String,
    pub answered: bool,
}

impl BuildPlace {
    fn of(base: &str, answered: bool) -> Option<BuildPlace> {
        let url = LedgerUrl::parse(base).ok()?;
        Some(BuildPlace {
            host: crate::credentials::origin(&url),
            org: hosted::org_of(base).unwrap_or_else(|| base.to_string()),
            answered,
        })
    }
}

/// What a relay's requests carry (B-26, B-31).
#[derive(Clone)]
pub enum BuildCredential {
    /// A person's or an agent's token.
    Token(String),
    /// GitHub Actions: where the job mints ID tokens, the request token that asks, and the
    /// job's digest (`cmd::build_session::github_job`), which its fingerprint is made of.
    GithubOidc {
        url: String,
        request_token: String,
        job: String,
    },
    /// B-48, B-49: GitLab CI, where only the job's ID token counts: the one home of what
    /// `HUSHRUN_ID_TOKEN` is for this run, usable or not.
    Gitlab(GitlabCi),
    /// \[ADR 0141, ADR 0193\] An agent token with no machine key here, as the run's results
    /// requests carry it ([`Keyless`]). Nothing here signs, so the run reads and uploads nothing.
    Keyless(Keyless),
}

/// \[ADR 0141, ADR 0193\] An agent token with no machine key here (C-141): what its requests carry.
/// One function decides it for the results client and every build client, `Server::keyless`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keyless {
    /// `HUSHRUN_TOKEN` sent as it is, with no key: `HUSHRUN_AUTH=bearer`, or a placeholder the
    /// hosted sandbox's network replaces.
    Bearer(String),
    /// `HUSHRUN_AUTH=proxy`: requests carry no token, and the sandbox's network adds the agent
    /// token for the backend's host.
    Proxy,
}

impl BuildCredential {
    /// Whether build requests can carry it: all but a GitLab job's ID token that is absent or
    /// can't be sent.
    pub fn sends(&self) -> bool {
        !matches!(
            self,
            BuildCredential::Gitlab(GitlabCi::Absent { .. } | GitlabCi::Unusable(_))
        )
    }
}

/// B-48: a GitLab CI job's credential for build blocks, from [`crate::gitlab_job::read`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitlabCi {
    /// `HUSHRUN_ID_TOKEN` isn't set: how to declare it, for the backend at this URL. Said where
    /// the org shares.
    Absent { declare: String },
    /// It is set and can't be sent: why. Said whatever the org does.
    Unusable(String),
    /// The job's ID token and key. `looked_up`: the run's results lookup carried it beside a
    /// token, so its answer says whether the org shares; without one, `open` says.
    Usable {
        job: crate::gitlab_job::Job,
        looked_up: bool,
    },
}

impl Backend {
    /// The backend a saved fetch must be from (B-36): a server, or the one the repository names
    /// while nothing here signs in to it, which is asked nothing. `None` when nothing names one.
    pub fn build_place(&self) -> Option<BuildPlace> {
        match &self.store {
            Store::Server(server) => BuildPlace::of(&server.base, server.ledger.answered_any()),
            Store::File(_, _, Local::SignedOut { base, .. }) => BuildPlace::of(base, false),
            Store::File(_, _, Local::Unnamed) => None,
        }
    }

    /// B-25: whether the org shares build blocks, asked with one results lookup of `key` (whose
    /// answer carries `Hushrun-Build: on` then, and is otherwise not read): for a command that
    /// doesn't share and only has a line to say where the org does. `false` for a directory,
    /// with nothing to send, and when the backend didn't answer.
    pub fn org_shares_blocks(&self, key: &Digest) -> bool {
        let Store::Server(server) = &self.store else {
            return false;
        };
        let sends = self.build_access().is_some_and(|access| access.sends());
        if sends {
            let _ = self.latest(key);
        }
        sends && server.ledger.build_sharing_seen()
    }

    /// What a relay needs (B-26, B-31): for a server, the credential its build requests carry.
    /// In CI that is the job's ID token and nothing else, also beside an agent token (B-31); in
    /// GitHub Actions with none, the credential is `None`, whatever token the job holds; in other
    /// CI with none, an agent token, which reads only. Elsewhere a person's or an agent's token; with
    /// none, no access. With `HUSHRUN_AUTH=proxy` or `bearer`, an agent token with no key here,
    /// which reads only (ADR 0193, [`Keyless`]). `None` for a directory.
    pub fn build_access(&self) -> Option<BuildAccess> {
        let Store::Server(server) = &self.store else {
            return None;
        };
        let url = LedgerUrl::parse(&server.base).ok()?;
        let agent_token = matches!(server.signer(), Signer::Agent);
        let keyless = server.keyless();
        // B-48: a GitLab job is CI for build blocks, also where nothing else says CI.
        let (credential, agent) = if server.in_ci || server.gitlab.is_some() {
            match (server.oidc.clone(), server.token.clone()) {
                (Some((url, request_token)), _) => {
                    let job =
                        crate::cmd::build_session::github_job(&|name| hushrun_ci::var_os(name))
                            .map_or_else(
                                || hushrun_build::origin::fingerprint(&request_token),
                                |job| job.digest,
                            );
                    (
                        Some(BuildCredential::GithubOidc {
                            url,
                            request_token,
                            job,
                        }),
                        false,
                    )
                }
                // In GitHub Actions without an ID token, nothing: whatever else the job holds,
                // sharing is off there (B-31).
                (None, _) if server.in_github => (None, false),
                // B-48: in GitLab CI the job's ID token, or nothing, whatever token it holds.
                (None, _) if server.gitlab.is_some() => {
                    let gitlab = match &server.gitlab {
                        Some(crate::gitlab_job::Token::Usable(job)) => GitlabCi::Usable {
                            job: job.clone(),
                            looked_up: server.token.is_some(),
                        },
                        Some(crate::gitlab_job::Token::Unusable(why)) => {
                            GitlabCi::Unusable(why.clone())
                        }
                        _ => GitlabCi::Absent {
                            declare: crate::gitlab_job::declare(&server.base),
                        },
                    };
                    (Some(BuildCredential::Gitlab(gitlab)), false)
                }
                // Anywhere else in CI an agent token reads the org's blocks, and writes none
                // (`hushrun_build::share::what_a_run_does`).
                (None, Some(token)) if agent_token => (Some(BuildCredential::Token(token)), true),
                // ADR 0193: so does an agent token with no key here, sent with no key or added
                // by the job's network, as one held would.
                (None, _) if keyless.is_some() => (keyless.map(BuildCredential::Keyless), true),
                (None, _) => (None, false),
            }
        } else if keyless.is_some() {
            // ADR 0193: an agent token with no key here (ADR 0141), the build requests' as the
            // results requests'.
            (keyless.map(BuildCredential::Keyless), true)
        } else {
            let token = server.token.clone()?;
            (Some(BuildCredential::Token(token)), agent_token)
        };
        Some(BuildAccess {
            base: server.base.clone(),
            host: crate::credentials::origin(&url),
            org: hosted::org_of(&server.base).unwrap_or_else(|| server.base.clone()),
            credential,
            agent,
            machine: if server.in_ci || server.gitlab.is_some() {
                None
            } else {
                server.key().ok().flatten()
            },
            shares: server.ledger.build_sharing_seen(),
            answered: server.ledger.answered_any(),
        })
    }
}

/// \[ADR 0069\] What a server answered one of the requests about a check's test files (results-v0
/// §3).
#[derive(Debug)]
pub enum UnitsCall {
    /// 200, and its body.
    Answered(serde_json::Value),
    /// 409, and its body: a stale write, with what the state is now.
    Conflict(serde_json::Value),
    /// 404 or 405: a server from before test files' results.
    Unsupported,
    /// Anything else but a server's failure (5xx, 429), which is an error, in the server's words.
    Refused(String),
}

impl Backend {
    /// \[ADR 0069\] `POST {base}/v0/units/<what>` with `body`: the batch lookup (`lookup`), or a
    /// check's reuse state (`reuse`). A directory, or a server asked with no credential, answers
    /// nothing (an error); a server that can't be reached is an error too.
    pub fn units_request(&self, what: &str, body: &serde_json::Value) -> anyhow::Result<UnitsCall> {
        let Store::Server(server) = &self.store else {
            return Err(anyhow!("this machine's directory has no server to ask"));
        };
        if server.reads_as.is_some() {
            return Err(anyhow!("{}: {NO_ID_TOKEN}", server.base));
        }
        let bytes = serde_json::to_vec(body)?;
        let (status, answer) = server
            .ledger
            .json_request_page("POST", &format!("v0/units/{what}"), Some(&bytes), None)
            .map_err(plain)?;
        // \[ADR 0069\] A server that fails, or asks to be asked later, after L-4's retries: it
        // wasn't reached, so a suspension waits in the outbox rather than being dropped.
        if status == 429 || (500..600).contains(&status) {
            return Err(anyhow!(
                "{}: {}",
                server.base,
                error_message(&answer).unwrap_or_else(|| format!("answered {status}"))
            ));
        }
        Ok(match status {
            200 => UnitsCall::Answered(
                serde_json::from_slice(&answer)
                    .map_err(|e| anyhow!("{}: the answer isn't JSON: {e}", server.base))?,
            ),
            409 => UnitsCall::Conflict(serde_json::from_slice(&answer).unwrap_or_default()),
            404 | 405 => UnitsCall::Unsupported,
            _ => UnitsCall::Refused(
                error_message(&answer)
                    .unwrap_or_else(|| format!("{} answered {status}", server.base)),
            ),
        })
    }

    /// \[ADR 0069\] Whether results go to a server, where a run's test files go with it in one
    /// request ([`Backend::record_with_units`]), rather than this machine's directory.
    pub fn is_server(&self) -> bool {
        matches!(self.store, Store::Server(_))
    }

    /// \[ADR 0069\] Records `result` under `key` with `units`, the results of the test files that
    /// ran, in one request to a server: `POST {base}/v0/runs/{key}` (results-v0 §3), signed as a
    /// result is. A server from before it (404, 405) records the result alone, as
    /// [`Backend::record`] does, and keeps no test file: `Ok(false)`. A directory records the
    /// result; the caller keeps the units beside it.
    ///
    /// \[RFC 0004 §3.8\] `units` come in the order whatever is cut is a pass of: failures, then
    /// test files' results, then tests' passes. At most [`MOST_RESULTS`] go, in a body of at most
    /// [`MOST_RUN_BYTES`], cut from the last ([`fitting`]); a server from before
    /// tests as the unit, which takes [`OLDER_MOST_RESULTS`], gets the first of them again; one that
    /// refuses `savedMs` with no test file reused gets the result again without it.
    pub fn record_with_units(
        &self,
        key: &Digest,
        result: &RunResult,
        units: &[crate::units::store::UnitRecord],
    ) -> anyhow::Result<UnitsKept> {
        let server = match &self.store {
            Store::Server(server) if !units.is_empty() => server,
            _ => {
                return self.record(key, result).map(|()| UnitsKept {
                    kept: true,
                    dropped: 0,
                    told: BTreeMap::new(),
                });
            }
        };
        if server.reads_as.is_some() {
            return Err(anyhow!("{}: not recorded: {NO_ID_TOKEN}", server.base));
        }
        let mut sent = fitting(result, units, MOST_RUN_BYTES);
        let mut result = std::borrow::Cow::Borrowed(result);
        loop {
            let (status, answer) = match self.post_units(server, key, &result, &units[..sent]) {
                Ok(answer) => answer,
                // \[ADR 0142\] The result waits, \[ADR 0198\] with its test files' results.
                Err(err) => return Err(self.kept_for_later(key, &result, &units[..sent], err)),
            };
            if status == 404 || status == 405 {
                return self.record(key, &result).map(|()| UnitsKept {
                    kept: false,
                    dropped: units.len(),
                    told: BTreeMap::new(),
                });
            }
            if (200..300).contains(&status) {
                return Ok(UnitsKept {
                    kept: true,
                    dropped: units.len() - sent,
                    told: told(&answer),
                });
            }
            // \[ADR 0198\] A server that failed after L-4's retries wasn't reached, as for a
            // result alone (C-143): the run waits on this machine, with its test files' results.
            if retryable(status) && status != 429 {
                let err = server.refused(status, &answer, "recording the result");
                let err = anyhow::Error::new(Unreachable(format!("{err:#}")));
                return Err(self.kept_for_later(key, &result, &units[..sent], err));
            }
            if sent > OLDER_MOST_RESULTS && older_limit(status, &answer) {
                sent = OLDER_MOST_RESULTS;
                continue;
            }
            if refuses_saved(status, &answer)
                && let Some(without) = without_saved(&result)
            {
                result = std::borrow::Cow::Owned(without);
                continue;
            }
            let err = server.refused(status, &answer, "recording the result");
            if status == 400 && error_code(&answer).as_deref() == Some("invalid") {
                *server.refusal.borrow_mut() = Some(Refusal::Invalid(
                    error_message(&answer).unwrap_or_else(|| "400 invalid".to_string()),
                ));
            }
            return Err(err);
        }
    }

    /// `POST {base}/v0/runs/{key}` with `result` and `units`, signed (ADR 0028): the status and
    /// the answer.
    fn post_units(
        &self,
        server: &Server,
        key: &Digest,
        result: &RunResult,
        units: &[crate::units::store::UnitRecord],
    ) -> anyhow::Result<(u16, Vec<u8>)> {
        // Keys as the protocol has them: 64 lowercase hex characters.
        let units: Vec<serde_json::Value> = units.iter().map(unit_json).collect();
        self.post_run(server, key, result, &units)
    }

    /// `POST {base}/v0/runs/{key}` with `result` and `units`, each as a run's body carries it,
    /// signed (ADR 0028): the status and the answer.
    fn post_run(
        &self,
        server: &Server,
        key: &Digest,
        result: &RunResult,
        units: &[serde_json::Value],
    ) -> anyhow::Result<(u16, Vec<u8>)> {
        let body = serde_json::to_vec(&json!({
            "schema": RUN_UNITS_SCHEMA,
            "result": result,
            "units": units,
        }))?;
        let machine = server.machine().map_err(|why| {
            *server.refusal.borrow_mut() = Some(Refusal::Machine(why.clone()));
            anyhow!("{}: not recorded: {why}", server.base)
        })?;
        let signature = machine.map(|machine| {
            (
                "Hushrun-Signature",
                machine.result_signature(&key.hex(), &body),
            )
        });
        let sent_at = crate::outbox::now_ms();
        let answer = server
            .ledger
            .json_request_with(
                "POST",
                &format!("v0/runs/{}", key.hex()),
                Some(&body),
                signature,
            )
            .map_err(plain_or_unreachable)?;
        if (200..300).contains(&answer.0) {
            server.took(key, result, sent_at);
        }
        Ok(answer)
    }
}

/// \[ADR 0069\] The schema of a run's result with its test files' results (results-v0 §3).
pub const RUN_UNITS_SCHEMA: &str = "hushrun.run-units/v0";

/// \[C-38\] The most bytes a lookup of hints answers: 3 hints of 2 MiB each, in base64, and room.
const MOST_HINTS_ANSWER: usize = 12 << 20;

impl Backend {
    /// \[C-38\] `POST {base}/v0/units/hints/lookup` with `body` (results-v0, Hints): the newest
    /// hints at a place. A directory, a server asked with no credential, or one that can't be
    /// reached is an error; one that said it keeps no hints this run isn't asked again.
    pub fn hints_lookup(&self, body: &serde_json::Value) -> anyhow::Result<UnitsCall> {
        let server = self.hint_server()?;
        if server.keeps_no_hints.get() {
            return Ok(UnitsCall::Unsupported);
        }
        let bytes = serde_json::to_vec(body)?;
        let (status, answer) = server
            .ledger
            .json_request_sized(
                "POST",
                "v0/units/hints/lookup",
                Some(&bytes),
                MOST_HINTS_ANSWER,
            )
            .map_err(plain)?;
        server.hints_answer(status, &answer)
    }

    /// \[C-38\] `PUT {base}/v0/units/hints/{sha256}?repository=&checkId=&address=&os=` with a
    /// hint's bytes, `query` its four values (results-v0, Hints). Never signed: a hint is never
    /// trusted.
    pub fn hint_put(
        &self,
        sha256: &Digest,
        query: &[(&str, String)],
        bytes: &[u8],
    ) -> anyhow::Result<UnitsCall> {
        let server = self.hint_server()?;
        if server.keeps_no_hints.get() {
            return Ok(UnitsCall::Unsupported);
        }
        let query = query
            .iter()
            .map(|(name, value)| format!("{name}={}", query_value(value)))
            .collect::<Vec<_>>()
            .join("&");
        let (status, answer) = server
            .ledger
            .put_bytes(&format!("v0/units/hints/{}", sha256.hex()), &query, bytes)
            .map_err(plain)?;
        server.hints_answer(status, &answer)
    }

    /// \[C-38\] Whether the server said, this run, that it keeps no hints: what the run says once.
    pub fn keeps_no_hints(&self) -> bool {
        matches!(&self.store, Store::Server(server) if server.keeps_no_hints.get())
    }

    /// The server hints are asked of, which has a credential to ask with.
    fn hint_server(&self) -> anyhow::Result<&Server> {
        let Store::Server(server) = &self.store else {
            return Err(anyhow!("this machine's directory has no server to ask"));
        };
        if server.reads_as.is_some() {
            return Err(anyhow!("{}: {NO_ID_TOKEN}", server.base));
        }
        Ok(server)
    }
}

impl Server {
    /// \[ADR 0194\] Keeps what the answers read since the last call said of how long checks take
    /// (C-194), one write a repository, \[ADR 0201\] the longest of a check's figures in one
    /// lookup, so that a server's `checkTimes` (a check's longest recent pass) outranks the time
    /// of the one pass it answers; and what was heard of the server (C-201): how long this
    /// process's first request took to be answered. Nothing of sharing is kept: a run whose lookup
    /// gave no answer lets `open` say (ADR 0202, [`BuildAccess::unanswered`]). Never in CI.
    fn keep_told(&self) {
        let told = std::mem::take(&mut *self.told.borrow_mut());
        if self.in_ci {
            return;
        }
        let Some(dir) = crate::check_here::directory() else {
            return;
        };
        let now = crate::outbox::now_ms();
        let answer_ms = self
            .ledger
            .first_answer()
            .map(|took| u64::try_from(took.as_millis()).unwrap_or(u64::MAX));
        if let Err(err) = crate::check_here::hear(&dir, &self.base, answer_ms, now) {
            tracing::debug!("what was heard of the server wasn't kept: {err}");
        }
        if told.is_empty() {
            return;
        }
        let mut by_repository: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
        for (repository, check, ms) in told {
            let longest = by_repository
                .entry(repository.to_ascii_lowercase())
                .or_default()
                .entry(check)
                .or_insert(ms);
            *longest = (*longest).max(ms);
        }
        for (repository, checks) in by_repository {
            let figures: Vec<(String, u64)> = checks.into_iter().collect();
            if let Err(err) = crate::check_here::tell(&dir, &self.base, &repository, &figures, now)
            {
                tracing::debug!("what the server said of its checks' times wasn't kept: {err}");
            }
        }
    }

    /// \[ADR 0190\] It took a record: a refusal for the org's plan no longer holds.
    fn took_a_record(&self) {
        if let Some(dir) = crate::outbox::directory() {
            crate::outbox::accepted(&dir, &self.base);
        }
    }

    /// \[ADR 0190\] An answer to a record that refuses it for the org's plan (402
    /// `quota_exceeded`) leaves its stamp, until the period's end the server states.
    fn refused_for_the_plan(&self, status: u16, answer: &[u8]) {
        let Some(quota) = Quota::from_answer(status, answer) else {
            return;
        };
        if self.in_ci {
            return;
        }
        let Some(dir) = crate::outbox::directory() else {
            return;
        };
        let until = quota
            .period_end
            .as_deref()
            .and_then(|end| end.parse::<jiff::Timestamp>().ok())
            .map(|end| end.as_millisecond());
        if let Err(err) = crate::outbox::refuse(
            &dir,
            &self.base,
            &quota.line(),
            until,
            crate::outbox::now_ms(),
        ) {
            tracing::debug!("the refusal's stamp wasn't kept: {err}");
        }
    }

    /// \[C-38\] What an answer to a request about hints is: as [`Backend::units_request`]'s, and
    /// 404 or 405 marks the server as keeping none, for the rest of the run.
    fn hints_answer(&self, status: u16, answer: &[u8]) -> anyhow::Result<UnitsCall> {
        if status == 429 || (500..600).contains(&status) {
            return Err(anyhow!(
                "{}: {}",
                self.base,
                error_message(answer).unwrap_or_else(|| format!("answered {status}"))
            ));
        }
        Ok(match status {
            200 | 201 => UnitsCall::Answered(
                serde_json::from_slice(answer)
                    .map_err(|e| anyhow!("{}: the answer isn't JSON: {e}", self.base))?,
            ),
            404 | 405 => {
                self.keeps_no_hints.set(true);
                UnitsCall::Unsupported
            }
            _ => UnitsCall::Refused(
                error_message(answer).unwrap_or_else(|| format!("{} answered {status}", self.base)),
            ),
        })
    }

    /// \[ADR 0067\] Whether nothing here could be sent with its requests: no token goes there,
    /// none is withheld from it, no login and no ID token, and it asks as no repository's CI.
    fn signed_out(&self) -> bool {
        self.credential == Credential::Nothing
            && self.token.is_none()
            && !self.withheld
            && self.reads_as.is_none()
    }

    /// Who signs this server's results: a person's token, an agent token, or nobody.
    /// B-31: whether this server's results lookups say they come from CI (`Hushrun-Ci`): a CI
    /// job whose credential is a person's or an agent's token. A job's ID token says who it is
    /// by itself, and a lookup with no credential asks as the repository's CI already. The
    /// relay's requests of such a run say the same (`hushrun_core::blocks::CI_HEADER`).
    /// B-48: the GitLab job's ID token, when it may be sent to this backend.
    fn gitlab_id_token(&self) -> Option<&crate::gitlab_job::IdToken> {
        match &self.gitlab {
            Some(crate::gitlab_job::Token::Usable(job)) => Some(&job.token),
            _ => None,
        }
    }

    /// \[ADR 0142\] Who an outbox entry is written and sent as (C-143): the credential's kind and
    /// whose it is (a login's email, else a digest of the token; nothing more for a session, which
    /// is renewed), so another account's or an agent's credential never sends a person's results,
    /// nor the other way round.
    fn outbox_credential(&self) -> String {
        let whose = match (&self.credential, &self.token) {
            (Credential::Login { email }, _) => email.clone(),
            // A session is renewed (C-142): any session at this server sends what another wrote.
            (Credential::Session { .. }, _) => String::new(),
            (_, Some(token)) => Digest::of(token.as_bytes()).hex()[..16].to_string(),
            (_, None) => String::new(),
        };
        format!("{}: {whose}", self.credential.named())
    }

    /// \[ADR 0171\] The server took `result`, this machine's result of `key`, in answer to a
    /// request sent at `sent_at`: the one place a pass becomes this machine's own (C-171), and a
    /// fail contests the one there is. Never in CI.
    fn took(&self, key: &Digest, result: &RunResult, sent_at: i64) {
        if self.in_ci {
            return;
        }
        let Some(dir) = crate::passes::directory() else {
            return;
        };
        if let Err(err) = crate::passes::recorded(
            &dir,
            key,
            &self.base,
            &self.outbox_credential(),
            result,
            sent_at,
        ) {
            tracing::debug!("this machine's own pass wasn't kept: {err}");
        }
    }

    fn says_ci(&self) -> bool {
        self.in_ci
            && matches!(
                self.credential,
                Credential::Token { .. } | Credential::Agent
            )
    }

    /// \[ADR 0141, ADR 0193\] The one place that decides whether this server's credential is an
    /// agent token with no machine key here, and what its requests carry then: `HUSHRUN_TOKEN`
    /// sent with no key (`Credential::Bearer`), or nothing, where the network adds it
    /// (`Credential::Proxy`). The results client signs nothing for it ([`Server::signer`]) and
    /// every build client takes it as an agent token's that reads only
    /// ([`Backend::build_access`]).
    fn keyless(&self) -> Option<Keyless> {
        match (&self.credential, &self.token) {
            (Credential::Bearer, Some(token)) => Some(Keyless::Bearer(token.clone())),
            (Credential::Proxy, None) => Some(Keyless::Proxy),
            _ => None,
        }
    }

    fn signer(&self) -> Signer {
        if self.keyless().is_some() {
            return Signer::Nobody;
        }
        let Some(token) = self.token.as_deref() else {
            return Signer::Nobody;
        };
        match self.credential {
            Credential::Login { .. } => Signer::Person,
            Credential::Token { agent: true } | Credential::Agent => Signer::Agent,
            Credential::Token { agent: false } if token.starts_with(USER_TOKEN_PREFIX) => {
                Signer::Person
            }
            _ => Signer::Nobody,
        }
    }

    /// \[ADR 0028\] The machine that signs this server's results, found once: for a person,
    /// this machine's key, registered at sign-in or now with `POST {base}/v0/machines` (C-18);
    /// for an agent, the key the environment names, made with its token. `None` when nobody
    /// signs. An error says what to do when a person or an agent has no key to sign with, or
    /// the server refused to register this machine.
    fn machine(&self) -> Result<Option<&crate::machine::Machine>, String> {
        match self.machine.get_or_init(|| self.find_machine()) {
            Ok(machine) => Ok(machine.as_ref()),
            Err(why) => Err(why.clone()),
        }
    }

    fn find_machine(&self) -> Result<Option<crate::machine::Machine>, String> {
        match (self.signer(), self.key()?) {
            (Signer::Person, Some(machine)) => self.register(machine).map(Some),
            (_, machine) => Ok(machine),
        }
    }

    /// The key that signs this server's results, without registering it: `None` when nobody
    /// signs; an error, what to do, when a person or an agent has no key to sign with.
    fn key(&self) -> Result<Option<crate::machine::Machine>, String> {
        match self.signer() {
            Signer::Nobody => Ok(None),
            // One key per agent, made with its token: never a person's key file left here, and
            // never one registered from a sandbox.
            Signer::Agent => match crate::machine::named() {
                Ok(Some(machine)) => Ok(Some(machine)),
                Ok(None) => Err(AGENT_NEEDS_ITS_KEY.to_string()),
                Err(err) => Err(format!("{err:#}")),
            },
            // \[ADR 0060\] In CI, a personal `HUSHRUN_TOKEN` signs with the key the job names, never
            // the one a person's sign-in left on the runner, as events don't (T-15).
            Signer::Person if self.in_ci => match crate::machine::named() {
                Ok(Some(machine)) => Ok(Some(machine)),
                Ok(None) => Err(CI_NEEDS_A_NAMED_KEY.to_string()),
                Err(err) => Err(format!("{err:#}")),
            },
            Signer::Person => match crate::machine::load() {
                Ok(Some(machine)) => Ok(Some(machine)),
                Ok(None) => Err(PERSON_NEEDS_A_MACHINE.to_string()),
                Err(err) => Err(format!("{err:#}")),
            },
        }
    }

    /// Where an earlier run kept that this machine is registered for `token` in this org, so a
    /// machine registers once per token and org.
    fn machine_marker(&self, token: &str) -> Option<PathBuf> {
        crate::context::cache_dir().map(|dir| {
            let key = format!("{token}\n{}", self.base);
            dir.join("machines")
                .join(&Digest::of(key.as_bytes()).hex()[..32])
        })
    }

    /// Whether `machine` signs here with no request first: no token to register it with, the
    /// sign-in registered it, or an earlier run did, or learned the server has no machines.
    fn registered(&self, machine: &crate::machine::Machine) -> bool {
        let Some(token) = self.token.as_deref() else {
            return true;
        };
        let keyid = machine.keyid();
        if self.signed_in_machine.as_deref() == Some(keyid.as_str()) {
            return true;
        }
        let remembered = self
            .machine_marker(token)
            .and_then(|path| std::fs::read_to_string(path).ok());
        remembered.as_deref().map(str::trim).is_some_and(|line| {
            line == format!("registered {keyid}") || line == format!("unsupported {keyid}")
        })
    }

    /// A person's machine, registered for the token in this org: by the sign-in, or now, once,
    /// with `POST {base}/v0/machines`, which a sign-in approved for no org, or for another,
    /// leaves to the first write. A server without machines (404, 405) ignores signatures, so
    /// the key still signs there. A refusal, such as 409 `machine_limit`, is what to do.
    fn register(
        &self,
        machine: crate::machine::Machine,
    ) -> Result<crate::machine::Machine, String> {
        let Some(token) = self.token.as_deref() else {
            return Ok(machine);
        };
        let keyid = machine.keyid();
        if self.registered(&machine) {
            return Ok(machine);
        }
        let marker = self.machine_marker(token);
        let body = json!({
            "key": machine.public_key().to_string(),
            "name": crate::machine::name(),
            "proof": machine.token_proof(token),
        });
        let answer = self.ledger.json_request(
            "POST",
            "v0/machines",
            Some(&serde_json::to_vec(&body).expect("JSON")),
        );
        let kept = match answer {
            Ok((200..=299, _)) => "registered",
            Ok((404 | 405, _)) => "unsupported",
            Ok((status, body)) => {
                let why = error_message(&body).unwrap_or_else(|| format!("{status}"));
                return Err(match error_code(&body).as_deref() {
                    // [ADR 0028, amended] Revoked from the dashboard: this machine needs a new key.
                    Some("machine_revoked") => format!(
                        "{why}. To make this machine a new key, remove {}, then run `hushrun login`",
                        machine.source
                    ),
                    _ => format!("{} didn't register this machine: {why}", self.base),
                });
            }
            Err(err) => {
                return Err(format!(
                    "{} didn't register this machine: {}",
                    self.base,
                    plain(err)
                ));
            }
        };
        if let Some(path) = marker {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
            let _ = std::fs::write(&path, format!("{kept} {keyid}\n"));
        }
        Ok(machine)
    }

    /// The error for an answer other than success, keeping why the server refused the caller.
    fn refused(&self, status: u16, body: &[u8], what: &str) -> anyhow::Error {
        let why = || error_message(body).unwrap_or_else(|| format!("{status}"));
        let machine = matches!(
            error_code(body).as_deref(),
            Some("machine_required" | "machine_unknown")
        );
        // \[ADR 0141\] A hosted sandbox's agent can't sign in: the platform's words, not the
        // server's (C-141).
        if let (401, Credential::Nothing, Some(words)) =
            (status, &self.credential, &self.no_credential)
        {
            *self.refusal.borrow_mut() = Some(Refusal::NoToken(words.clone()));
            return anyhow!("{}: {what}: {status}: {words}", self.base);
        }
        let kind = match status {
            401 if self.credential == Credential::Nothing => Some(Refusal::NoToken(why())),
            // \[ADR 0141\] The network was to add the credential, and didn't: not set up (C-141).
            401 if self.credential == Credential::Proxy => Some(Refusal::NoToken(format!(
                "this network added no credential for {}: with HUSHRUN_AUTH=proxy the platform's secrets add it to requests for that host",
                self.base
                    .split("://")
                    .nth(1)
                    .and_then(|rest| rest.split('/').next())
                    .unwrap_or(&self.base)
            ))),
            // ADR 0028: the result needs a machine's signature that counts, which the person or
            // the agent fixes as when they have no key.
            401 if machine => Some(Refusal::Machine(
                match (self.signer(), &self.credential) {
                    (_, Credential::Agent) => STRING_NEEDS_REPLACING,
                    (Signer::Agent, _) => AGENT_NEEDS_ITS_KEY,
                    _ if self.in_ci => CI_NEEDS_A_NAMED_KEY,
                    _ => PERSON_NEEDS_A_MACHINE,
                }
                .to_string(),
            )),
            401 | 403 => Some(Refusal::Credential(why())),
            429 => Some(Refusal::Limited(why())),
            // ADR 0032: a record the org's plan doesn't allow; any other 402 says nothing more.
            402 => Quota::from_answer(status, body).map(|quota| Refusal::Quota(Box::new(quota))),
            _ => None,
        };
        *self.refusal.borrow_mut() = kind;
        refusal(&self.base, status, body, what)
    }
}

/// \[ADR 0067\] [`Backend::sweep`] of the directory `dir`. Its stamp, [`SWEPT`], is written whole
/// before anything goes, so that runs at once mostly leave the sweep to one; two that both sweep
/// delete the same files, and a sweep stopped halfway is finished by the next. A file goes only
/// when its name is a ULID older than the cutoff, which no new run writes, so no sweep takes a
/// result newer than its own cutoff; anything else in the directory stays. A key directory left
/// empty goes too, and a run that wanted it makes it again (L-3). A clock behind the stamp's
/// sweeps by its own time.
fn sweep(dir: &Path, now: Time) {
    let stamp = dir.join(SWEPT);
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|text| Time::parse(text.trim()).ok());
    if last.is_some_and(|last| (0..SWEEP_EVERY_MS).contains(&now.millis_since(last))) {
        return;
    }
    // Without a stamp, every run would sweep: none does.
    if let Err(err) = crate::cmd::setup::write(&stamp, &format!("{now}\n")) {
        tracing::debug!("{}: not swept: {err:#}", stamp.display());
        return;
    }
    let cutoff = now.millis().saturating_sub(KEPT_FOR_MS);
    let mut gone = 0usize;
    // \[ADR 0068\] Unit results, and the runs they went with, are this machine's too (C-33).
    for prefix in [
        PREFIX,
        SKIP_PREFIX,
        crate::units::store::ENTRIES,
        crate::units::store::RUNS,
    ] {
        let top = dir.join(prefix);
        let Ok(keys) = std::fs::read_dir(&top) else {
            continue;
        };
        for key in keys.flatten() {
            let key = key.path();
            if !key.is_dir() {
                continue;
            }
            let Ok(files) = std::fs::read_dir(&key) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let old = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".json"))
                    .and_then(hushrun_ledger::ulid_millis)
                    .is_some_and(|finished| finished < cutoff);
                if !old {
                    continue;
                }
                match std::fs::remove_file(file.path()) {
                    Ok(()) => gone += 1,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => tracing::debug!("{}: {err}", file.path().display()),
                }
            }
            // Only an empty one goes: one a run has just written to stays.
            let _ = std::fs::remove_dir(&key);
        }
    }
    tracing::debug!(
        "{}: swept {gone} results from before {cutoff}",
        dir.display()
    );
}

/// `text` for a URL's query.
fn query_value(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(byte).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// Whether `token` is an agent token (`hra_…`).
pub fn is_agent_token(token: &str) -> bool {
    token.starts_with(AGENT_TOKEN_PREFIX)
}

/// A backend's error without the ledger's wording around it.
/// \[ADR 0142\] A request that didn't reach its server, or that the server failed (C-143): what
/// the outbox keeps a result for.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

/// [`plain`], but a server out of reach is an [`Unreachable`], which the outbox reads.
pub fn plain_or_unreachable(err: LedgerError) -> anyhow::Error {
    match err {
        LedgerError::Unavailable(m) => anyhow::Error::new(Unreachable(m)),
        err => plain(err),
    }
}

/// Whether a server's status is a failure a later try may get past: 5xx, 408 and 429.
fn retryable(status: u16) -> bool {
    status >= 500 || status == 408 || status == 429
}

pub fn plain(err: LedgerError) -> anyhow::Error {
    match err {
        LedgerError::NotFound(m)
        | LedgerError::AlreadyExists(m)
        | LedgerError::Denied(m)
        | LedgerError::Unavailable(m)
        | LedgerError::Invalid(m) => anyhow!(m),
        // ADR 0032: the server's message, and where to upgrade.
        LedgerError::Quota(quota) => anyhow!(quota.line()),
    }
}

/// What a server's answer other than success says, in its own words when it sent some.
pub fn refusal(base: &str, status: u16, body: &[u8], what: &str) -> anyhow::Error {
    match error_message(body) {
        Some(message) => anyhow!("{base}: {what}: {status}: {message}"),
        None if status == 404 => {
            anyhow!("{base}: {what}: 404: no results backend answers at this URL")
        }
        None => anyhow!("{base}: {what}: {status}"),
    }
}

/// The message of a server's `{"error": {"code", "message"}}`.
pub fn error_message(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value["error"]["message"].as_str().map(str::to_string)
}

/// The code of a server's `{"error": {"code", "message"}}`.
pub fn error_code(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value["error"]["code"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: C-174
    #[test]
    fn a_lookup_waits_for_what_is_left_of_the_checks_budget() {
        use Elsewhere::{Possible, Unlikely};
        let ms = Duration::from_millis;
        let wait = |elsewhere, known, variable, spent| {
            lookup_wait(false, elsewhere, false, known, None, None, variable, spent)
        };
        // Code only this machine has, of a check that took 5 s here: 100 ms and a twentieth,
        // less 30 ms for what follows the lookup.
        assert_eq!(
            wait(Unlikely, Some(5000), None, ms(0)),
            Some((ms(320), WaitFor::Budget))
        );
        assert_eq!(
            wait(Unlikely, Some(0), None, ms(0)),
            Some((ms(70), WaitFor::Budget))
        );
        // Less what the run already spent, the digest for one, and never under 10 ms.
        assert_eq!(
            wait(Unlikely, Some(5000), None, ms(80)),
            Some((ms(240), WaitFor::Budget))
        );
        assert_eq!(
            wait(Unlikely, Some(0), None, ms(65)),
            Some((ms(10), WaitFor::Budget))
        );
        assert_eq!(
            wait(Unlikely, Some(0), None, ms(500)),
            Some((ms(10), WaitFor::Budget))
        );
        // Never past the run's budget for its requests (L-4).
        assert_eq!(
            wait(Unlikely, Some(3_600_000), None, ms(0)),
            Some((SERVER_BUDGET, WaitFor::Budget))
        );
        // A check this machine never ran: a second, wherever the code may have passed.
        for elsewhere in [Possible, Unlikely] {
            assert_eq!(
                wait(elsewhere, None, None, ms(0)),
                Some((ms(970), WaitFor::NeverRanHere))
            );
            assert_eq!(
                wait(elsewhere, None, None, ms(200)),
                Some((ms(770), WaitFor::NeverRanHere))
            );
        }
        // Pushed code, which CI or another machine may have passed: a second at least, however
        // fast the check was here; a long check's budget when that is more.
        assert_eq!(
            wait(Possible, Some(200), None, ms(0)),
            Some((ms(970), WaitFor::Pushed))
        );
        assert_eq!(
            wait(Possible, Some(200), None, ms(100)),
            Some((ms(870), WaitFor::Pushed))
        );
        assert_eq!(
            wait(Possible, Some(60_000), None, ms(0)),
            Some((ms(3070), WaitFor::Pushed))
        );
        assert_eq!(
            wait(Possible, Some(0), None, ms(5000)),
            Some((ms(10), WaitFor::Pushed))
        );
        // \[ADR 0174\] Code this machine passed, whose pass the server took, past the window in
        // which that skips unasked: the server holds a pass, as for pushed code.
        assert_eq!(
            lookup_wait(false, Unlikely, true, Some(200), None, None, None, ms(0)),
            Some((ms(970), WaitFor::PassedHere))
        );
        assert_eq!(
            lookup_wait(
                false,
                Unlikely,
                true,
                Some(60_000),
                None,
                None,
                None,
                ms(100)
            ),
            Some((ms(2970), WaitFor::PassedHere))
        );
        assert_eq!(
            lookup_wait(false, Possible, true, Some(200), None, None, None, ms(0)),
            Some((ms(970), WaitFor::Pushed))
        );
        assert_eq!(
            lookup_wait(false, Unlikely, true, None, None, None, None, ms(0)),
            Some((ms(970), WaitFor::NeverRanHere))
        );
        // The variable says another length, whatever was spent and wherever the code may have
        // passed; 0 is the budget alone; anything else is no value.
        for elsewhere in [Possible, Unlikely] {
            assert_eq!(
                wait(elsewhere, Some(0), Some("400"), ms(300)),
                Some((ms(400), WaitFor::Variable))
            );
            assert_eq!(
                wait(elsewhere, None, Some(" 400 "), ms(0)),
                Some((ms(400), WaitFor::Variable))
            );
            assert_eq!(wait(elsewhere, None, Some("0"), ms(0)), None);
            assert_eq!(wait(elsewhere, Some(5000), Some("0"), ms(0)), None);
            assert_eq!(
                wait(elsewhere, Some(0), Some("60000"), ms(0)),
                Some((SERVER_BUDGET, WaitFor::Variable))
            );
        }
        assert_eq!(
            wait(Unlikely, Some(0), Some("soon"), ms(0)),
            Some((ms(70), WaitFor::Budget))
        );
        assert_eq!(
            wait(Unlikely, Some(0), Some(""), ms(0)),
            Some((ms(70), WaitFor::Budget))
        );
        assert_eq!(
            wait(Possible, Some(0), Some("-5"), ms(0)),
            Some((ms(970), WaitFor::Pushed))
        );
        // \[ADR 0194\] A check this machine never ran, which the server said takes 4 minutes or
        // 100 s: 100 ms and a twentieth of that, as for one it ran, within L-4; \[ADR 0201\] and
        // at least a second, wherever the code is: another sandbox may have made the same change.
        let told = |elsewhere, told: u64, spent| {
            lookup_wait(
                false,
                elsewhere,
                false,
                None,
                Some(told),
                None,
                None,
                ms(spent),
            )
        };
        for elsewhere in [Possible, Unlikely] {
            assert_eq!(
                told(elsewhere, 240_000, 60),
                Some((SERVER_BUDGET, WaitFor::TimeElsewhere))
            );
            assert_eq!(
                told(elsewhere, 100_000, 60),
                Some((ms(5010), WaitFor::TimeElsewhere))
            );
        }
        assert_eq!(
            told(Possible, 2000, 0),
            Some((ms(970), WaitFor::TimeElsewhere))
        );
        assert_eq!(
            told(Unlikely, 2000, 0),
            Some((ms(970), WaitFor::TimeElsewhere))
        );
        assert_eq!(
            lookup_wait(false, Unlikely, true, None, Some(2000), None, None, ms(0)),
            Some((ms(970), WaitFor::TimeElsewhere))
        );
        // What this machine measured outranks what the server said.
        assert_eq!(
            lookup_wait(
                false,
                Unlikely,
                false,
                Some(5000),
                Some(240_000),
                None,
                None,
                ms(0)
            ),
            Some((ms(320), WaitFor::Budget))
        );
        // The variable outranks both.
        assert_eq!(
            lookup_wait(
                false,
                Possible,
                false,
                None,
                Some(240_000),
                Some(3000),
                Some("400"),
                ms(0)
            ),
            Some((ms(400), WaitFor::Variable))
        );
        // In CI a run waits for its answer as L-4 says, whatever else holds.
        for elsewhere in [Possible, Unlikely] {
            for known in [None, Some(0), Some(5000)] {
                for variable in [None, Some("400"), Some("0")] {
                    for passed_here in [false, true] {
                        assert_eq!(
                            lookup_wait(
                                true,
                                elsewhere,
                                passed_here,
                                known,
                                known,
                                known,
                                variable,
                                ms(0)
                            ),
                            None
                        );
                    }
                }
            }
        }
    }

    // covers: C-174, C-201
    #[test]
    fn a_lookup_that_may_decide_a_skip_waits_twice_the_last_answer_here_up_to_three_seconds() {
        use Elsewhere::{Possible, Unlikely};
        let ms = Duration::from_millis;
        let wait = |elsewhere, known, told, answer| {
            lookup_wait(false, elsewhere, false, known, told, answer, None, ms(0))
        };
        // A laptop, whose answers take 0.3 s: the second it always was.
        assert_eq!(least_deciding_wait(Some(300)), (ms(1000), false));
        assert_eq!(least_deciding_wait(None), (ms(1000), false));
        assert_eq!(
            wait(Unlikely, None, Some(200), Some(300)),
            Some((ms(970), WaitFor::TimeElsewhere))
        );
        // A sandbox, whose first request takes 1.2 s: twice that, for a check never run here,
        // which the server said takes 200 ms or nothing, wherever the code is; and for pushed
        // code this machine ran the check on.
        assert_eq!(least_deciding_wait(Some(1200)), (ms(2400), true));
        for elsewhere in [Possible, Unlikely] {
            for told in [None, Some(200), Some(1000)] {
                assert_eq!(
                    wait(elsewhere, None, told, Some(1200)),
                    Some((ms(2370), WaitFor::AnswerHere))
                );
            }
        }
        assert_eq!(
            wait(Possible, Some(200), None, Some(1200)),
            Some((ms(2370), WaitFor::AnswerHere))
        );
        // Code only this machine has, of a check it ran: the check's budget alone, as before.
        assert_eq!(
            wait(Unlikely, Some(200), None, Some(1200)),
            Some((ms(80), WaitFor::Budget))
        );
        // A long check's own budget, when it is more, keeps its reason.
        assert_eq!(
            wait(Possible, None, Some(100_000), Some(1200)),
            Some((ms(5070), WaitFor::TimeElsewhere))
        );
        assert_eq!(
            wait(Possible, Some(100_000), None, Some(1200)),
            Some((ms(5070), WaitFor::Pushed))
        );
        // A cold start's 8 s answer makes no short check wait more than 3 s.
        assert_eq!(least_deciding_wait(Some(8000)), (ms(3000), true));
        assert_eq!(
            wait(Unlikely, None, None, Some(8000)),
            Some((ms(2970), WaitFor::AnswerHere))
        );
    }

    fn pass(provider: Provider, job: Option<&str>) -> RunResult {
        RunResult {
            schema: RESULT_SCHEMA.into(),
            check: CheckName::new("unit").unwrap(),
            result: Verdict::Pass,
            exit_code: Some(0),
            command: vec!["x".into()],
            cwd: String::new(),
            scope: ScopeName::new("default").unwrap(),
            digest: Digest::of(b"x"),
            external: Vec::new(),
            revision: None,
            repository: None,
            started_at: Time::parse("2026-11-02T00:00:00Z").unwrap(),
            duration_ms: 1,
            saved_ms: None,
            provider,
            job: job.map(str::to_string),
            variant: None,
            run_url: None,
            tool: "hushrun".into(),
            invoked_by: None,
            environment: None,
            reports: None,
            ran_anyway: None,
            units: None,
        }
    }

    // covers: C-27
    #[test]
    fn a_summary_that_doesnt_read_never_stops_a_result_reading() {
        let mut record = serde_json::to_value(pass(Provider::Github, None)).unwrap();
        assert!(record.get("reports").is_none(), "no summary, no field");
        for odd in [
            serde_json::json!("1,204 tests"),
            serde_json::json!({"tests": {"total": -1}}),
        ] {
            record["reports"] = odd;
            let read: RunResult = serde_json::from_value(record.clone()).unwrap();
            assert_eq!(read.reports, None);
        }
        record["reports"] =
            serde_json::json!({"tests": {"total": 3, "failed": 1, "errors": 0, "skipped": 0}});
        let read: RunResult = serde_json::from_value(record).unwrap();
        assert_eq!(read.reports.unwrap().tests.unwrap().failed, 1);
    }

    // covers: C-10
    #[test]
    fn a_ci_pass_counts_in_its_own_job() {
        let here = Some("test@linux/amd64");
        let counts = |result: RunResult, job| result.counts_in(job, None);
        // Its own, whichever workflow's file it was in, and no other.
        assert!(counts(pass(Provider::Github, here), here));
        assert!(!counts(
            pass(Provider::Github, Some("lint@linux/amd64")),
            here
        ));
        // The same job on another system.
        assert!(!counts(
            pass(Provider::Github, Some("test@darwin/arm64")),
            here
        ));
        assert!(!counts(
            pass(Provider::Gitlab, Some("t 1/3@linux/amd64")),
            Some("t 2/3@linux/amd64")
        ));
        // Laptops and agents stand in for CI, as C-9 says.
        assert!(counts(pass(Provider::Local, None), here));
        // From before results named their job, a CI that names jobs can't say whose it is.
        assert!(!counts(pass(Provider::Github, None), here));
        assert!(!counts(pass(Provider::Gitlab, None), here));
        assert!(!counts(pass(Provider::Buildkite, None), here));
        // A CI that names none stays as it was.
        assert!(counts(pass(Provider::Generic, None), here));
        // A run nothing names a job for takes any pass, as it did.
        assert!(counts(pass(Provider::Github, Some("a@b/c")), None));
        assert!(counts(pass(Provider::Github, None), None));
    }

    // covers: C-10, C-14
    #[test]
    fn a_variants_pass_counts_for_that_variant_only() {
        let here = Some("test@linux/amd64");
        let of = |provider, job, key: Option<&str>| RunResult {
            variant: key.map(|key| Variant {
                key: key.to_string(),
                label: "18".to_string(),
            }),
            ..pass(provider, job)
        };
        let (a, b) = (Some("sha256:aa"), Some("sha256:bb"));
        assert!(of(Provider::Github, here, a).counts_in(here, a));
        assert!(!of(Provider::Github, here, b).counts_in(here, a));
        // A pass of the job without variants doesn't stand in for one of its variants, nor the
        // other way round.
        assert!(!of(Provider::Github, here, None).counts_in(here, a));
        assert!(!of(Provider::Github, here, a).counts_in(here, None));
        // No pass from outside CI ran as any one variant (D3).
        assert!(!of(Provider::Local, None, None).counts_in(here, a));
        assert!(!of(Provider::Generic, None, None).counts_in(here, a));
        // Outside CI, any pass stands in, as before.
        assert!(of(Provider::Github, here, a).counts_in(None, None));
    }

    // covers: C-10
    #[test]
    fn a_variant_that_doesnt_read_never_stops_a_result_reading() {
        let mut record = serde_json::to_value(pass(Provider::Github, None)).unwrap();
        assert!(record.get("variant").is_none(), "no variant, no field");
        record["variant"] = serde_json::json!("node 20");
        let read: RunResult = serde_json::from_value(record.clone()).unwrap();
        assert_eq!(read.variant, None);
        record["variant"] = serde_json::json!({"key": "sha256:aa", "label": "20", "more": 1});
        let read: RunResult = serde_json::from_value(record).unwrap();
        assert_eq!(read.variant.unwrap().key, "sha256:aa");
    }

    // covers: C-9, C-25
    #[test]
    fn a_key_holds_external_inputs_and_a_rule_only_when_there_is_one() {
        // C-9's three examples, worked out with Python's json and hashlib.
        let check = CheckName::new("unit").unwrap();
        let command = ["vitest".to_string(), "run".to_string()];
        let scope = ScopeName::default_scope();
        let digest = format!("sha256:{}", "1".repeat(64)).parse().unwrap();
        let without = key(&check, &command, "", &scope, &digest, &[], None, None, None).unwrap();
        assert_eq!(
            without.hex(),
            "1abcbeed3a0264f77f5da8fad0aa13880079d906e0708bc931cbca454b345425"
        );
        let cli = ExternalInput {
            path: "../cli".into(),
            digest: format!("sha256:{}", "2".repeat(64)).parse().unwrap(),
        };
        let with = key(
            &check,
            &command,
            "",
            &scope,
            &digest,
            &[cli],
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            with.hex(),
            "853ae97a48a239d2f64a5079d77204544acd3aa5350167385dac1dbd557539ee"
        );
        let rule = Policy::parse(
            "hushrun.yaml",
            b"version: 1\nrepository: github.com/acme/app\ncounts_from: {go: \"1.25\", os: linux}\n",
        )
        .unwrap();
        let (ruled, found) =
            run_key(Some(&rule), &check, &command, "", &scope, &digest, &[]).unwrap();
        assert_eq!(
            found.as_ref().map(Rule::normal),
            Some(json!({"go": ["1.25"], "os": ["linux"]}))
        );
        assert_eq!(
            ruled.hex(),
            "7a6794efe55fb3b588d8677119e52de0a035ed3f6e772da188f7136839d8d40b"
        );
        // B-67: a hushrun.yaml that names a baked store's signer is another key: a pull request
        // that adds one gets results its base never reuses. One that names none adds nothing.
        let signed = Policy::parse(
            "hushrun.yaml",
            b"version: 1\nrepository: github.com/acme/app\nbuild:\n  baked:\n    signers:\n      - issuer: https://token.actions.githubusercontent.com\n        subject: https://github.com/acme/app/.github/workflows/bake.yml@refs/heads/main\n",
        )
        .unwrap();
        let (with_signer, _) =
            run_key(Some(&signed), &check, &command, "", &scope, &digest, &[]).unwrap();
        assert_ne!(with_signer, without);
        let dated = Policy::parse(
            "hushrun.yaml",
            b"version: 1\nrepository: github.com/acme/app\nbuild:\n  baked:\n    not_before: 2026-11-21T00:00:00Z\n",
        )
        .unwrap();
        assert_eq!(dated.build_baked.not_before, Some(1_795_219_200_000));
        let (with_date, _) =
            run_key(Some(&dated), &check, &command, "", &scope, &digest, &[]).unwrap();
        assert_ne!(with_date, without);
        assert_ne!(with_date, with_signer);
        // `anywhere`, and no hushrun.yaml, add nothing.
        let anywhere = Policy::parse(
            "hushrun.yaml",
            b"version: 1\nrepository: github.com/acme/app\ncounts_from: anywhere\n",
        )
        .unwrap();
        for policy in [Some(&anywhere), None] {
            let (same, rule) = run_key(policy, &check, &command, "", &scope, &digest, &[]).unwrap();
            assert_eq!(same, without);
            assert_eq!(rule, None);
        }
    }

    // covers: B-63, C-9
    #[test]
    fn a_run_that_accepts_an_unverified_baked_store_has_a_key_of_its_own() {
        use std::ffi::OsString;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("baked.json"), b"{\"one\": 1}").unwrap();
        let folder = dir.path().as_os_str().to_os_string();
        let env = |untrusted: Option<&'static str>, lower: Option<OsString>| {
            move |name: &str| match name {
                "HUSHRUN_BUILD_LOWER_UNTRUSTED" => untrusted.map(OsString::from),
                "HUSHRUN_BUILD_LOWER" => lower.clone().or_else(|| Some(OsString::new())),
                _ => None,
            }
        };
        // No say-so, or nothing named: nothing in the key.
        assert_eq!(baked_say_so(&env(None, Some(folder.clone()))), None);
        assert_eq!(baked_say_so(&env(Some("1"), None)), None);
        assert_eq!(baked_say_so(&env(Some("0"), Some(folder.clone()))), None);
        let said = baked_say_so(&env(Some("1"), Some(folder.clone()))).unwrap();
        assert_eq!(
            said,
            hushrun_core::blocks::Hex32::sha256(b"{\"one\": 1}").to_string()
        );
        // Another store is another key; so is the say-so against the key CI looks for.
        let check = CheckName::new("unit").unwrap();
        let scope = ScopeName::default_scope();
        let digest = format!("sha256:{}", "1".repeat(64)).parse().unwrap();
        let ci = key(&check, &[], "", &scope, &digest, &[], None, None, None).unwrap();
        let accepted = key(
            &check,
            &[],
            "",
            &scope,
            &digest,
            &[],
            None,
            None,
            Some(&said),
        )
        .unwrap();
        let other = key(&check, &[], "", &scope, &digest, &[], None, None, Some("x")).unwrap();
        assert_ne!(ci, accepted);
        assert_ne!(other, accepted);
        let gone = tempfile::tempdir().unwrap();
        assert_eq!(
            baked_say_so(&env(
                Some("1"),
                Some(gone.path().join("none").into_os_string())
            ))
            .as_deref(),
            Some("unreadable")
        );
    }

    // covers: C-12
    #[test]
    fn a_runs_body_sends_the_results_that_fit_its_limit_cutting_the_last() {
        let record = |n: u8, result: &str| {
            crate::units::store::UnitRecord::new(Digest::of(&[n]), result == "pass", 12)
        };
        let units: Vec<_> = (0..10)
            .map(|n| record(n, if n < 2 { "fail" } else { "pass" }))
            .collect();
        let result = pass(Provider::Github, None);
        let body = |n: usize| {
            let units: Vec<serde_json::Value> = units[..n]
                .iter()
                .map(|u| json!({"key": u.key.hex(), "result": u.result, "durationMs": u.duration_ms}))
                .collect();
            serde_json::to_vec(
                &json!({"schema": RUN_UNITS_SCHEMA, "result": &result, "units": units}),
            )
            .unwrap()
            .len()
        };
        // Room for every one: all go; for six and a byte short of seven, the first six.
        assert_eq!(fitting(&result, &units, body(10)), 10);
        assert_eq!(fitting(&result, &units, body(7) - 1), 6);
        assert_eq!(fitting(&result, &units, body(6)), 6);
        // Never past the count, whatever the room.
        assert_eq!(fitting(&result, &units, usize::MAX), 10);
        assert_eq!(fitting(&result, &units, body(0)), 0);
    }

    // covers: C-164
    #[test]
    fn a_records_answer_tells_flaky_units_only_when_it_reads_as_one() {
        let k = Digest::of(b"k").hex();
        let item =
            json!({"events": 3, "inOneRun": 1, "lastAt": "2026-11-25T10:00:00.000Z", "by": "key"});
        let want = Told {
            events: 3,
            in_one_run: 1,
            last_at: "2026-11-25T10:00:00.000Z".into(),
        };
        let answer = |v: serde_json::Value| told(v.to_string().as_bytes());
        assert_eq!(
            answer(json!({"flaky": {&k: &item}}))[&Digest::of(b"k")],
            want
        );
        // A resend outside CI that the server kept once still tells.
        assert_eq!(
            answer(json!({"duplicate": true, "flaky": {&k: &item}})).len(),
            1
        );
        // Nothing to tell: an answer of `{}`, `{"duplicate": true}`, one that isn't JSON or an
        // object, one past 64 KiB, an item with no events or a key that isn't one.
        assert!(answer(json!({})).is_empty());
        assert!(answer(json!({"duplicate": true})).is_empty());
        assert!(told(b"<html>").is_empty() && told(b"").is_empty());
        assert!(answer(json!("flaky")).is_empty());
        assert!(answer(json!({"flaky": {&k: {"events": 0}}})).is_empty());
        assert!(answer(json!({"flaky": {"nothex": &item, &k: {"events": "3"}}})).is_empty());
        let mut big = json!({"flaky": {&k: &item}, "pad": "x".repeat(MOST_ANSWER_BYTES)});
        assert!(answer(big.take()).is_empty());
    }

    // covers: C-160, C-161, C-162
    #[test]
    fn a_units_level_again_and_retry_go_in_its_json_and_the_most_a_run_sends_still_fit() {
        use crate::units::store::{Again, Level, UnitRecord};
        let plain = UnitRecord::new(Digest::of(b"a"), true, 3);
        assert_eq!(
            unit_json(&plain),
            json!({"key": Digest::of(b"a").hex(), "result": "pass", "durationMs": 3})
        );
        let told = UnitRecord {
            level: Some(Level::Test),
            again: Some(Again::Pass),
            retried: true,
            ..UnitRecord::new(Digest::of(b"b"), false, 4)
        };
        assert_eq!(
            unit_json(&told),
            json!({"key": Digest::of(b"b").hex(), "result": "fail", "durationMs": 4,
                   "level": "test", "again": "pass", "retried": true})
        );
        // Every result a test's pass, with its level, and a thousand fails that say everything:
        // the most a run sends still fits a body.
        let units: Vec<UnitRecord> = (0..MOST_RESULTS as u32)
            .map(|n| {
                let failed = n < 1_000;
                UnitRecord {
                    level: Some(Level::Test),
                    again: failed.then_some(Again::Pass),
                    retried: failed,
                    ..UnitRecord::new(Digest::of(&n.to_le_bytes()), !failed, 123_456)
                }
            })
            .collect();
        let result = pass(Provider::Github, None);
        assert_eq!(fitting(&result, &units, MOST_RUN_BYTES), MOST_RESULTS);
    }
}
