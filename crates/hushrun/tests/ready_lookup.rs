//! \[ADR 0183\] `hushrun ready` asks for every check's result in one request (C-12): `POST
//! {base}/v0/lookup`, in pages of 100 keys, answered for each key as `GET {base}/v0/results/{key}`
//! would be; one key at a time from a server from before it, for the rest of the process.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

use hushrun_testkit::env::Hermetic as _;
use hushrun_testkit::fake_results::{FakeResults, Seen};
use hushrun_testkit::git;
use serde_json::{Value, json};

/// Variables a test must never inherit: these tests may run in CI, or under a coding agent.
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
    "HUSHRUN_CONFIG",
    "HUSHRUN_FORMAT",
    "HUSHRUN_HOST",
    "HUSHRUN_INSIDE_RUN",
    "HUSHRUN_INVOKED_BY",
    "HUSHRUN_LOG",
    "HUSHRUN_OWN_PASS_SECONDS",
    "HUSHRUN_PROVIDER",
    "HUSHRUN_BUILD",
    "HUSHRUN_BUILD_SESSION",
    "RUSTC_WRAPPER",
    "npm_lifecycle_event",
];

/// A repository whose package.json wraps `checks` checks, `c0`, `c1`…, each `sh checks/test.sh`,
/// with a cache of its own and the fake as its backend.
struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    backend: String,
}

impl Repo {
    fn new(fake: &FakeResults, checks: usize) -> Repo {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("real path");
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("checks")).expect("mkdir");
        let scripts: serde_json::Map<String, Value> = (0..checks)
            .map(|n| {
                (
                    format!("c{n}"),
                    json!(format!("hushrun run c{n} -- sh checks/test.sh")),
                )
            })
            .collect();
        let package = json!({"name": "shop", "scripts": scripts});
        std::fs::write(
            repo.join("package.json"),
            serde_json::to_string_pretty(&package).expect("json"),
        )
        .expect("write");
        std::fs::write(repo.join("checks/test.sh"), "exit 0\n").expect("write");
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
            backend: fake.url(),
        }
    }

    fn hushrun(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hushrun"));
        cmd.env("HUSHRUN_TEST_AUDIT", "at-least-one");
        for var in CLEARED {
            cmd.env_remove(var);
        }
        cmd.hermetic();
        cmd.current_dir(&self.repo)
            .env("HUSHRUN_BACKEND", &self.backend)
            .env("HUSHRUN_TOKEN", FakeResults::TOKEN)
            .env("HUSHRUN_CACHE_DIR", self.root.join("cache"))
            .env(
                "HUSHRUN_CREDENTIALS",
                self.root.join("none/credentials.json"),
            )
            .env("HUSHRUN_NO_UPDATE_CHECK", "1")
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args);
        cmd.output().expect("hushrun")
    }

    /// `hushrun run NAME -- sh checks/test.sh`, which passes.
    fn pass(&self, name: &str) {
        let out = self.hushrun(&["run", name, "--", "sh", "checks/test.sh"]);
        assert!(out.status.success(), "{name}: {}", stderr(&out));
    }

    /// `hushrun ready --format json`'s checks.
    fn ready(&self) -> Value {
        let out = self.hushrun(&["--format", "json", "ready"]);
        let report: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}{}", stdout(&out), stderr(&out)));
        report["checks"].clone()
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The lookups of results the fake saw since `from`: `POST v0/lookup` with how many keys it
/// asked for, or `GET v0/results`.
fn lookups(fake: &FakeResults, from: usize) -> Vec<String> {
    let raw = fake.raw_requests();
    fake.requests()[from..]
        .iter()
        .zip(&raw[from..])
        .filter_map(|(seen, request): (&Seen, _)| match seen.method.as_str() {
            "POST" if seen.path == "v0/lookup" => {
                let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
                let keys = body["keys"].as_array().map_or(0, Vec::len);
                Some(format!("POST v0/lookup {keys}"))
            }
            "GET" if seen.path.starts_with("v0/results/") => Some("GET v0/results".into()),
            _ => None,
        })
        .collect()
}

/// Each check's name and state, as `ready` says them.
fn states(checks: &Value) -> Vec<(String, String)> {
    checks
        .as_array()
        .expect("checks")
        .iter()
        .map(|c| {
            (
                c["check"].as_str().unwrap_or_default().to_string(),
                c["state"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

// covers: C-12, C-22
#[test]
fn ready_asks_for_every_checks_result_in_one_request_and_one_by_one_of_an_older_server() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake, 3);
    r.pass("c0");
    r.pass("c2");
    let seen = fake.requests().len();
    let checks = r.ready();
    assert_eq!(lookups(&fake, seen), ["POST v0/lookup 3"]);
    assert_eq!(
        states(&checks),
        [
            ("c0".to_string(), "passed".to_string()),
            ("c1".to_string(), "missing".to_string()),
            ("c2".to_string(), "passed".to_string()),
        ]
    );
    // A server from before it answers 404: once, and then each key alone, with the same answers.
    fake.forget_batch_lookup();
    let seen = fake.requests().len();
    let one_by_one = r.ready();
    assert_eq!(
        lookups(&fake, seen),
        [
            "POST v0/lookup 3",
            "GET v0/results",
            "GET v0/results",
            "GET v0/results",
        ]
    );
    assert_eq!(one_by_one, checks);
}

// covers: C-12
#[test]
fn ready_asks_for_a_hundred_keys_a_request() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake, 130);
    r.pass("c7");
    r.pass("c120");
    let seen = fake.requests().len();
    let checks = r.ready();
    assert_eq!(
        lookups(&fake, seen),
        ["POST v0/lookup 100", "POST v0/lookup 30"]
    );
    let passed: Vec<String> = states(&checks)
        .into_iter()
        .filter(|(_, state)| state == "passed")
        .map(|(check, _)| check)
        .collect();
    assert_eq!(passed, ["c120", "c7"]);
}

// covers: C-12
#[test]
fn a_lookup_of_several_keys_that_fails_fails_each_check_as_a_lookup_of_one_would() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake, 2);
    r.pass("c0");
    // The server fails every try of the request (L-4's retries included).
    fake.answer("GET", "v0/results", 503, json!({}), 20);
    let seen = fake.requests().len();
    let checks = r.ready();
    let asked = lookups(&fake, seen);
    assert!(
        !asked.is_empty() && asked.iter().all(|l| l == "POST v0/lookup 2"),
        "{asked:?}"
    );
    for check in checks.as_array().expect("checks") {
        assert_eq!(check["state"], "ci", "{checks}");
        let why = check["why"].as_str().unwrap_or_default();
        assert!(why.starts_with("can't read earlier results ("), "{checks}");
    }
}
