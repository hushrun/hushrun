//! \[ADR 0210\] Watch mode (C-210): while a server says watch mode is on for a repository, every
//! check runs, a run says what it would have skipped and records why it ran (`ranAnyway:
//! "watch"`), and no pass of this machine's own skips without asking.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

use hushrun_testkit::env::Hermetic as _;
use hushrun_testkit::fake_results::FakeResults;
use hushrun_testkit::{git, schema};
use serde_json::Value;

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

/// The repository every test here runs in, as its results name it.
const REPOSITORY: &str = "github.com/acme/shop";

/// A repository whose one check passes, a cache of its own, and the fake as its backend.
struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    backend: String,
}

impl Repo {
    fn new(fake: &FakeResults) -> Repo {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("real path");
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("checks")).expect("mkdir");
        std::fs::write(repo.join("checks/test.sh"), "exit 0\n").expect("write");
        std::fs::write(
            repo.join("package.json"),
            r#"{"name": "shop", "scripts": {"test": "hushrun run unit -- sh checks/test.sh"}}"#,
        )
        .expect("write");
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

    /// `hushrun run unit -- sh checks/test.sh`, which must exit 0, with `vars`: what it said.
    fn unit(&self, vars: &[(&str, &str)]) -> String {
        let out = self.hushrun(&["run", "unit", "--", "sh", "checks/test.sh"], vars);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{said}");
        said
    }

    /// `hushrun ARGS` here, with `vars`.
    fn hushrun(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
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
            .env("HUSHRUN_DETACH", "off")
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args);
        for (name, value) in vars {
            cmd.env(name, value);
        }
        cmd.output().expect("hushrun")
    }
}

/// Each pass's and fail's `ranAnyway` on the fake, oldest first, each record as its schema says.
fn reasons(fake: &FakeResults) -> Vec<Option<String>> {
    let records = schema::load("run-result.v0.schema.json");
    fake.recorded()
        .into_iter()
        .filter(|value| value["result"] != "skip")
        .map(|value: Value| {
            schema::assert_valid(&records, &value);
            value["ranAnyway"].as_str().map(str::to_string)
        })
        .collect()
}

// covers: C-210
#[test]
fn a_watched_lookup_runs_the_check_and_records_ran_anyway_watch() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Every run asks: this machine's own pass is another test's.
    let ask = [("HUSHRUN_OWN_PASS_SECONDS", "0")];
    let first = r.unit(&ask);
    assert!(first.contains("unit passed"), "{first}");

    fake.set_watch(Some(REPOSITORY));
    let watched = r.unit(&ask);
    assert!(
        watched.contains("unit running: would have skipped: this exact code passed")
            && watched.contains(&format!("; watch mode is on for {REPOSITORY}"))
            && watched.contains("unit passed"),
        "{watched}"
    );
    assert!(!watched.contains("unit skipped"), "{watched}");
    assert_eq!(reasons(&fake), [None, Some("watch".to_string())]);

    // Watch mode for the whole org holds too; once it is off, the pass skips again.
    fake.stop_watching();
    fake.set_watch(None);
    let org = r.unit(&ask);
    assert!(org.contains("would have skipped"), "{org}");
    fake.stop_watching();
    let skipped = r.unit(&ask);
    assert!(
        skipped.contains("unit skipped: this exact code passed"),
        "{skipped}"
    );
}

// covers: C-210, C-171
#[test]
fn own_pass_does_not_skip_while_watching() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Watch mode for the whole org, as a new team's trial is: a lookup from a laptop names no
    // repository, so the server tells a repository's own watch mode only by a result of it.
    fake.set_watch(None);
    // Watch mode is on, and this machine never ran the check: it runs, and its pass is its own.
    let first = r.unit(&[]);
    assert!(
        first.contains("unit running: no pass yet for this exact code")
            && first.contains("unit passed"),
        "{first}"
    );
    // The same code again, within the window of that pass: it asks, and runs.
    let again = r.unit(&[]);
    assert!(
        !again.contains("skipped on this machine's own pass"),
        "{again}"
    );
    assert!(
        again.contains("would have skipped") && again.contains("unit passed"),
        "{again}"
    );
    // Watch mode goes off: the next run hears it from the server's answer, and skips on it...
    fake.stop_watching();
    let heard = r.unit(&[]);
    assert!(
        heard.contains("unit skipped: this exact code passed") && !heard.contains("without asking"),
        "{heard}"
    );
    // ...and from then on this machine's own pass skips without asking again.
    let own = r.unit(&[]);
    assert!(
        own.contains("skipped on this machine's own pass, without asking"),
        "{own}"
    );
}

// covers: C-210
#[test]
fn ready_leaves_a_passed_check_to_ci_while_watching() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[]);
    let check = |out: Output| -> Value {
        let ready: Value = serde_json::from_slice(&out.stdout).expect("json");
        schema::assert_valid(&schema::load("ready.v2.schema.json"), &ready);
        ready["checks"][0].clone()
    };
    let passed = check(r.hushrun(&["ready", "--format", "json"], &[]));
    assert_eq!(passed["state"], "passed", "{passed}");
    // Watch mode: CI runs it whatever passed, so it is CI's, and says why.
    fake.set_watch(None);
    let watched = check(r.hushrun(&["ready", "--format", "json"], &[]));
    assert_eq!(watched["state"], "ci", "{watched}");
    assert!(
        watched["why"]
            .as_str()
            .is_some_and(|why| why.contains("watch mode is on")),
        "{watched}"
    );
}

// covers: C-210
#[test]
fn a_laptops_lookup_names_its_repository_so_a_repositorys_own_watch_mode_is_heard() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Watch mode for this repository alone, and this machine never ran the check.
    fake.set_watch(Some(REPOSITORY));
    let first = r.unit(&[]);
    assert!(first.contains("unit passed"), "{first}");
    let named = fake.raw_requests().into_iter().any(|request| {
        request.path.contains("/v0/results/")
            && request
                .query
                .iter()
                .any(|(name, value)| name == "repository" && value == REPOSITORY)
    });
    assert!(named, "the lookup named no repository");
    // So its own pass doesn't skip the same code: the run asks, and runs.
    let again = r.unit(&[]);
    assert!(
        !again.contains("skipped on this machine's own pass")
            && again.contains("would have skipped"),
        "{again}"
    );
}
