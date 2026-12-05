//! What `hushrun run NAME -- COMMAND` asks of its server, and when: the requests and the order of
//! events behind the run guide's budget, never how long anything took. \[ADR 0171\] A pass this
//! machine recorded skips with no request (C-171).
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant, SystemTime};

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
    "HUSHRUN_DETACH",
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

const PACKAGE: &str = r#"{
  "name": "shop",
  "scripts": {
    "test": "hushrun run unit -- sh checks/test.sh"
  }
}
"#;

/// The check every test here runs, as package.json's `test` script runs it.
const UNIT: &[&str] = &["run", "unit", "--", "sh", "checks/test.sh"];

/// A process a run leaves behind does its work: see `HUSHRUN_DETACH` (C-172).
const DETACHED: (&str, &str) = ("HUSHRUN_DETACH", "on");
/// The run does all of its work itself.
const IN_THE_RUN: (&str, &str) = ("HUSHRUN_DETACH", "off");
/// The lookup waits as C-174 says. Every other test here waits as long as L-4 allows, as
/// `.cargo/config.toml` sets for the suite, so that what it asserts doesn't depend on how fast the
/// machine is; an empty variable is no value.
const THE_RULE: (&str, &str) = ("HUSHRUN_LOOKUP_WAIT_MS", "");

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
        std::fs::write(repo.join("package.json"), PACKAGE).expect("write");
        std::fs::write(repo.join("checks/test.sh"), "exit 0\n").expect("write");
        std::fs::write(repo.join("lib.txt"), "one\n").expect("write");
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

    fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    fn command(&self, args: &[&str], vars: &[(&str, &str)]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hushrun"));
        cmd.env("HUSHRUN_TEST_AUDIT", "at-least-one");
        for var in CLEARED {
            cmd.env_remove(var);
        }
        cmd.hermetic();
        cmd.current_dir(&self.repo)
            .env("HUSHRUN_BACKEND", &self.backend)
            .env("HUSHRUN_TOKEN", FakeResults::TOKEN)
            .env("HUSHRUN_CACHE_DIR", self.cache())
            .env(
                "HUSHRUN_CREDENTIALS",
                self.root.join("none/credentials.json"),
            )
            .env("HUSHRUN_NO_UPDATE_CHECK", "1")
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args);
        for (name, value) in vars {
            cmd.env(name, value);
        }
        cmd
    }

    fn hushrun(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        self.command(args, vars).output().expect("hushrun")
    }

    /// `hushrun run unit -- sh checks/test.sh`, which must exit 0.
    fn unit(&self, vars: &[(&str, &str)]) -> String {
        let out = self.hushrun(UNIT, vars);
        assert!(out.status.success(), "{}", stderr(&out));
        stderr(&out)
    }

    /// This machine's own pass of `key`, as its file has it.
    fn own_pass(&self, key: &str) -> Option<Value> {
        let dir = std::fs::read_dir(self.cache().join("passes")).ok()?;
        let path = dir.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
            let name = p.file_name().expect("name").to_string_lossy().into_owned();
            name.starts_with(&format!("{key}-")) && name.ends_with(".json")
        })?;
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// Rewrites this machine's own pass of `key` with `edit`, as time or another writer would.
    fn edit_own_pass(&self, key: &str, edit: impl FnOnce(&mut Value)) {
        let dir = self.cache().join("passes");
        let path = std::fs::read_dir(&dir)
            .expect("passes")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                let name = p.file_name().expect("name").to_string_lossy().into_owned();
                name.starts_with(&format!("{key}-")) && name.ends_with(".json")
            })
            .expect("an entry");
        let mut entry: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
        edit(&mut entry);
        std::fs::write(&path, serde_json::to_vec_pretty(&entry).expect("json")).expect("write");
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The requests the fake got from the `from`th on, as `METHOD path-without-the-key`.
fn requests(fake: &FakeResults, from: usize) -> Vec<String> {
    fake.requests()[from..].iter().map(kind).collect()
}

fn kind(seen: &Seen) -> String {
    let path = match seen.path.rsplit_once('/') {
        Some((before, last)) if last.len() == 64 => before,
        _ => seen.path.as_str(),
    };
    format!("{} {path}", seen.method)
}

/// The run key the fake recorded its one pass under.
fn key_of_the_pass(fake: &FakeResults) -> String {
    let passes: Vec<String> = fake
        .recorded_by_key()
        .into_iter()
        .filter(|(_, result)| result["result"] == "pass")
        .map(|(key, _)| key)
        .collect();
    assert_eq!(passes.len(), 1, "{:?}", fake.recorded());
    passes[0].clone()
}

/// A fail of `key` on the fake, newer than the pass there, as another machine would record it.
fn fail_elsewhere(fake: &FakeResults, key: &str) {
    let (_, mut fail) = fake
        .recorded_by_key()
        .into_iter()
        .find(|(k, result)| k == key && result["result"] == "pass")
        .expect("a pass");
    fail["result"] = json!("fail");
    fail["exitCode"] = json!(1);
    fail["startedAt"] = json!("2099-01-01T00:00:00.000Z");
    fake.record(key, fail);
}

/// Waits until `done` says so: what a process left behind does comes when it comes, and a test
/// goes on as soon as it has.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// covers: C-171
#[test]
fn a_pass_this_machine_recorded_skips_without_asking_and_says_so() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let first = r.unit(&[IN_THE_RUN]);
    assert!(first.contains("unit passed"), "{first}");
    assert_eq!(
        requests(&fake, 0),
        ["GET v0/results", "POST v0/results"],
        "{first}"
    );
    let key = key_of_the_pass(&fake);
    let entry = r.own_pass(&key).expect("this machine's own pass");
    assert_eq!(entry["state"], "trusted", "{entry}");
    assert_eq!(entry["schema"], "hushrun.own-pass/v1");

    // The same code again: no lookup, and the line says which kind of skip it was.
    let seen = fake.requests().len();
    let again = r.unit(&[IN_THE_RUN]);
    assert!(
        again.contains("unit skipped: this exact code passed")
            && again.contains("; skipped on this machine's own pass, without asking acme"),
        "{again}"
    );
    assert!(
        !requests(&fake, seen).iter().any(|r| r.starts_with("GET")),
        "{:?}",
        requests(&fake, seen)
    );
    // The skip is counted all the same.
    let skips = fake
        .recorded()
        .iter()
        .filter(|r| r["result"] == "skip")
        .count();
    assert_eq!(skips, 1, "{:?}", fake.recorded());
}

// covers: C-171
#[test]
fn a_newer_fail_on_the_server_runs_the_check_again_once_the_refresh_saw_it() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    let key = key_of_the_pass(&fake);
    eventually("the pass is this machine's own", || {
        r.own_pass(&key).is_some()
    });
    // Another machine records a fail of the same code. This one doesn't know yet, and skips.
    fail_elsewhere(&fake, &key);
    let seen = fake.requests().len();
    let skipped = r.unit(&[DETACHED]);
    assert!(
        skipped.contains("skipped on this machine's own pass"),
        "{skipped}"
    );
    // The process the skip left behind asks, and the fail contests the pass.
    eventually("the refresh asked the server", || {
        requests(&fake, seen).contains(&"GET v0/results".to_string())
    });
    eventually("the fail contested the pass", || {
        r.own_pass(&key)
            .is_some_and(|entry| entry["state"] == "contested")
    });
    // So the next run asks, and runs.
    let ran = r.unit(&[DETACHED]);
    assert!(
        ran.contains("unit running: it failed on this exact code last time")
            && ran.contains("unit passed"),
        "{ran}"
    );
}

// covers: C-171, C-172
#[test]
fn a_skip_returns_before_the_refresh_it_left_behind_is_answered() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    let key = key_of_the_pass(&fake);
    // From now on the server takes a while to answer anything.
    let delay = Duration::from_millis(1500);
    fake.delay(delay);
    let seen = fake.requests().len();
    // Its output is a pipe, as a tool call's or a CI step's is: the run must not leave it open.
    let out = r.hushrun(UNIT, &[DETACHED]);
    let returned = SystemTime::now();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("skipped on this machine's own pass"));
    eventually("the refresh asked the server", || {
        requests(&fake, seen).contains(&"GET v0/results".to_string())
    });
    let asked = fake.arrivals()[seen
        + requests(&fake, seen)
            .iter()
            .position(|r| r == "GET v0/results")
            .expect("asked")];
    // The answer left the server no sooner than `delay` after it was asked: the run was back
    // before that, so it waited for neither the process nor its answer.
    assert!(
        returned < asked + delay,
        "the run returned {:?} after the refresh was asked",
        returned.duration_since(asked)
    );
    eventually("the answer checked the pass again", || {
        r.own_pass(&key)
            .is_some_and(|entry| entry["checked_at"] != entry["recorded_at"])
    });
}

// covers: C-171
#[test]
fn ci_another_credential_a_contested_pass_and_a_window_that_ended_all_ask() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    let key = key_of_the_pass(&fake);
    let asks = |vars: &[(&str, &str)]| {
        let seen = fake.requests().len();
        let said = r.unit(vars);
        assert!(
            !said.contains("this machine's own pass"),
            "{vars:?}: {said}"
        );
        assert_eq!(
            requests(&fake, seen).first().map(String::as_str),
            Some("GET v0/results"),
            "{vars:?}: {said}"
        );
        said
    };
    // In CI a run asks, always: nothing this machine keeps answers there.
    asks(&[IN_THE_RUN, ("CI", "true")]);
    // Another credential is another's pass.
    asks(&[IN_THE_RUN, ("HUSHRUN_TOKEN", FakeResults::SESSION_TOKEN)]);
    // A window of no length trusts nothing; and --force asks whatever is trusted.
    asks(&[IN_THE_RUN, ("HUSHRUN_OWN_PASS_SECONDS", "0")]);
    let seen = fake.requests().len();
    let forced = r.hushrun(
        &["run", "unit", "--force", "--", "sh", "checks/test.sh"],
        &[IN_THE_RUN],
    );
    assert!(stderr(&forced).contains("unit running (--force)"));
    assert_eq!(requests(&fake, seen)[0], "GET v0/results");

    // The window ended 11 minutes after the server was last asked: the run asks, the answer is
    // a pass, and from then on the pass is trusted again.
    let trusted = r.unit(&[IN_THE_RUN]);
    assert!(trusted.contains("this machine's own pass"), "{trusted}");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("time")
        .as_millis() as i64;
    let before = now - 11 * 60 * 1000;
    r.edit_own_pass(&key, |entry| {
        entry["checked_at"] = json!(before);
        entry["recorded_at"] = json!(before);
    });
    let asked = asks(&[IN_THE_RUN]);
    assert!(
        asked.contains("unit skipped: this exact code passed"),
        "{asked}"
    );
    let entry = r.own_pass(&key).expect("entry");
    assert!(
        entry["checked_at"].as_i64().expect("time") >= now,
        "{entry}"
    );
    let trusted = r.unit(&[IN_THE_RUN]);
    assert!(trusted.contains("this machine's own pass"), "{trusted}");

    // Contested, it asks until this machine passes the code again.
    r.edit_own_pass(&key, |entry| entry["state"] = json!("contested"));
    asks(&[IN_THE_RUN]);
    asks(&[IN_THE_RUN]);
}

// covers: C-171, C-22
#[test]
fn ready_always_asks_and_what_it_hears_contests_the_pass() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    let key = key_of_the_pass(&fake);
    // `hushrun ready` tells a person the code is ready: it asks the server, own pass or not.
    let seen = fake.requests().len();
    let ready = r.hushrun(&["ready", "--format", "json"], &[IN_THE_RUN]);
    let report: Value =
        serde_json::from_slice(&ready.stdout).unwrap_or_else(|e| panic!("{e}: {}", stderr(&ready)));
    assert_eq!(report["checks"][0]["state"], "passed", "{report:#}");
    assert!(
        requests(&fake, seen).contains(&"GET v0/results".to_string()),
        "{:?}",
        requests(&fake, seen)
    );
    assert_eq!(r.own_pass(&key).expect("entry")["state"], "trusted");

    // A fail elsewhere: ready says so at once, and the run after it asks too.
    fail_elsewhere(&fake, &key);
    let ready = r.hushrun(&["ready", "--format", "json", "--strict"], &[IN_THE_RUN]);
    let report: Value =
        serde_json::from_slice(&ready.stdout).unwrap_or_else(|e| panic!("{e}: {}", stderr(&ready)));
    // A fail is `missing`: ready's states are passed, missing and ci. The why says it failed.
    assert_eq!(report["checks"][0]["state"], "missing", "{report:#}");
    assert_eq!(
        report["checks"][0]["why"], "it failed on this exact code last time",
        "{report:#}"
    );
    assert_eq!(r.own_pass(&key).expect("entry")["state"], "contested");
    let ran = r.unit(&[IN_THE_RUN]);
    assert!(
        ran.contains("unit running: it failed on this exact code last time"),
        "{ran}"
    );
}

// covers: C-171
#[test]
fn where_ci_reuses_only_cis_results_a_pass_here_is_contested_once_the_server_says_so() {
    let fake = FakeResults::start();
    fake.set_ci_reuses_only_ci("github.com/acme/shop");
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    let key = key_of_the_pass(&fake);
    // Only a lookup of what CI would find is told the setting: `hushrun ready` makes one.
    let ready = r.hushrun(&["ready", "--format", "json"], &[IN_THE_RUN]);
    assert!(!ready.stdout.is_empty(), "{}", stderr(&ready));
    let entry = r.own_pass(&key).expect("entry");
    assert_eq!(entry["state"], "contested", "{entry}");
    assert!(
        entry["contested_by"]
            .as_str()
            .expect("why")
            .contains("CI reuses only CI's results"),
        "{entry}"
    );
    let seen = fake.requests().len();
    let said = r.unit(&[IN_THE_RUN]);
    assert!(!said.contains("this machine's own pass"), "{said}");
    assert_eq!(requests(&fake, seen)[0], "GET v0/results");
}

/// What an agent runs again, one check per language the cloud benches actually time.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("unit", &["sh", "checks/test.sh"]),
    ("clippy", &["sh", "checks/test.sh"]),
    ("go", &["sh", "checks/test.sh"]),
];

// covers: C-171, C-172
#[test]
fn a_cursor_cloud_agent_skips_each_language_without_waiting_on_the_server() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Both runs are the cloud agent. The pass is recorded as that agent's credential; a pass
    // recorded as someone else must not skip here.
    let cursor = [("CURSOR_AGENT_SOCKET", "/tmp/cursor.sock")];
    for (name, command) in LANGUAGES {
        let mut args = vec!["run", name, "--"];
        args.extend_from_slice(command);
        let out = r.hushrun(&args, &cursor);
        assert!(out.status.success(), "{name}: {}", stderr(&out));
        assert!(stderr(&out).contains("passed"), "{name}: {}", stderr(&out));
    }
    let seen = fake.requests().len();
    // A Cursor cloud agent (CURSOR_AGENT_SOCKET, and no HUSHRUN_DETACH) sends the server
    // nothing before it returns, so nothing it waits for: the skip waits for flush, ready or
    // the stop hook.
    for (name, command) in LANGUAGES {
        let mut args = vec!["run", name, "--"];
        args.extend_from_slice(command);
        let out = r.hushrun(&args, &cursor);
        assert!(out.status.success(), "{name}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("skipped on this machine's own pass, without asking acme"),
            "{name}: {}",
            stderr(&out)
        );
        assert!(
            requests(&fake, seen).is_empty(),
            "{name} asked the server: {:?}",
            requests(&fake, seen)
        );
    }
    // The stop hook's flush sends them, still without a lookup.
    let flushed = r.hushrun(&["flush"], &cursor);
    assert!(flushed.status.success(), "{}", stderr(&flushed));
    eventually("the three skips were recorded", || {
        fake.recorded()
            .iter()
            .filter(|r| r["result"] == "skip")
            .count()
            == LANGUAGES.len()
    });
    assert!(
        !requests(&fake, seen).iter().any(|r| r.starts_with("GET")),
        "{:?}",
        requests(&fake, seen)
    );
}

/// sandboxrouting's 19 checks, and mdBook's three: the two shapes the cloud bench times.
const NODE_CHECKS: &[&str] = &[
    "lint",
    "typecheck",
    "test",
    "back-lint",
    "back-typecheck",
    "back-test",
    "back-build",
    "dashboard-lint",
    "dashboard-typecheck",
    "dashboard-test",
    "dashboard-build",
    "action-lint",
    "action-typecheck",
    "action-test",
    "action-build",
    "web-lint",
    "web-typecheck",
    "web-test",
    "web-build",
];
const RUST_CHECKS: &[&str] = &["fmt", "clippy", "mdbook-test"];

fn run_check(repo: &Repo, name: &str, vars: &[(&str, &str)]) -> String {
    let out = repo.hushrun(&["run", name, "--", "sh", "checks/test.sh"], vars);
    assert!(out.status.success(), "{name}: {}", stderr(&out));
    stderr(&out)
}

/// What every check in `names` said.
fn repeat(repo: &Repo, names: &[&str], vars: &[(&str, &str)]) -> String {
    names
        .iter()
        .map(|name| run_check(repo, name, vars))
        .collect()
}

// covers: C-171, C-172
#[test]
fn a_cursor_cloud_repeat_skips_nineteen_node_checks_and_three_rust_checks_without_the_server() {
    let fake = FakeResults::start();
    let repo = Repo::new(&fake);
    let cursor = [("CURSOR_AGENT_SOCKET", "/tmp/cursor.sock")];
    for name in NODE_CHECKS.iter().chain(RUST_CHECKS) {
        let said = run_check(&repo, name, &cursor);
        assert!(said.contains("passed"), "{name}: {said}");
    }
    // Each repeat skips every check, and sends the server nothing before the runs return.
    for (checks, which) in [(NODE_CHECKS, "node"), (RUST_CHECKS, "rust")] {
        let seen = fake.requests().len();
        let said = repeat(&repo, checks, &cursor);
        assert_eq!(
            said.matches("skipped on this machine's own pass").count(),
            checks.len(),
            "{which}: {said}"
        );
        assert!(
            requests(&fake, seen).is_empty(),
            "the {which} repeat asked the server: {:?}",
            requests(&fake, seen)
        );
    }

    // The same repeats asking every time, the cost before this rule: one lookup a check.
    let ask = [
        ("CURSOR_AGENT_SOCKET", "/tmp/cursor.sock"),
        ("HUSHRUN_OWN_PASS_SECONDS", "0"),
    ];
    for checks in [NODE_CHECKS, RUST_CHECKS] {
        let seen = fake.requests().len();
        repeat(&repo, checks, &ask);
        let gets = requests(&fake, seen)
            .iter()
            .filter(|r| r.starts_with("GET"))
            .count();
        assert_eq!(gets, checks.len(), "{:?}", requests(&fake, seen));
    }
}

/// The entries the outbox holds, as their files have them.
fn outbox(r: &Repo) -> Vec<Value> {
    let Ok(dir) = std::fs::read_dir(r.cache().join("outbox")) else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".json") && !name.starts_with('.')
        })
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect()
}

// covers: C-143, C-172
#[test]
fn skips_that_waited_go_in_one_request_and_one_by_one_to_a_server_from_before_it() {
    for batches in [true, false] {
        let fake = FakeResults::start();
        if batches {
            fake.take_batches();
        }
        let r = Repo::new(&fake);
        // A hosted sandbox holds a skip's record for its stop hook's flush (C-171).
        let cursor = [("CURSOR_AGENT_SOCKET", "/tmp/cursor.sock")];
        for name in ["lint", "test", "build"] {
            run_check(&r, name, &cursor);
        }
        let seen = fake.requests().len();
        // One of them is a skip the server answered, the others skips on this machine's pass.
        let asked = run_check(&r, "lint", &[cursor[0], ("HUSHRUN_OWN_PASS_SECONDS", "0")]);
        assert!(
            asked.contains("lint skipped") && !asked.contains("own pass"),
            "{asked}"
        );
        for name in ["test", "build"] {
            assert!(run_check(&r, name, &cursor).contains("own pass"));
        }
        assert_eq!(
            requests(&fake, seen),
            ["GET v0/results"],
            "batches: {batches}"
        );
        assert_eq!(outbox(&r).len(), 3, "{:?}", outbox(&r));

        let seen = fake.requests().len();
        let flushed = r.hushrun(&["flush"], &cursor);
        assert!(
            stderr(&flushed).contains("sent 3 results"),
            "{}",
            stderr(&flushed)
        );
        let sent = requests(&fake, seen);
        if batches {
            assert_eq!(sent, ["POST v0/results:batch"]);
        } else {
            // 404 to the one request, then each alone.
            assert_eq!(sent[0], "POST v0/results:batch");
            assert_eq!(sent[1..], ["POST v0/results"; 3]);
        }
        let skips = fake
            .recorded()
            .iter()
            .filter(|r| r["result"] == "skip")
            .count();
        assert_eq!(skips, 3, "batches: {batches}: {:?}", fake.recorded());
        // A skip the server took answers nothing more: its entry is gone.
        assert!(outbox(&r).is_empty(), "{:?}", outbox(&r));
        // Sent again by a flush that didn't see the answer, the server takes each once.
        let again = r.hushrun(&["flush"], &cursor);
        assert!(stderr(&again).contains("nothing waits to be sent"));
    }
}

// covers: C-143, C-172
#[test]
fn what_waited_is_sent_after_the_run_where_a_run_leaves_work_behind() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The server fails the record: the pass waits on this machine.
    fake.answer("POST", "v0/results", 503, json!({}), 4);
    let first = r.unit(&[IN_THE_RUN]);
    assert!(
        first.contains("the result waits on this machine"),
        "{first}"
    );
    assert!(fake.recorded().is_empty());
    fake.forget_answers();

    // Another check, where a run leaves work behind: the run sends nothing of what waited
    // itself, and says nothing of it; the process it leaves sends it.
    let other = run_check(&r, "lint", &[DETACHED]);
    assert!(!other.contains("waited on this machine"), "{other}");
    eventually("the pass that waited was recorded", || {
        fake.recorded()
            .iter()
            .any(|r| r["check"] == "unit" && r["result"] == "pass")
    });
    // The server took it, so it is this machine's own pass now, and its entry is gone.
    let key = fake
        .recorded_by_key()
        .into_iter()
        .find(|(_, r)| r["check"] == "unit")
        .expect("unit")
        .0;
    eventually("the pass is this machine's own", || {
        r.own_pass(&key).is_some()
    });
    eventually("the outbox is empty", || outbox(&r).is_empty());
    // With the server out of reach, that pass still skips the check (C-143): out of reach by
    // the run's whole budget, not only slower than the check waits (C-174).
    fake.answer("GET", "v0/results", 503, json!({}), 8);
    let offline = r.unit(&[
        IN_THE_RUN,
        ("HUSHRUN_OWN_PASS_SECONDS", "0"),
        ("HUSHRUN_LOOKUP_WAIT_MS", "0"),
    ]);
    assert!(offline.contains("unit skipped"), "{offline}");
}

/// Rewrites the one outbox entry with `edit`, as a process that stopped short would leave it.
fn edit_outbox(r: &Repo, edit: impl FnOnce(&mut Value)) {
    let dir = r.cache().join("outbox");
    let path = std::fs::read_dir(&dir)
        .expect("outbox")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            let name = p.file_name().expect("name").to_string_lossy().into_owned();
            name.ends_with(".json") && !name.starts_with('.')
        })
        .expect("an entry");
    let mut entry: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
    edit(&mut entry);
    std::fs::write(&path, serde_json::to_vec_pretty(&entry).expect("json")).expect("write");
}

// covers: L-4, C-14
#[test]
fn a_record_has_a_budget_of_its_own_whatever_the_requests_before_command_spent() {
    // ADR 0204: the lookup is never answered, so it takes the whole of L-4's 10 s before
    // COMMAND starts. A large test run's record came after minutes of COMMAND with what earlier
    // requests had left of the same 10 s, and was delayed for it.
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    fake.hold_lookups();
    let said = r.unit(&[IN_THE_RUN, ("HUSHRUN_LOOKUP_WAIT_MS", "0")]);
    fake.answer_lookups();
    assert!(
        said.contains("10 s budget") && said.contains("unit running"),
        "the lookup took the budget before COMMAND: {said}"
    );
    // What follows COMMAND has a budget of its own: the record is sent, and taken.
    assert!(!said.contains("its record is delayed"), "{said}");
    assert!(said.contains("unit passed in "), "{said}");
    assert_eq!(passes_recorded(&fake, "unit"), 1, "{said}");
}

fn passes_recorded(fake: &FakeResults, check: &str) -> usize {
    fake.recorded()
        .iter()
        .filter(|r| r["check"] == check && r["result"] == "pass")
        .count()
}

// covers: C-173, C-172
#[test]
fn a_run_ends_before_its_result_is_recorded_and_the_process_it_leaves_records_it() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let delay = Duration::from_millis(1500);
    fake.delay(delay);
    let out = r.hushrun(UNIT, &[DETACHED]);
    let returned = SystemTime::now();
    let said = stderr(&out);
    assert!(out.status.success(), "{said}");
    // The last line promises only what is true by now.
    assert!(
        said.contains("unit passed in ")
            && said.contains(
                "; it is recorded after this run, and then it won't run again on this code"
            ),
        "{said}"
    );
    eventually("the record was sent", || {
        requests(&fake, 0).contains(&"POST v0/results".to_string())
    });
    let sent = fake.arrivals()[requests(&fake, 0)
        .iter()
        .position(|r| r == "POST v0/results")
        .expect("sent")];
    // The server answers the record `delay` after it arrives: the run was back before that.
    assert!(
        returned < sent + delay,
        "the run returned {:?} after its record arrived",
        returned.duration_since(sent)
    );
    eventually("the pass was recorded", || {
        passes_recorded(&fake, "unit") == 1
    });
    let key = key_of_the_pass(&fake);
    eventually("the pass is this machine's own", || {
        r.own_pass(&key).is_some()
    });
    eventually("nothing waits", || outbox(&r).is_empty());

    // In CI the run records before it reports, and says so, as it always did.
    let other = FakeResults::start();
    let ci = Repo::new(&other);
    let said = ci.unit(&[DETACHED, ("CI", "true")]);
    assert_eq!(passes_recorded(&other, "unit"), 1, "{said}");
    assert!(
        said.contains("unit passed in ") && said.contains("; it won't run again on this code"),
        "{said}"
    );
    assert!(outbox(&ci).is_empty());
}

// covers: C-173
#[test]
fn a_result_whose_process_died_is_recorded_by_the_next_ready_or_the_next_runs_process() {
    for finisher in ["ready", "run", "flush"] {
        let fake = FakeResults::start();
        let r = Repo::new(&fake);
        // The process the run leaves checks the files, then can't reach the server.
        fake.answer("POST", "v0/results", 503, json!({}), 100);
        let said = r.unit(&[DETACHED]);
        assert!(said.contains("it is recorded after this run"), "{said}");
        eventually("the process tried, and stopped", || {
            outbox(&r)
                .first()
                .is_some_and(|entry| entry["state"] == "pending" && entry["attempts"] == 1)
        });
        fake.forget_answers();
        // As a process killed between the run's end and its check would leave it.
        edit_outbox(&r, |entry| {
            entry["state"] = json!("ran");
            entry["attempts"] = json!(0);
        });
        assert_eq!(passes_recorded(&fake, "unit"), 0);
        match finisher {
            // `hushrun ready` finishes it itself, before it says anything of the check.
            "ready" => {
                let ready = r.hushrun(&["ready", "--format", "json"], &[DETACHED]);
                let report: Value = serde_json::from_slice(&ready.stdout)
                    .unwrap_or_else(|e| panic!("{e}: {}", stderr(&ready)));
                assert_eq!(report["checks"][0]["state"], "passed", "{report:#}");
            }
            // A run of another check leaves it to its own process, and doesn't wait.
            "run" => {
                run_check(&r, "lint", &[DETACHED]);
            }
            _ => {
                let flushed = r.hushrun(&["flush"], &[DETACHED]);
                assert!(
                    stderr(&flushed).contains("sent 1 result"),
                    "{}",
                    stderr(&flushed)
                );
            }
        }
        eventually("the pass was recorded", || {
            passes_recorded(&fake, "unit") == 1
        });
        // Once: whoever sends it again is told it is there already.
        let again = r.hushrun(&["flush"], &[DETACHED]);
        assert!(again.status.success());
        assert_eq!(passes_recorded(&fake, "unit"), 1, "{finisher}");
    }
}

// covers: C-173, C-22
#[test]
fn ready_right_after_a_run_waits_for_its_record_and_says_passed() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The record takes a while: the run is back long before the server has it.
    fake.delay(Duration::from_millis(700));
    r.unit(&[DETACHED]);
    let ready = r.hushrun(&["ready", "--format", "json"], &[DETACHED]);
    let report: Value =
        serde_json::from_slice(&ready.stdout).unwrap_or_else(|e| panic!("{e}: {}", stderr(&ready)));
    assert_eq!(report["checks"][0]["state"], "passed", "{report:#}");
    assert_eq!(passes_recorded(&fake, "unit"), 1);
}

// covers: C-173
#[test]
fn a_check_that_changes_its_files_is_dropped_and_the_next_run_says_so() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The check writes a file git doesn't ignore: its pass is for neither version.
    std::fs::write(r.repo.join("checks/test.sh"), "date > out.txt\nexit 0\n").expect("write");
    git::commit_all(&r.repo, "writes");
    let said = r.unit(&[DETACHED]);
    assert!(said.contains("it is recorded after this run"), "{said}");
    eventually("the result was dropped", || {
        outbox(&r)
            .first()
            .is_some_and(|entry| entry["state"] == "dropped")
    });
    assert_eq!(passes_recorded(&fake, "unit"), 0);
    // `hushrun ready` reads that the pass can't be recorded, and doesn't ask for it for ever.
    let key = outbox(&r)[0]["key"].as_str().expect("key").to_string();
    assert!(r.cache().join("unrecorded").join(&key).exists());
    // The next run says what came of the last one, once, whether or not it leaves anything
    // itself (ADR 0190).
    std::fs::remove_file(r.repo.join("out.txt")).expect("remove");
    let line = "unit: its last run here passed, but files changed while it ran or right after, so it wasn't recorded. If unit writes files, list them in .gitignore";
    let next = r.unit(&[IN_THE_RUN]);
    assert!(next.contains(line), "{next}");
    std::fs::remove_file(r.repo.join("out.txt")).expect("remove");
    let next = r.unit(&[DETACHED]);
    assert!(!next.contains(line), "told twice: {next}");
    eventually("that run's result was dropped too", || {
        outbox(&r).iter().all(|entry| entry["state"] == "dropped")
            && outbox(&r).iter().any(|entry| entry["untold"] == true)
    });
    // A flush never sends it, says nothing waits, and names what came of it.
    let flushed = stderr(&r.hushrun(&["flush"], &[DETACHED]));
    assert!(flushed.contains("nothing waits to be sent"), "{flushed}");
    assert!(flushed.contains(&format!("hushrun: {line}")), "{flushed}");
    assert_eq!(passes_recorded(&fake, "unit"), 0);
}

// covers: C-173
#[test]
fn a_refusal_that_came_after_the_run_is_told_by_the_checks_next_run() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    fake.answer(
        "POST",
        "v0/results",
        402,
        hushrun_testkit::fake_results::quota_exceeded(
            "acme recorded its 2,000 checks this period",
            "https://hushrun.example/acme/billing",
        ),
        1,
    );
    r.unit(&[DETACHED]);
    eventually("the server refused it", || {
        outbox(&r)
            .first()
            .is_some_and(|entry| entry["state"] == "refused")
    });
    let next = r.unit(&[DETACHED]);
    assert!(
        next.contains(
            "unit: its last run here passed, and acme didn't record it: acme recorded its 2,000 checks this period"
        ),
        "{next}"
    );
    // Nothing recorded it, so it ran again, and this time the server takes it.
    assert!(next.contains("unit passed in "), "{next}");
    eventually("the pass was recorded", || {
        passes_recorded(&fake, "unit") == 1
    });
}

// covers: C-174
#[test]
fn command_starts_before_a_slow_servers_answer_and_the_run_says_why() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The server answers no lookup until the test says so. This machine never ran the check: it
    // waits what is left of a second, then runs COMMAND, while the lookup is still unanswered.
    fake.hold_lookups();
    let said = r.unit(&[DETACHED, THE_RULE]);
    assert_eq!(requests(&fake, 0)[0], "GET v0/results");
    assert!(
        said.contains("unit running: acme didn't answer within ")
            && said.contains(" ms, as long as a check this machine never ran waits")
            && said.contains("unit passed in "),
        "{said}"
    );
    // The check ran here now, and the code isn't pushed: its next lookup waits 100 ms and a
    // twentieth of its time.
    std::fs::write(r.repo.join("lib.txt"), "two\n").expect("write");
    let said = r.unit(&[DETACHED, THE_RULE]);
    assert!(
        said.contains("unit running: acme didn't answer within ")
            && said.contains(" ms, as long as this check waits on code that isn't pushed"),
        "{said}"
    );
    // A person who would rather wait says how long, or 0 for as long as L-4 allows; in CI a run
    // waits as it always did, whatever the variable says.
    fake.answer_lookups();
    fake.delay(Duration::from_millis(300));
    std::fs::write(r.repo.join("lib.txt"), "three\n").expect("write");
    let said = r.unit(&[DETACHED, ("HUSHRUN_LOOKUP_WAIT_MS", "0")]);
    assert!(
        said.contains("unit running: no pass yet for this exact code"),
        "{said}"
    );
    std::fs::write(r.repo.join("lib.txt"), "four\n").expect("write");
    let said = r.unit(&[IN_THE_RUN, ("CI", "true"), ("HUSHRUN_LOOKUP_WAIT_MS", "50")]);
    assert!(
        said.contains("unit running: no pass yet for this exact code"),
        "{said}"
    );
}

// covers: C-174, C-171
#[test]
fn a_slow_server_never_stands_in_for_the_window_of_this_machines_own_pass() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.unit(&[IN_THE_RUN]);
    // The window is over, and the server doesn't answer within the wait: the check runs. Only
    // a server out of reach lets this machine's pass answer (C-143).
    fake.hold_lookups();
    let said = r.unit(&[
        IN_THE_RUN,
        ("HUSHRUN_OWN_PASS_SECONDS", "0"),
        ("HUSHRUN_LOOKUP_WAIT_MS", "200"),
    ]);
    assert!(
        said.contains(
            "unit running: acme didn't answer within 200 ms, as HUSHRUN_LOOKUP_WAIT_MS says"
        ) && !said.contains("skipped"),
        "{said}"
    );
    fake.answer_lookups();
}

/// Says the checkout's HEAD is on its remote, as a push or a fetch would.
fn push(r: &Repo) {
    git::run(
        &r.repo,
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
        None,
    );
}

// covers: C-174
#[test]
fn pushed_code_waits_for_a_slow_servers_pass_and_code_only_this_machine_has_does_not() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // docs/ is outside every scope. The check takes 200 ms.
    std::fs::write(
        r.repo.join("hushrun.yaml"),
        "version: 1\nrepository: github.com/acme/shop\ndigest:\n  exclude: [\"docs/**\"]\n",
    )
    .expect("write");
    std::fs::write(r.repo.join("checks/test.sh"), "sleep 0.2\nexit 0\n").expect("write");
    git::commit_all(&r.repo, "times");
    let here = [IN_THE_RUN, THE_RULE];
    // This machine has run the check: it knows the check takes about 200 ms here.
    let first = r.unit(&here);
    assert!(first.contains("unit passed"), "{first}");
    // Another machine, with a cache of its own, passes the next commit, which was pushed.
    std::fs::write(r.repo.join("lib.txt"), "two\n").expect("write");
    git::commit_all(&r.repo, "two");
    push(&r);
    let elsewhere = r.root.join("elsewhere");
    let elsewhere = elsewhere.to_str().expect("utf-8");
    let other = [IN_THE_RUN, THE_RULE, ("HUSHRUN_CACHE_DIR", elsewhere)];
    assert!(r.unit(&other).contains("unit passed"));

    // From here the server answers after 150 ms: more than this check's budget, 100 ms and a
    // twentieth of 200 ms less what the run spent, and well within a second.
    fake.delay(Duration::from_millis(150));
    // Pushed code may have passed elsewhere: the run waits for the answer, and skips on it.
    let seen = fake.requests().len();
    let said = r.unit(&here);
    assert!(
        said.contains("unit skipped: this exact code passed") && !said.contains("own pass"),
        "{said}"
    );
    assert_eq!(requests(&fake, seen)[0], "GET v0/results", "{said}");
    // An edit outside the scope leaves the scope's files a pushed commit's: it waits too.
    std::fs::create_dir_all(r.repo.join("docs")).expect("mkdir");
    std::fs::write(r.repo.join("docs/notes.md"), "notes\n").expect("write");
    let seen = fake.requests().len();
    let said = r.unit(&here);
    assert!(
        said.contains("unit skipped: this exact code passed"),
        "{said}"
    );
    assert_eq!(requests(&fake, seen)[0], "GET v0/results", "{said}");

    // From here the server answers no lookup until the test says so, and what it would answer
    // is a pass: a run that returns has given its lookup up, and ran COMMAND.
    // An edit in the scope is code only this machine has, though the other passed the same
    // files.
    fake.hold_lookups();
    std::fs::write(r.repo.join("lib.txt"), "three\n").expect("write");
    assert!(r.unit(&other).contains("unit passed"));
    let seen = fake.requests().len();
    let said = r.unit(&here);
    assert_eq!(requests(&fake, seen)[0], "GET v0/results", "{said}");
    assert!(
        said.contains("unit running: acme didn't answer within ")
            && said.contains(", as long as this check waits on code that isn't pushed")
            && said.contains("unit passed"),
        "{said}"
    );

    // Committed and not pushed, it is still only here; once pushed, it waits, and skips.
    // \[ADR 0174, amended\] This machine passed it a moment ago, and a pass the server took is
    // one a lookup finds there: with that pass gone from this machine, it is only here.
    git::commit_all(&r.repo, "three");
    let ask = [IN_THE_RUN, THE_RULE, ("HUSHRUN_OWN_PASS_SECONDS", "0")];
    std::fs::remove_dir_all(r.cache().join("passes")).expect("rm");
    let said = r.unit(&ask);
    assert!(
        said.contains(", as long as this check waits on code that isn't pushed")
            && said.contains("unit passed"),
        "{said}"
    );
    let said = r.unit(&ask);
    assert!(
        said.contains(", as long as a check waits on code this machine passed")
            && said.contains("unit passed"),
        "{said}"
    );
    fake.answer_lookups();
    push(&r);
    let seen = fake.requests().len();
    let said = r.unit(&ask);
    assert!(
        said.contains("unit skipped: this exact code passed"),
        "{said}"
    );
    assert_eq!(requests(&fake, seen)[0], "GET v0/results", "{said}");
}

// covers: C-174, C-171
#[test]
fn a_pass_this_machine_recorded_past_its_window_waits_for_the_servers_answer() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // COMMAND leaves a line outside the repository each time it runs.
    std::fs::write(
        r.repo.join("checks/test.sh"),
        "echo ran >> ../ran.txt\nexit 0\n",
    )
    .expect("write");
    git::commit_all(&r.repo, "counts its runs");
    let runs = || {
        std::fs::read_to_string(r.root.join("ran.txt"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    // This machine passes the code, which is committed and not pushed, and the server takes the
    // pass: it is this machine's own.
    let first = r.unit(&[IN_THE_RUN]);
    assert!(first.contains("unit passed"), "{first}");
    assert_eq!(runs(), 1);
    let key = key_of_the_pass(&fake);
    let window_ended = |r: &Repo| {
        let before = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("time")
            .as_millis() as i64
            - 11 * 60 * 1000;
        r.edit_own_pass(&key, |entry| {
            entry["checked_at"] = json!(before);
            entry["recorded_at"] = json!(before);
        });
    };
    // The server was last asked 11 minutes ago, past the window: the run asks. The server
    // answers after 150 ms, past this check's budget for code only this machine has (100 ms and
    // a twentieth of its time, less what the run spent) and within the second it waits for code
    // whose pass the server holds.
    window_ended(&r);
    fake.delay(Duration::from_millis(150));
    let seen = fake.requests().len();
    let said = r.unit(&[IN_THE_RUN, THE_RULE]);
    assert!(
        said.contains("unit skipped: this exact code passed") && !said.contains("own pass"),
        "{said}"
    );
    // One lookup, answered and acted on, then the skip's record; COMMAND didn't run.
    let asked = requests(&fake, seen);
    assert_eq!(
        asked.iter().filter(|r| *r == "GET v0/results").count(),
        1,
        "{asked:?}"
    );
    assert_eq!(asked.first().map(String::as_str), Some("GET v0/results"));
    assert_eq!(asked.last().map(String::as_str), Some("POST v0/results"));
    assert_eq!(runs(), 1);

    // With the lookup held, the run says why it waited as long as it did, then runs COMMAND.
    window_ended(&r);
    fake.hold_lookups();
    let seen = fake.requests().len();
    let said = r.unit(&[IN_THE_RUN, THE_RULE]);
    assert_eq!(requests(&fake, seen)[0], "GET v0/results", "{said}");
    assert!(
        said.contains("unit running: acme didn't answer within ")
            && said.contains(", as long as a check waits on code this machine passed")
            && said.contains("unit passed"),
        "{said}"
    );
    assert_eq!(runs(), 2);
    fake.answer_lookups();
}

/// A machine with a cache of its own: another sandbox, CI or a teammate.
fn elsewhere(r: &Repo) -> String {
    r.root
        .join("elsewhere")
        .to_str()
        .expect("utf-8")
        .to_string()
}

// covers: C-174, C-194
#[test]
fn a_check_that_only_skipped_here_waits_by_the_time_it_took_where_it_passed() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let other_cache = elsewhere(&r);
    let other = [
        IN_THE_RUN,
        THE_RULE,
        ("HUSHRUN_CACHE_DIR", other_cache.as_str()),
    ];
    let here = [IN_THE_RUN, THE_RULE];
    // Another machine passes pushed code, and the check took 60 s there.
    push(&r);
    assert!(r.unit(&other).contains("unit passed"));
    fake.rewrite(|result| result["durationMs"] = json!(60_000));
    // This machine skips on that pass: it never ran the check, and the answer said its time.
    let said = r.unit(&here);
    assert!(
        said.contains("unit skipped: this exact code passed"),
        "{said}"
    );
    // The next commit, passed elsewhere too; then the server slows, as cold instances after a
    // deploy do: 1.5 s, more than the second a check this machine never ran waits, and less than
    // 100 ms and a twentieth of 60 s.
    std::fs::write(r.repo.join("lib.txt"), "two\n").expect("write");
    git::commit_all(&r.repo, "two");
    push(&r);
    assert!(r.unit(&other).contains("unit passed"));
    fake.rewrite(|result| result["durationMs"] = json!(60_000));
    fake.delay(Duration::from_millis(1500));
    let said = r.unit(&here);
    assert!(
        said.contains("unit skipped: this exact code passed") && !said.contains("didn't answer"),
        "{said}"
    );
    // With the server out of time even for that, the line says what it waited by.
    fake.hold_lookups();
    std::fs::write(r.repo.join("lib.txt"), "three\n").expect("write");
    git::commit_all(&r.repo, "three");
    push(&r);
    let said = r.unit(&here);
    assert!(
        said.contains("unit running: acme didn't answer within ")
            && said.contains(
                "s, as long as a check waits that this machine never ran, by the time it takes elsewhere"
            )
            && said.contains("unit passed"),
        "{said}"
    );
    fake.answer_lookups();
}

// covers: C-12, C-174, C-194
#[test]
fn the_servers_check_times_let_a_long_check_this_machine_never_ran_wait_for_a_slow_answer() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    fake.tell_check_times();
    let other_cache = elsewhere(&r);
    let other = [
        IN_THE_RUN,
        THE_RULE,
        ("HUSHRUN_CACHE_DIR", other_cache.as_str()),
    ];
    let here = [IN_THE_RUN, THE_RULE];
    // mdBook's shape: the Mac passed fmt and the 3 m 37 s test on pushed code.
    push(&r);
    run_check(&r, "fmt", &other);
    run_check(&r, "mdbook-test", &other);
    fake.rewrite(|result| {
        if result["check"] == "mdbook-test" {
            result["durationMs"] = json!(217_000);
        }
    });
    // A fresh sandbox: fmt's answer comes in time, and says how long the repository's checks take.
    let said = run_check(&r, "fmt", &here);
    assert!(
        said.contains("fmt skipped: this exact code passed"),
        "{said}"
    );
    // Then the server answers slower than a second, and the test, which this sandbox never ran,
    // waits by its time elsewhere: 100 ms and a twentieth of 3 m 37 s.
    fake.delay(Duration::from_millis(1500));
    let said = run_check(&r, "mdbook-test", &here);
    assert!(
        said.contains("mdbook-test skipped: this exact code passed")
            && !said.contains("didn't answer"),
        "{said}"
    );
    // A check the server named no time for waits a second, or, \[ADR 0201\] as here, twice as
    // long as the last first answer here took (1.5 s), up to 3 s.
    fake.hold_lookups();
    let said = run_check(&r, "clippy", &here);
    assert!(
        said.contains("clippy running: acme didn't answer within ")
            && said.contains(", as long as a check waits by how long its last answer here took"),
        "{said}"
    );
    fake.answer_lookups();
}

// covers: C-174, C-194, C-201
#[test]
fn a_server_that_answers_in_a_second_still_skips_checks_that_took_200_ms_elsewhere() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    fake.tell_check_times();
    let other_cache = elsewhere(&r);
    let other = [
        IN_THE_RUN,
        THE_RULE,
        ("HUSHRUN_CACHE_DIR", other_cache.as_str()),
    ];
    let here = [IN_THE_RUN, THE_RULE];
    let warm = |result: &mut Value| match result["check"].as_str() {
        Some("fmt") => result["durationMs"] = json!(200),
        Some("clippy") => result["durationMs"] = json!(1_000),
        _ => {}
    };
    // A warm Mac passed fmt in 200 ms, clippy in 1 s and the unit check on pushed code.
    push(&r);
    run_check(&r, "fmt", &other);
    run_check(&r, "clippy", &other);
    assert!(r.unit(&other).contains("unit passed"));
    fake.rewrite(warm);
    // A sandbox, where every answer takes a second: each process's first request pays the name,
    // the connection, TLS and a proxy, and the server some more. Its session's first command
    // waits for its answer, which says how long the repository's checks take.
    fake.delay(Duration::from_secs(1));
    let ready = r.hushrun(&["ready"], &here);
    assert!(
        stdout(&ready).contains("passed"),
        "{}{}",
        stdout(&ready),
        stderr(&ready)
    );
    // fmt and clippy never ran here. Their time elsewhere is short, but an answer here takes a
    // second, and the lookup is the only way such a check skips: each waits for it.
    for check in ["fmt", "clippy"] {
        let said = run_check(&r, check, &here);
        assert!(
            said.contains(&format!("{check} skipped: this exact code passed"))
                && !said.contains("didn't answer"),
            "{said}"
        );
    }
    // An edit no commit holds, which another sandbox made and passed too: code no remote has,
    // and still a check never run here, which waits for the answer all the same.
    std::fs::write(r.repo.join("lib.txt"), "two\n").expect("write");
    run_check(&r, "clippy", &other);
    fake.rewrite(warm);
    let said = run_check(&r, "clippy", &here);
    assert!(
        said.contains("clippy skipped: this exact code passed") && !said.contains("didn't answer"),
        "{said}"
    );
    // A server that doesn't answer at all costs such a check twice the last answer here (up to
    // 3 s), and the line says so.
    fake.hold_lookups();
    std::fs::write(r.repo.join("lib.txt"), "three\n").expect("write");
    let said = run_check(&r, "lint", &here);
    assert!(
        said.contains("lint running: acme didn't answer within ")
            && said.contains(", as long as a check waits by how long its last answer here took"),
        "{said}"
    );
    fake.answer_lookups();
}

// covers: C-173
#[test]
fn a_refusal_after_one_checks_run_is_told_by_the_next_run_of_any_check_once() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    fake.answer(
        "POST",
        "v0/results",
        400,
        json!({"error": {"code": "invalid", "message": "the result is malformed"}}),
        1,
    );
    run_check(&r, "lint", &[DETACHED]);
    eventually("the server refused lint's pass", || {
        outbox(&r)
            .first()
            .is_some_and(|entry| entry["state"] == "refused")
    });
    let line = "lint: its last run here passed, and acme didn't record it: the result is malformed";
    let other = run_check(&r, "build", &[DETACHED]);
    assert!(other.contains(line), "{other}");
    let again = run_check(&r, "test", &[DETACHED]);
    assert!(!again.contains("didn't record it"), "{again}");
}

// covers: C-143
#[test]
fn a_flush_names_each_check_it_couldnt_record_and_why() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Out of reach: the pass waits on this machine.
    fake.answer("POST", "v0/results", 503, json!({}), 4);
    r.unit(&[IN_THE_RUN]);
    fake.forget_answers();
    fake.answer(
        "POST",
        "v0/results",
        403,
        json!({"error": {"code": "forbidden", "message": "this token records nothing"}}),
        1,
    );
    let flushed = stderr(&r.hushrun(&["flush"], &[IN_THE_RUN]));
    assert!(
        flushed.contains("1 result refused by the backend"),
        "{flushed}"
    );
    assert!(
        flushed.contains(
            "hushrun: unit: its last run here passed, and acme didn't record it: this token records nothing"
        ),
        "{flushed}"
    );
    // Told once: the next flush and the next run say nothing of it.
    let again = stderr(&r.hushrun(&["flush"], &[IN_THE_RUN]));
    assert!(!again.contains("didn't record it"), "{again}");
}

// covers: C-143, C-22
#[test]
fn ready_says_each_result_that_waits_to_be_sent() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // Out of reach for the run, and still for `ready`'s flush.
    fake.answer("POST", "v0/results", 503, json!({}), 40);
    r.unit(&[IN_THE_RUN]);
    let ready = stdout(&r.hushrun(&["ready"], &[IN_THE_RUN]));
    assert!(
        ready.contains("unit: its last result here waits on this machine to be sent to acme"),
        "{ready}"
    );
}

// covers: C-173
#[test]
fn after_a_refusal_for_the_plan_a_run_records_its_result_itself_and_says_so() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let quota = hushrun_testkit::fake_results::quota_exceeded(
        "acme recorded its 2,000 checks this period",
        "https://hushrun.example/acme/billing",
    );
    fake.answer("POST", "v0/results", 402, quota.clone(), 1);
    r.unit(&[DETACHED]);
    eventually("the server refused it", || {
        outbox(&r)
            .first()
            .is_some_and(|entry| entry["state"] == "refused")
    });
    // Another version of the code, while the plan still refuses: the run doesn't leave its
    // record for after it, so the refusal is in its own last line.
    std::fs::write(r.repo.join("lib.txt"), "two\n").expect("write");
    fake.answer("POST", "v0/results", 402, quota, 1);
    let next = r.unit(&[DETACHED]);
    assert!(
        next.contains("not recorded: acme recorded its 2,000 checks this period"),
        "{next}"
    );
    // A record the server takes ends it: the run after leaves its record again.
    std::fs::write(r.repo.join("lib.txt"), "three\n").expect("write");
    let taken = r.unit(&[IN_THE_RUN]);
    assert!(taken.contains("unit passed in "), "{taken}");
    std::fs::write(r.repo.join("lib.txt"), "four\n").expect("write");
    let left = r.unit(&[DETACHED]);
    assert!(!left.contains("not recorded"), "{left}");
    eventually("the left record was taken", || {
        passes_recorded(&fake, "unit") == 2
    });
}
