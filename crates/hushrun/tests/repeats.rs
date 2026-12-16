//! `hushrun repeats` (C-211) end to end: the binary, a fake `gh` that answers as GitHub's API
//! does, and a clone already in the cache, so nothing reaches the network. A first run asks the
//! fake gh and fills the cache; a second, `--offline` and with no gh at all, answers the same from
//! the cache alone. The JSON is checked against `docs/schemas/hushrun-repeats.v1.schema.json`.
//!
//! One test: it starts the binary, which is slow.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};

use hushrun_testkit::env::Hermetic as _;
use hushrun_testkit::git;
use serde_json::{Value, json};

const NOW: &str = "2026-12-16T00:00:00Z";

/// The repository's CI: one job, whose `cargo test` step is a check.
const WORKFLOW: &str = "name: CI
on: [push]
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo test
";

/// A run of the workflow on `sha` (tree `tree`), started `start` minutes past 10:00 on
/// 2026-12-10.
fn run(id: u64, sha: &str, tree: &str, start: u32) -> Value {
    let at = format!("2026-12-10T10:{start:02}:00Z");
    json!({
        "id": id, "workflow_id": 7, "path": ".github/workflows/ci.yml", "name": "CI",
        "event": "push", "head_sha": sha, "head_branch": "main",
        "head_commit": {"id": sha, "tree_id": tree}, "run_attempt": 1,
        "status": "completed", "conclusion": "success",
        "run_started_at": at, "created_at": at, "updated_at": format!("2026-12-10T10:{:02}:00Z", start + 5),
        "pull_requests": []
    })
}

/// The run's one job: checkout, then `cargo test` for four minutes, which passes.
fn jobs(run: u64, start: u32) -> Value {
    let t = |m: u32| format!("2026-12-10T10:{:02}:00Z", start + m);
    let step = |number: u32, name: &str, from: u32, to: u32| {
        json!({"name": name, "number": number, "status": "completed", "conclusion": "success",
               "started_at": t(from), "completed_at": t(to)})
    };
    json!({"total_count": 1, "jobs": [{
        "id": run * 10, "run_id": run, "name": "test", "run_attempt": 1,
        "status": "completed", "conclusion": "success",
        "started_at": t(0), "completed_at": t(5), "labels": ["ubuntu-latest"],
        "steps": [
            step(1, "Set up job", 0, 0),
            step(2, "Run actions/checkout@v4", 0, 1),
            step(3, "Run cargo test", 1, 5),
            step(4, "Complete job", 5, 5),
        ]
    }]})
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

/// A fake gh that answers `gh api --include -X GET PATH` from files beside it, with GitHub's
/// status line and rate-limit headers.
fn fake_gh(bin: &Path, runs: &Value, jobs: &[(u64, Value)]) {
    use std::os::unix::fs::PermissionsExt as _;
    write(
        &bin.join("rate_limit.json"),
        r#"{"resources":{"core":{"limit":5000,"remaining":4990,"reset":4102444800}}}"#,
    );
    write(
        &bin.join("repo.json"),
        r#"{"private":false,"default_branch":"main"}"#,
    );
    write(&bin.join("runs.json"), &runs.to_string());
    let mut cases = String::new();
    for (id, body) in jobs {
        write(&bin.join(format!("jobs-{id}.json")), &body.to_string());
        cases.push_str(&format!(
            "  repos/acme/shop/actions/runs/{id}/jobs*) body=jobs-{id}.json ;;\n"
        ));
    }
    let script = format!(
        r#"#!/bin/sh
for last; do :; done
printf '%s\n' "$last" >> "$(dirname "$0")/calls"
case "$last" in
  rate_limit) body=rate_limit.json ;;
{cases}  repos/acme/shop/actions/runs\?*) body=runs.json ;;
  repos/acme/shop) body=repo.json ;;
  *) printf 'HTTP/2.0 404 Not Found\n\n{{"message":"Not Found"}}\n'; exit 1 ;;
esac
printf 'HTTP/2.0 200 OK\nX-Ratelimit-Remaining: 4990\nX-Ratelimit-Reset: 4102444800\n\n'
cat "$(dirname "$0")/$body"
"#
    );
    let gh = bin.join("gh");
    write(&gh, &script);
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// `hushrun repeats acme/shop --format json --cache CACHE`, with `bin` first on PATH.
fn repeats(root: &Path, cache: &Path, bin: &Path, more: &[&str]) -> (i32, String, String) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path)),
    )
    .expect("PATH");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hushrun"));
    cmd.hermetic();
    cmd.current_dir(root)
        .env("PATH", path)
        .env("HUSHRUN_CACHE_DIR", root.join("hushrun-cache"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "repeats",
            "acme/shop",
            "--format",
            "json",
            "--now",
            NOW,
            "--cache",
        ])
        .arg(cache)
        .args(more)
        .stdin(Stdio::null());
    let output = cmd.output().expect("hushrun");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn valid(value: &Value) {
    let schema = hushrun_testkit::schema::load("hushrun-repeats.v1.schema.json");
    let violations = hushrun_testkit::schema::violations(&schema, value);
    assert!(violations.is_empty(), "{violations:#?}\n{value:#}");
}

// covers: C-211
#[test]
fn a_repeat_read_through_gh_then_offline_from_the_cache() {
    let root = tempfile::tempdir().expect("tempdir");
    let root = root.path();

    // The repository: the workflow, then a commit that changes no file, so its tree is the
    // same and CI's second run of `cargo test` repeats the first.
    let source = root.join("shop");
    std::fs::create_dir_all(&source).expect("mkdir");
    git::init(&source, "sha1");
    write(&source.join(".github/workflows/ci.yml"), WORKFLOW);
    write(
        &source.join("Cargo.toml"),
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(&source.join("src/lib.rs"), "pub fn shop() {}\n");
    let first = git::commit_all(&source, "the shop");
    let second = git::commit_all(&source, "nothing changed");
    let tree = git::text(&source, &["rev-parse", "HEAD^{tree}"]);

    // The clone already in the cache, as a first run would have left it; its origin is the
    // repository above, so fetching it again needs no network.
    let cache = root.join("cache");
    let folder = cache.join("acme__shop");
    std::fs::create_dir_all(&folder).expect("mkdir");
    git::run(
        root,
        &[
            "clone",
            "--bare",
            "-q",
            source.to_str().unwrap(),
            folder.join("clone.git").to_str().unwrap(),
        ],
        None,
    );

    let bin = root.join("bin");
    let runs = json!({"total_count": 2, "workflow_runs": [
        run(101, &first, &tree, 0),
        run(102, &second, &tree, 20),
    ]});
    fake_gh(&bin, &runs, &[(101, jobs(101, 0)), (102, jobs(102, 20))]);

    let (code, stdout, stderr) = repeats(root, &cache, &bin, &[]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("hushrun: reading the runs of acme/shop"),
        "{stderr}"
    );
    let online: Value = serde_json::from_str(&stdout).expect("JSON on stdout, nothing else");
    valid(&online);
    assert_eq!(online["schema"], "hushrun-repeats/v1");
    assert_eq!(online["read"]["runs"], 2);
    assert_eq!(online["read"]["jobs"], 2);
    assert_eq!(online["private"], false);
    // The second `cargo test`, four minutes, ran on files that had already passed it.
    assert_eq!(online["measured"]["repeats"]["steps"], 1, "{online:#}");
    assert_eq!(online["measured"]["repeats"]["ms"], 240_000);
    assert_eq!(online["measured"]["countedMs"], 480_000);
    let row = online["mappings"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["counted"] == true)
        .expect("a counted row");
    assert_eq!(row["step"], "Run cargo test");
    assert_eq!(row["executions"], 2);
    let calls = std::fs::read_to_string(bin.join("calls")).expect("gh was asked");
    assert!(
        calls.contains("repos/acme/shop/actions/runs/102/jobs"),
        "{calls}"
    );

    // Again, offline, with a gh that fails and notes being called: the same answer, from the
    // cache alone.
    let refusing = root.join("refusing");
    write(
        &refusing.join("gh"),
        "#!/bin/sh\ntouch \"$(dirname \"$0\")/called\"\nexit 1\n",
    );
    std::fs::set_permissions(
        refusing.join("gh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    let (code, stdout, stderr) = repeats(root, &cache, &refusing, &["--offline", "-q"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "-q prints nothing on stderr: {stderr}");
    let offline: Value = serde_json::from_str(&stdout).expect("JSON");
    valid(&offline);
    assert_eq!(offline["measured"], online["measured"]);
    assert_eq!(offline["mappings"], online["mappings"]);
    assert_eq!(offline["read"]["asked"], 0);
    assert!(
        !refusing.join("called").exists(),
        "--offline asks gh nothing"
    );

    // Past 90 days is a usage error, before anything is asked.
    let (code, _, stderr) = repeats(root, &cache, &refusing, &["--days", "91"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--days is 1 to 90"), "{stderr}");
}
