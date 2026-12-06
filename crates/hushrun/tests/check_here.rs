//! \[ADR 0175\] What this machine remembers of a check (C-175): the lines `hushrun run`, `hushrun
//! ready` and `hushrun doctor` say from it, and \[ADR 0176\] `hushrun why NAME` (C-176). \[ADR
//! 0142\] And the line of a record that waits on this machine (C-143).
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

use hushrun_testkit::env::Hermetic as _;
use hushrun_testkit::fake_results::FakeResults;
use hushrun_testkit::git;
use serde_json::json;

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

const PACKAGE: &str = r#"{
  "name": "shop",
  "scripts": {
    "test": "hushrun run unit -- sh checks/test.sh"
  }
}
"#;

/// The check every test here runs, as package.json's `test` script runs it.
const UNIT: &[&str] = &["run", "unit", "--", "sh", "checks/test.sh"];

/// The lookup waits as C-174 says, not as long as L-4 allows (`.cargo/config.toml`).
const THE_RULE: (&str, &str) = ("HUSHRUN_LOOKUP_WAIT_MS", "");

/// A repository with one check, a README, a cache of its own, and the fake as its backend.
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
        std::fs::write(repo.join("lib.rs"), "one\n").expect("write");
        std::fs::write(repo.join("README.md"), "# shop\n").expect("write");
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
        cmd.output().expect("hushrun")
    }

    /// `hushrun run unit -- sh checks/test.sh`: its exit code and what it said.
    fn unit(&self, vars: &[(&str, &str)]) -> (i32, String) {
        let out = self.hushrun(UNIT, vars);
        (out.status.code().unwrap_or(-1), stderr(&out))
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.repo.join(path), text).expect("write");
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The last line `text` holds.
fn last(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

const NEVER: &str = "never passed here";

// covers: C-175
#[test]
fn three_fails_over_two_versions_say_so_once_and_a_pass_clears_it() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.write("checks/test.sh", "exit 1\n");
    // Twice on the same code: too few to say anything.
    for _ in 0..2 {
        let (code, said) = r.unit(&[]);
        assert_eq!(code, 1, "{said}");
        assert!(!said.contains(NEVER), "{said}");
    }
    // Another version fails too: the run's last line says it, once.
    r.write("lib.rs", "two\n");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 1, "{said}");
    assert!(
        last(&said).starts_with("hushrun: unit failed in ")
            && last(&said).ends_with(
                "(exit 1); unit has failed here 3 times on 2 versions of the code and never passed here"
            ),
        "{said}"
    );
    let (_, said) = r.unit(&[]);
    assert!(!said.contains(NEVER), "{said}");
    // doctor says it too, with when the first of them was.
    let doctor = stdout(&r.hushrun(&["doctor"], &[]));
    let line = doctor
        .lines()
        .find(|line| line.contains("unit: never passed on this machine (4 runs since 20"))
        .unwrap_or_else(|| panic!("{doctor}"));
    assert!(line.starts_with("warn  checks "), "{doctor}");
    // A pass clears it: a fail after one says nothing of it, nor does doctor.
    r.write("checks/test.sh", "exit 0\n");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    r.write("checks/test.sh", "exit 1\n");
    r.write("lib.rs", "three\n");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 1, "{said}");
    assert!(!said.contains(NEVER), "{said}");
    let doctor = stdout(&r.hushrun(&["doctor"], &[]));
    assert!(!doctor.contains("never passed"), "{doctor}");
    // In CI nothing is kept, and nothing is said.
    let ci_cache = r.root.join("ci-cache");
    let in_ci = [
        ("CI", "true"),
        ("HUSHRUN_CACHE_DIR", ci_cache.to_str().expect("utf-8")),
    ];
    for text in ["four\n", "five\n", "six\n"] {
        r.write("lib.rs", text);
        let (code, said) = r.unit(&in_ci);
        assert_eq!(code, 1, "{said}");
        assert!(!said.contains(NEVER), "{said}");
    }
    assert!(!ci_cache.join("checks").exists());
}

// covers: C-175
#[test]
fn ready_names_a_check_that_passes_in_ci_and_failed_here_on_the_same_files() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.write("checks/test.sh", "exit 1\n");
    git::commit_all(&r.repo, "fails here");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 1, "{said}");
    // CI passes the same files.
    let (key, mut pass) = fake
        .recorded_by_key()
        .into_iter()
        .find(|(_, result)| result["result"] == "fail")
        .expect("the fail");
    pass["result"] = json!("pass");
    pass["exitCode"] = json!(0);
    pass["provider"] = json!("github");
    pass["startedAt"] = json!("2099-01-01T00:00:00.000Z");
    fake.record(&key, pass);
    let ready = r.hushrun(&["ready"], &[]);
    let text = stdout(&ready);
    assert!(text.contains("passed  unit"), "{text}{}", stderr(&ready));
    assert!(
        text.contains(
            "unit passes in CI and failed here on the same files (just now): this machine differs from CI; hushrun doctor says what it knows"
        ),
        "{text}"
    );
    // A machine that never failed it has nothing to say.
    let elsewhere = r.root.join("elsewhere");
    let other = r.hushrun(
        &["ready"],
        &[("HUSHRUN_CACHE_DIR", elsewhere.to_str().expect("utf-8"))],
    );
    assert!(
        !stdout(&other).contains("failed here"),
        "{}",
        stdout(&other)
    );
}

// covers: C-174, C-175
#[test]
fn a_checks_time_kept_by_an_older_hushrun_is_still_read() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    // What an older hushrun kept instead of the record: `durations/<id>`, the same id.
    let checks = r.cache().join("checks");
    let id = std::fs::read_dir(&checks)
        .expect("checks")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        // What was heard of the server and its checks' times is no check's record (C-194, C-201).
        .filter(|name| !name.starts_with("heard-") && !name.starts_with("told-"))
        .find_map(|name| name.strip_suffix(".json").map(str::to_string))
        .expect("a record");
    let older = || {
        std::fs::remove_dir_all(&checks).expect("rm");
        std::fs::create_dir_all(r.cache().join("durations")).expect("mkdir");
        std::fs::write(r.cache().join("durations").join(&id), "200\n").expect("write");
    };
    older();
    // The server answers no lookup until the test says so: the run waits what its budget
    // says, and the line says which budget that was.
    fake.hold_lookups();
    r.write("lib.rs", "two\n");
    let (code, said) = r.unit(&[THE_RULE]);
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains(", as long as this check waits on code that isn't pushed"),
        "{said}"
    );
    // With neither, the check is one this machine never ran.
    std::fs::remove_dir_all(&checks).expect("rm");
    std::fs::remove_dir_all(r.cache().join("durations")).expect("rm");
    r.write("lib.rs", "three\n");
    let (_, said) = r.unit(&[THE_RULE]);
    assert!(
        said.contains(", as long as a check this machine never ran waits"),
        "{said}"
    );
    fake.answer_lookups();
}

// covers: C-143
#[test]
fn a_result_that_waits_on_this_machine_is_said_as_delayed() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    // The server fails the record: the pass waits on this machine.
    fake.answer("POST", "v0/results", 503, json!({}), 4);
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    let line = last(&said);
    assert!(
        line.starts_with("hushrun: unit passed in ")
            && line.contains(
                "; its record is delayed: the result waits on this machine, and the next run, hushrun ready or hushrun flush sends it ("
            )
            && line.ends_with(&format!("({}: recording the result: 503)", fake.url()))
            && !line.contains("couldn't be recorded"),
        "{said}"
    );
    assert!(fake.recorded().is_empty());
}

// covers: C-176
#[test]
fn why_names_the_files_that_changed_since_the_check_last_passed_here() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    let why = |r: &Repo| {
        let out = r.hushrun(&["why", "unit"], &[]);
        assert!(out.status.success(), "{}", stderr(&out));
        stdout(&out)
    };
    // Nothing yet to say why from.
    assert!(
        why(&r).starts_with("unit: this machine has no run of it in the last 30 days"),
        "{}",
        why(&r)
    );
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    let said = why(&r);
    assert!(
        said.starts_with("unit ran: it hadn't passed on this machine in the 30 days before\n")
            && said.contains("  it passed here just now, so a run now skips it"),
        "{said}"
    );
    // Only the README changed: the run ran, and why says so, with what would have skipped it.
    r.write("README.md", "# shop\n\nA shop.\n");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    let said = why(&r);
    assert!(
        said.starts_with(
            "unit ran: only README.md changed since it last passed here. Nothing hushrun can read says unit reads it; a scope that leaves it out would have skipped this run: hushrun init leaves documentation out\n"
        ) && said.contains("  it passed here just now, so a run now skips it"),
        "{said}"
    );
    // Code changed too: no word of a scope.
    r.write("lib.rs", "two\n");
    let said = why(&r);
    assert!(
        said.starts_with("unit runs: only lib.rs changed since it last passed here\n"),
        "{said}"
    );
    r.write("lib.rs", "one\n");
    // Back to the code of an older pass here: it skips.
    r.write("README.md", "# shop\n");
    let said = why(&r);
    assert!(
        said.starts_with("unit skips: this exact code passed here just now\n"),
        "{said}"
    );
    // ready says it of a commit only documentation changed in.
    r.write("README.md", "# shop\n\nA shop, again.\n");
    git::commit_all(&r.repo, "docs");
    let ready = stdout(&r.hushrun(&["ready"], &[]));
    assert!(
        ready.contains(
            "unit runs: only README.md changed since it last passed here. Nothing hushrun can read says unit reads it; a scope that leaves it out would skip it: hushrun init leaves documentation out"
        ),
        "{ready}"
    );
    // git pruned the tree of the last pass: a plainer answer, and no error.
    git::run(&r.repo, &["prune", "--expire=now"], None);
    let said = why(&r);
    assert!(
        said.starts_with("unit runs: its files changed since it last passed here, just now\n"),
        "{said}"
    );
}

/// The scopes `hushrun init` writes for a repository of one scope (ADR 0181): `code` leaves the
/// README out, `all` holds every file.
const SCOPES: &str = r#"version: 1
repository: github.com/acme/shop
scopes:
  code:
    include:
      - "**"
    exclude:
      - "README.md"
  all:
    include:
      - "**"
"#;

/// package.json with a reader, `fmt`, a person wrapped by hand under `--scope code`, and `unit`.
const SCOPED_PACKAGE: &str = r#"{
  "name": "shop",
  "scripts": {
    "fmt": "hushrun run --scope code fmt -- sh checks/dprint.sh",
    "test": "hushrun run --scope code unit -- test -f lib.rs"
  }
}
"#;

/// The line a reader run under `code` says, as it starts and as it ends.
const UNREAD: &str = "dprint reads Markdown, which scope code leaves out; run it with --scope all";

/// \[ADR 0181\] item 6, the run's guard: a check whose command reads Markdown, run by hand under a
/// scope that leaves the README out, never skips after a change to only the README, and records
/// nothing under that scope; a check that reads nothing still skips, and so does the reader under
/// a scope of every file. `hushrun ready` and `hushrun why` say what the run does.
// covers: C-14, C-15, C-176
#[test]
fn a_reader_under_a_scope_that_leaves_the_readme_out_runs_and_records_nothing() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.write("hushrun.yaml", SCOPES);
    r.write("package.json", SCOPED_PACKAGE);
    r.write("checks/dprint.sh", "exit 0\n");
    git::commit_all(&r.repo, "scopes");
    let fmt: &[&str] = &[
        "run",
        "--scope",
        "code",
        "fmt",
        "--",
        "sh",
        "checks/dprint.sh",
    ];
    // package.json names dprint, so a shell, which may start it, would read Markdown too: a
    // check that reads nothing starts a program of its own.
    let unit: &[&str] = &[
        "run", "--scope", "code", "unit", "--", "test", "-f", "lib.rs",
    ];
    let run = |args: &[&str]| {
        let out = r.hushrun(args, &[]);
        (out.status.code().unwrap_or(-1), stderr(&out))
    };
    // What the server holds of `check` under `scope`: every result, or its passes.
    let recorded = |check: &str, scope: &str, pass: bool| {
        fake.recorded()
            .into_iter()
            .filter(|result| result["check"] == check && result["scope"] == scope)
            .filter(|result| !pass || result["result"] == "pass")
            .count()
    };
    for (code, said) in [run(fmt), run(unit)] {
        assert_eq!(code, 0, "{said}");
    }
    // Only the README changes.
    r.write("README.md", "# shop\n\nA shop.\n");
    let (code, said) = run(fmt);
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains(&format!("hushrun: fmt running: {UNREAD}\n")),
        "{said}"
    );
    assert!(
        last(&said).starts_with("hushrun: fmt passed in ")
            && last(&said).ends_with(&format!("; not recorded: {UNREAD}")),
        "{said}"
    );
    assert!(!said.contains("skipped"), "{said}");
    assert_eq!(recorded("fmt", "code", false), 0, "{:?}", fake.recorded());
    // A check that reads nothing skips on its pass under the same scope.
    let (code, said) = run(unit);
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("hushrun: unit skipped: this exact code passed"),
        "{said}"
    );
    assert_eq!(recorded("unit", "code", true), 1, "{:?}", fake.recorded());
    // The reader under a scope of every file is recorded, and skips on its pass.
    let all: &[&str] = &[
        "run",
        "--scope",
        "all",
        "fmt",
        "--",
        "sh",
        "checks/dprint.sh",
    ];
    let (code, said) = run(all);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains(UNREAD), "{said}");
    assert_eq!(recorded("fmt", "all", true), 1, "{:?}", fake.recorded());
    let (_, said) = run(all);
    assert!(
        said.contains("hushrun: fmt skipped: this exact code passed"),
        "{said}"
    );
    // ready doesn't ask for a run that would record nothing, and says why.
    git::commit_all(&r.repo, "docs");
    let ready = stdout(&r.hushrun(&["ready"], &[]));
    let line = ready
        .lines()
        .find(|line| line.contains(" code/fmt "))
        .unwrap_or_else(|| panic!("{ready}"));
    assert!(
        line.trim_start().starts_with("ci ")
            && line.ends_with(&format!(
                "it runs every time, and nothing is recorded: {UNREAD}"
            )),
        "{ready}"
    );
    // why says it of a run under `code`, when that is the check's newest here.
    std::fs::remove_dir_all(r.cache().join("checks")).expect("rm");
    let (code, said) = run(fmt);
    assert_eq!(code, 0, "{said}");
    let out = r.hushrun(&["why", "fmt"], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).starts_with(&format!("fmt ran: {UNREAD}\n")),
        "{}",
        stdout(&out)
    );
}

/// \[ADR 0176\] \[ADR 0181\] `hushrun why`'s documentation is init's: a change to only `AUTHORS`
/// or a `.txt` file at the root, which init leaves out, is a change a scope could leave out.
// covers: C-176
#[test]
fn why_counts_the_documentation_init_leaves_out() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    r.write("AUTHORS", "ana\n");
    r.write("NOTES.txt", "notes\n");
    git::commit_all(&r.repo, "authors");
    let (code, said) = r.unit(&[]);
    assert_eq!(code, 0, "{said}");
    for (file, text) in [("AUTHORS", "ana\nbo\n"), ("NOTES.txt", "more notes\n")] {
        r.write(file, text);
        let out = r.hushrun(&["why", "unit"], &[]);
        assert!(out.status.success(), "{}", stderr(&out));
        let said = stdout(&out);
        assert!(
            said.starts_with(&format!(
                "unit runs: only {file} changed since it last passed here. Nothing hushrun can read says unit reads it; a scope that leaves it out would skip it: hushrun init leaves documentation out\n"
            )),
            "{said}"
        );
        git::run(&r.repo, &["checkout", "--", file], None);
    }
}

/// A Rust repository's checks, which hushrun.yaml alone names: no package.json script and no CI
/// file runs them through hushrun, so only hushrun.yaml and this machine's runs say what they are.
const NAMED_ONLY: &str = "version: 1
repository: github.com/acme/shop
scopes:
  code:
    include: [\"**\"]
    exclude: [\"*.md\", \"LICENSE*\"]
checks:
  fmt: {}
  test:
    tests: reuse
";

/// `hushrun run --scope code test -- sh checks/test.sh`, as a person or an agent runs the check.
const NAMED_TEST: &[&str] = &[
    "run",
    "--scope",
    "code",
    "test",
    "--",
    "sh",
    "checks/test.sh",
];

impl Repo {
    /// The pre-push hook, for an agent's push of HEAD to the origin's main: its exit code and
    /// what it said.
    fn pre_push(&self) -> (Option<i32>, String) {
        use std::io::Write as _;
        let head =
            String::from_utf8(git::run(&self.repo, &["rev-parse", "HEAD"], None)).expect("utf-8");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hushrun"));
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
            .env("CLAUDECODE", "1")
            .args([
                "hook",
                "pre-push",
                "origin",
                "https://github.com/acme/shop.git",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().expect("hushrun");
        let line = format!(
            "refs/heads/main {} refs/heads/main {}\n",
            head.trim(),
            "0".repeat(40)
        );
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(line.as_bytes())
            .expect("write");
        let out = child.wait_with_output().expect("hushrun");
        (out.status.code(), stderr(&out))
    }
}

/// The line of `ready`'s text about `check`.
fn ready_line<'a>(text: &'a str, check: &str) -> &'a str {
    text.lines()
        .find(|line| line.split_whitespace().nth(1) == Some(check))
        .unwrap_or_else(|| panic!("no line for {check}: {text}"))
}

// covers: C-22, C-23
#[test]
fn ready_and_the_guard_know_the_checks_hushrun_yaml_alone_names() {
    let fake = FakeResults::start();
    let r = Repo::new(&fake);
    std::fs::remove_file(r.repo.join("package.json")).expect("rm");
    r.write("hushrun.yaml", NAMED_ONLY);
    git::commit_all(&r.repo, "checks named in hushrun.yaml alone");
    // Nothing here has run them yet: each is still to run, and its line says how.
    let ready = r.hushrun(&["ready"], &[]);
    let text = stdout(&ready);
    assert!(!text.contains("knows no checks"), "{text}");
    assert_eq!(ready.status.code(), Some(10), "{text}{}", stderr(&ready));
    for check in ["fmt", "test"] {
        let line = ready_line(&text, check);
        assert!(
            line.trim_start().starts_with("missing ")
                && line.ends_with(&format!(
                    "hushrun.yaml names it, and no script, CI file or run on this machine says its command: run it once with `hushrun run --scope code {check} -- COMMAND`"
                )),
            "{text}"
        );
    }
    // The pre-push hook refuses an agent's push until they ran.
    let (code, said) = r.pre_push();
    assert_eq!(code, Some(10), "{said}");
    assert!(
        said.contains("push refused") && said.contains("fmt and test"),
        "{said}"
    );

    // Once test ran here, its command is the one it ran with: ready looks it up, and it passed.
    let out = r.hushrun(NAMED_TEST, &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&r.hushrun(&["ready"], &[]));
    assert!(
        ready_line(&text, "test")
            .trim_start()
            .starts_with("passed "),
        "{text}"
    );
    assert!(
        ready_line(&text, "fmt")
            .trim_start()
            .starts_with("missing "),
        "{text}"
    );
    // A change to the code: test is to run again, with the command that runs it.
    r.write("lib.rs", "two\n");
    git::commit_all(&r.repo, "two");
    let text = stdout(&r.hushrun(&["ready"], &[]));
    let line = ready_line(&text, "test");
    assert!(
        line.trim_start().starts_with("missing ") && line.contains("no pass yet"),
        "{text}"
    );
    assert!(
        text.contains("  hushrun run --scope code test -- sh checks/test.sh\n"),
        "{text}"
    );
    // A change to what the scope leaves out changes nothing: test passed on the code.
    let out = r.hushrun(NAMED_TEST, &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    r.write("README.md", "# shop, again\n");
    git::commit_all(&r.repo, "readme");
    let text = stdout(&r.hushrun(&["ready"], &[]));
    assert!(
        ready_line(&text, "test")
            .trim_start()
            .starts_with("passed "),
        "{text}"
    );
}
