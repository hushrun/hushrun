//! \[ADR 0167\] What each of a sandbox's setups did (C-170): `<cache dir>/setup.json`,
//! `hushrun.setup/v1`, with one run for each setup that leaves one: `hushrun hook session-start`,
//! the script Cursor's Build runs, Antigravity's Environment setup script, and \[ADR 0187\] Claude
//! Code on the web's setup script (C-178). `hushrun doctor`
//! reads it to say whether the platform ran hushrun's setup here, and session-start reads its own
//! run to skip the steps a start just ran on the same commit.
//!
//! A run is written by [`write()`] and read by [`read()`], and nothing else touches the file: it is
//! written whole, through a temporary file and a rename, holding `setup.lock`, so two setups at
//! once never lose each other's run. Each step's outcome is one of a closed list
//! ([`Outcome`]), never inferred from which files exist. Whether a run is current, stale or never
//! happened is decided by [`seen`] when it is read, against the commit and the clock then: a run
//! for another commit, or older than the 24 hours fetched results are read, is stale, whatever it
//! was when it was written.
//!
//! The shell scripts write their run through `hushrun hook record` ([`record`]), so the format
//! has one writer. Where hushrun itself failed to install there is nothing to call, and no run is
//! what doctor calls "never ran here".

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::anyhow;
use serde::{Deserialize, Serialize};

use crate::cli::{GlobalOpts, RecordArgs};
use crate::cmd::session_start::{Outcome, STAMP_MINUTES, Step, Summary};
use crate::exit::{CmdResult, Exit, Failure};

/// The file's schema.
pub const SCHEMA: &str = "hushrun.setup/v1";

/// The file, in hushrun's cache directory.
pub const FILE: &str = "setup.json";

/// The lock every write holds, for as long as it reads the file, changes one run and renames the
/// new file into place.
const LOCK: &str = "setup.lock";

/// Which setup a run is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    /// `hushrun hook session-start` (C-168).
    SessionStart,
    /// `.cursor/hushrun-install.sh`, which Cursor's Build runs (C-145).
    CursorBuild,
    /// Antigravity's Environment setup script, `recipes/agent-clouds/antigravity-env-setup.sh`.
    AntigravitySetup,
    /// \[ADR 0187\] Claude Code on the web's setup script,
    /// `recipes/agent-clouds/claude-code-setup.sh` (C-178): it runs once, and the environment's
    /// sessions start from the disk it leaves.
    ClaudeSetup,
}

impl By {
    /// Every setup this hushrun knows.
    pub const ALL: [By; 4] = [
        By::SessionStart,
        By::CursorBuild,
        By::AntigravitySetup,
        By::ClaudeSetup,
    ];

    /// Its key in the file, and its word for `hushrun hook record`.
    pub fn word(self) -> &'static str {
        match self {
            By::SessionStart => "session-start",
            By::CursorBuild => "cursor-build",
            By::AntigravitySetup => "antigravity-setup",
            By::ClaudeSetup => "claude-setup",
        }
    }

    fn of_word(word: &str) -> Option<By> {
        By::ALL.into_iter().find(|by| by.word() == word)
    }

    /// What ran, as a line says it: `<this> ran 2 h ago`.
    pub fn ran(self) -> &'static str {
        match self {
            By::SessionStart => "the session-start hook ran",
            By::CursorBuild => "Cursor's Build ran .cursor/hushrun-install.sh",
            By::AntigravitySetup => "Antigravity's Environment setup script ran",
            By::ClaudeSetup => "Claude Code on the web's setup script ran",
        }
    }

    /// \[ADR 0187\] Whether its run is a disk the platform saves and starts each session from,
    /// for days and across commits: its age and commit then say how old that disk is, and are no
    /// fault, since the session-start hook brings each session what is newer (C-178).
    pub fn snapshot(self) -> bool {
        self == By::ClaudeSetup
    }

    /// What a line says when there is no run: that it never ran here, and the one thing to check.
    pub fn never(self, platform: Option<&str>) -> String {
        match self {
            By::SessionStart => {
                let file = match platform {
                    Some("antigravity-remote") => {
                        "the `hushrun` group in .agents/hooks.json (`hushrun init --agent-clouds antigravity`)"
                    }
                    _ => {
                        "the SessionStart hook in .claude/settings.json (`hushrun init --agent-clouds claude-code`)"
                    }
                };
                format!(
                    "the session-start hook never ran here: check that {file} is committed on the branch this session started from, and that hushrun is installed before the session starts; a hushrun from 0.22 or older, such as one package.json pins, leaves no record"
                )
            }
            By::CursorBuild => "Cursor's Build never ran .cursor/hushrun-install.sh here, or this agent started before the Build ended, as the first one after a change to the environment does: the next agent boots its disk. Otherwise, check that the environment's environment.json location points at the committed .cursor/environment.json, whose install runs the script; that both are on the default branch, the only one Builds read; and that the Build runs as root or with passwordless sudo, which installing hushrun needs. A script from hushrun 0.22 or older, or a hushrun that old on a disk an earlier Build prepared, leaves no record: `hushrun init --agent-clouds cursor` updates the script".to_string(),
            By::AntigravitySetup => "Antigravity's Environment setup script never ran here: check that the remote project's Environment setup holds recipes/agent-clouds/antigravity-env-setup.sh whole, from hushrun 0.23 or newer, which leaves this record".to_string(),
            By::ClaudeSetup => "Claude Code on the web's setup script never ran hushrun here: check that the environment's Setup script holds recipes/agent-clouds/claude-code-setup.sh whole, from hushrun 0.24 or newer, which leaves this record. Without it the session-start hook pulls the stores in every session, after the setup script's install already ran without them".to_string(),
        }
    }

    /// Where a failed step's reason is, for a setup whose output hushrun doesn't keep.
    pub fn log(self) -> &'static str {
        match self {
            By::SessionStart => "session-start.log in hushrun's cache directory says why",
            By::CursorBuild => "the Build's log says why",
            By::AntigravitySetup => "the setup script's output says why",
            By::ClaudeSetup => "the environment's setup output says why",
        }
    }
}

/// The setups that leave a run in the sandbox of the platform C-140's table names `platform`.
pub fn expected(platform: &str) -> &'static [By] {
    match platform {
        "claude-code-web" => &[By::ClaudeSetup, By::SessionStart],
        "cursor-cloud" => &[By::CursorBuild],
        "antigravity-remote" => &[By::AntigravitySetup, By::SessionStart],
        _ => &[],
    }
}

/// What one setup did, the last time it ran here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// The repository's root, when it ran in one.
    pub root: Option<PathBuf>,
    /// HEAD and its tree then.
    pub head: Option<String>,
    pub tree: Option<String>,
    /// Each step it ran, in order, with its outcome.
    pub steps: Vec<(Step, Outcome)>,
    /// \[C-168\] What `ready` said, for a session-start whose evaluation answered in time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    /// When its steps ended, in milliseconds since the epoch, by this machine's clock.
    pub at: i64,
}

impl Run {
    /// A run in `root`, at `commit` (HEAD and its tree), that ended now.
    pub fn now(
        root: Option<PathBuf>,
        commit: Option<(String, String)>,
        steps: Vec<(Step, Outcome)>,
    ) -> Run {
        let (head, tree) = commit.unzip();
        Run {
            root,
            head,
            tree,
            steps,
            summary: None,
            at: now_ms(),
        }
    }

    /// \[ADR 0165\] Whether a session-start's run stands for another start in `root` at `head`
    /// (with `tree`) at `now` (ms): the same commit, no step left running, and at most
    /// [`STAMP_MINUTES`] old.
    pub(crate) fn stands_for(&self, root: &Path, head: &str, tree: &str, now: i64) -> bool {
        self.root.as_deref() == Some(root)
            && self.head.as_deref() == Some(head)
            && self.tree.as_deref() == Some(tree)
            && !self
                .steps
                .iter()
                .any(|(_, outcome)| *outcome == Outcome::StillRunning)
            && now >= self.at
            && now - self.at <= (STAMP_MINUTES * 60 * 1000) as i64
    }
}

/// Why a run no longer says what this sandbox has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    /// It ran in another repository.
    AnotherRepository,
    /// It ran on another commit than HEAD: what it fetched was for that one.
    AnotherCommit,
    /// It ran at least 24 hours ago: what it fetched is no longer read (C-144).
    Old,
    /// It is dated over a minute after this machine's clock, which went back.
    Ahead,
}

impl Stale {
    pub fn word(self) -> &'static str {
        match self {
            Stale::AnotherRepository => "another-repository",
            Stale::AnotherCommit => "another-commit",
            Stale::Old => "older-than-24h",
            Stale::Ahead => "ahead-of-this-clock",
        }
    }
}

/// How a setup stands here, as [`seen`] decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen<'a> {
    /// No run: it never ran here, or it ran with a hushrun that couldn't record it.
    Never,
    Current(&'a Run),
    Stale(&'a Run, Stale),
}

/// The one function that decides how `run` stands for a sandbox in `root` at `head`, at `now`
/// (ms, this machine's clock), when it is read.
pub fn seen<'a>(
    run: Option<&'a Run>,
    root: Option<&Path>,
    head: Option<&str>,
    now: i64,
) -> Seen<'a> {
    let Some(run) = run else {
        return Seen::Never;
    };
    let fetched_for = crate::outbox::FETCHED_MS;
    let stale = if root.is_some() && run.root.as_deref() != root {
        Some(Stale::AnotherRepository)
    } else if head.is_some() && run.head.as_deref() != head {
        Some(Stale::AnotherCommit)
    } else if run.at > now + 60_000 {
        Some(Stale::Ahead)
    } else if now - run.at >= fetched_for {
        Some(Stale::Old)
    } else {
        None
    };
    match stale {
        Some(why) => Seen::Stale(run, why),
        None => Seen::Current(run),
    }
}

/// Every run the file holds that this hushrun knows; none when there is no file. A file that
/// doesn't read is an error, which says why.
pub fn read(cache: &Path) -> Result<BTreeMap<By, Run>, String> {
    let path = cache.join(FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(err.to_string()),
    };
    let record: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if record["schema"] != SCHEMA {
        return Err(format!("its schema isn't {SCHEMA}"));
    }
    let mut runs = BTreeMap::new();
    for (word, value) in record["runs"].as_object().into_iter().flatten() {
        // A setup a newer hushrun knows stays in the file, and isn't one of these.
        let Some(by) = By::of_word(word) else {
            continue;
        };
        let run = serde_json::from_value(value.clone())
            .map_err(|e| format!("its run of {word} doesn't read: {e}"))?;
        runs.insert(by, run);
    }
    Ok(runs)
}

/// Puts `run` in the file as `by`'s, in place of the one there, and keeps every other run, a setup
/// it doesn't know included: holding the lock, through a temporary file and a rename.
pub fn write(cache: &Path, by: By, run: &Run) -> io::Result<()> {
    write_if(cache, by, run, |_| true).map(|_| ())
}

/// Puts `run` in place of `by`'s run only while that is still the same run, ended at the same
/// moment for the same commit: a run's second write, such as session-start adding what `ready`
/// said, never puts it back over a newer run another setup wrote since. Whether it wrote.
pub fn update(cache: &Path, by: By, run: &Run) -> io::Result<bool> {
    write_if(cache, by, run, |found| {
        found.is_some_and(|found| {
            found.get("at").and_then(serde_json::Value::as_i64) == Some(run.at)
                && found.get("head") == Some(&serde_json::json!(run.head))
        })
    })
}

/// The one writer: under the lock, `by`'s run becomes `run` when `wanted` says so of the run the
/// file holds for it now, and every other run stays.
fn write_if(
    cache: &Path,
    by: By,
    run: &Run,
    wanted: impl FnOnce(Option<&serde_json::Value>) -> bool,
) -> io::Result<bool> {
    std::fs::create_dir_all(cache)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache.join(LOCK))?;
    lock.lock()?;
    let path = cache.join(FILE);
    let mut runs = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter(|record| record["schema"] == SCHEMA)
        .and_then(|record| record["runs"].as_object().cloned())
        .unwrap_or_default();
    if !wanted(runs.get(by.word())) {
        return Ok(false);
    }
    runs.insert(by.word().to_string(), serde_json::to_value(run)?);
    let record = serde_json::json!({"schema": SCHEMA, "runs": runs});
    let temp = crate::outbox::temp_in(cache, "setup");
    let written = (|| -> io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&record)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.map(|()| true)
}

/// HEAD and its tree, in `root`.
pub fn commit(root: &Path) -> Option<(String, String)> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD", "HEAD^{tree}"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut lines = text.lines();
    Some((lines.next()?.to_string(), lines.next()?.to_string()))
}

/// Now, in milliseconds since the epoch, by this machine's clock.
pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// A step and the exit code it ended with, as `hushrun hook record` takes it: `build-pull=0`.
pub fn parse_step(text: &str) -> Result<(Step, i32), String> {
    let (word, code) = text
        .split_once('=')
        .ok_or_else(|| format!("`{text}` isn't STEP=CODE, such as build-pull=0"))?;
    let step = crate::cmd::session_start::STEPS
        .iter()
        .copied()
        .find(|step| step.word() == word)
        .ok_or_else(|| {
            format!(
                "`{word}` isn't a step: build-pull, packages-pull or fetch, as `hushrun hook record` takes them"
            )
        })?;
    let code = code
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("`{code}` isn't an exit code, in `{text}`"))?;
    Ok((step, code))
}

/// `hushrun hook record BY STEP=CODE...` (C-170): what a setup script ran here, each step by the
/// exit code it ended with, recorded as `BY`'s run for HEAD now.
pub fn record(global: &GlobalOpts, args: &RecordArgs) -> CmdResult {
    let mut steps: Vec<(Step, Outcome)> = Vec::new();
    for &(step, code) in &args.steps {
        if steps.iter().any(|(seen, _)| *seen == step) {
            return Err(Failure::usage(anyhow!(
                "{} is listed twice: each step goes once",
                step.word()
            )));
        }
        steps.push((step, Outcome::of_exit(Some(code))));
    }
    let Some(cache) = crate::context::cache_dir() else {
        return Err(Failure::from(anyhow!(
            "hushrun has no cache directory here (HUSHRUN_CACHE_DIR is empty), so nothing is recorded"
        )));
    };
    let root = crate::cmd::login::repository_root(global);
    let commit = root.as_deref().and_then(commit);
    let run = Run::now(root, commit, steps);
    write(&cache, args.by, &run).map_err(|e| {
        Failure::from(anyhow!(
            "can't record {}'s run in {}: {e}",
            args.by.word(),
            cache.join(FILE).display()
        ))
    })?;
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(at: i64) -> Run {
        Run {
            root: Some(PathBuf::from("/repo")),
            head: Some("h".into()),
            tree: Some("t".into()),
            steps: vec![
                (Step::BuildPull, Outcome::Done),
                (Step::Fetch, Outcome::NotPublished),
            ],
            summary: None,
            at,
        }
    }

    const HOUR: i64 = 60 * 60 * 1000;

    // covers: C-170
    #[test]
    fn whether_a_run_is_stale_is_decided_when_it_is_read() {
        let root = Some(Path::new("/repo"));
        let r = run(1_000 * HOUR);
        assert_eq!(seen(None, root, Some("h"), 0), Seen::Never);
        assert_eq!(
            seen(Some(&r), root, Some("h"), 1_000 * HOUR + 1),
            Seen::Current(&r)
        );
        assert_eq!(
            seen(Some(&r), root, Some("h"), 1_000 * HOUR + 24 * HOUR - 1),
            Seen::Current(&r)
        );
        // The same run, read a day later.
        assert_eq!(
            seen(Some(&r), root, Some("h"), 1_000 * HOUR + 24 * HOUR),
            Seen::Stale(&r, Stale::Old)
        );
        assert_eq!(
            seen(Some(&r), root, Some("other"), 1_000 * HOUR),
            Seen::Stale(&r, Stale::AnotherCommit)
        );
        assert_eq!(
            seen(Some(&r), Some(Path::new("/x")), Some("h"), 1_000 * HOUR),
            Seen::Stale(&r, Stale::AnotherRepository)
        );
        assert_eq!(
            seen(Some(&r), root, Some("h"), 1_000 * HOUR - 2 * 60_000),
            Seen::Stale(&r, Stale::Ahead)
        );
    }

    // covers: C-168, C-170
    #[test]
    fn a_session_starts_run_stands_for_the_same_commit_for_ten_minutes() {
        let root = Path::new("/repo");
        let s = run(1_000_000);
        let minute = 60_000;
        assert!(s.stands_for(root, "h", "t", 1_000_000));
        assert!(s.stands_for(root, "h", "t", 1_000_000 + 10 * minute));
        assert!(!s.stands_for(root, "h", "t", 1_000_000 + 10 * minute + 1));
        assert!(
            !s.stands_for(root, "h", "t", 999_999),
            "a clock that went back"
        );
        assert!(!s.stands_for(root, "other", "t", 1_000_000));
        assert!(!s.stands_for(root, "h", "other", 1_000_000));
        assert!(!s.stands_for(Path::new("/elsewhere"), "h", "t", 1_000_000));
        let mut running = run(1_000_000);
        running.steps[1].1 = Outcome::StillRunning;
        assert!(!running.stands_for(root, "h", "t", 1_000_000));
    }

    // covers: C-170
    #[test]
    fn one_setups_run_replaces_its_own_and_keeps_the_others() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read(dir.path()), Ok(BTreeMap::new()));
        let first = run(1);
        write(dir.path(), By::CursorBuild, &first).expect("write");
        let mut session = run(2);
        session.steps[0].1 = Outcome::Failed(Some(1));
        write(dir.path(), By::SessionStart, &session).expect("write");
        let runs = read(dir.path()).expect("read");
        assert_eq!(runs.get(&By::CursorBuild), Some(&first));
        assert_eq!(runs.get(&By::SessionStart), Some(&session));
        // A newer run of the same setup takes its place.
        let second = run(3);
        write(dir.path(), By::CursorBuild, &second).expect("write");
        assert_eq!(read(dir.path()).expect("read")[&By::CursorBuild], second);
        // A setup a newer hushrun knows stays as it was.
        let path = dir.path().join(FILE);
        let mut record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        record["runs"]["devin-setup"] = serde_json::json!({"anything": true});
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        write(dir.path(), By::SessionStart, &session).expect("write");
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(record["runs"]["devin-setup"]["anything"], true);
        assert_eq!(read(dir.path()).expect("read").len(), 2);
        // No temporary file is left, and a file that doesn't read says so.
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        std::fs::write(&path, "{").unwrap();
        assert!(read(dir.path()).is_err());
        // A write over a file that doesn't read starts it again.
        write(dir.path(), By::CursorBuild, &first).expect("write");
        assert_eq!(read(dir.path()).expect("read").len(), 1);
    }

    // covers: C-168, C-170
    #[test]
    fn a_runs_second_write_never_puts_it_back_over_a_newer_one() {
        // A session-start records its run, lets its lock go, and adds what `ready` said once that
        // answers. A start on another commit may record its own run in between.
        let dir = tempfile::tempdir().expect("tempdir");
        let mut first = run(1);
        write(dir.path(), By::SessionStart, &first).expect("write");
        let mut newer = run(2);
        newer.head = Some("h2".into());
        write(dir.path(), By::SessionStart, &newer).expect("write");
        first.summary = Some(Summary::default());
        assert!(!update(dir.path(), By::SessionStart, &first).expect("update"));
        assert_eq!(read(dir.path()).expect("read")[&By::SessionStart], newer);
        // While the record still holds the same run, it is updated.
        newer.summary = Some(Summary::default());
        assert!(update(dir.path(), By::SessionStart, &newer).expect("update"));
        assert_eq!(read(dir.path()).expect("read")[&By::SessionStart], newer);
        // With no run there, nothing is written either.
        assert!(!update(dir.path(), By::CursorBuild, &first).expect("update"));
        assert!(
            !read(dir.path())
                .expect("read")
                .contains_key(&By::CursorBuild)
        );
    }

    // covers: C-170
    #[test]
    fn writers_at_once_lose_no_run() {
        let dir = tempfile::tempdir().expect("tempdir");
        let threads: Vec<_> = [By::SessionStart, By::CursorBuild, By::AntigravitySetup]
            .into_iter()
            .map(|by| {
                let cache = dir.path().to_path_buf();
                std::thread::spawn(move || {
                    for at in 0..20 {
                        write(&cache, by, &run(at)).expect("write");
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("join");
        }
        assert_eq!(read(dir.path()).expect("read").len(), 3);
    }

    /// Antigravity's setup script, run by `sh` with `hushrun`, `sudo` and `curl` faked first on
    /// `PATH` and the system's own tools after them: what hushrun was asked, a line each, and the
    /// script's exit code.
    #[cfg(unix)]
    fn run_antigravity_setup(pulls: &str) -> (String, i32) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let log = dir.path().join("log");
        let fake = |name: &str, body: &str| {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake(
            "hushrun",
            &format!(
                "echo \"hushrun $*\" >> \"$LOG\"\ncase \"$1 $2\" in \"build pull\"|\"packages pull\") exit {pulls};; esac\nexit 0"
            ),
        );
        // Never the machine's own sudo, or the installer.
        fake("sudo", "exit 1");
        fake("curl", "exit 1");
        let script = dir.path().join("setup.sh");
        std::fs::write(
            &script,
            include_str!("../../../recipes/agent-clouds/antigravity-env-setup.sh"),
        )
        .unwrap();
        let status = Command::new("/bin/sh")
            .arg(&script)
            .current_dir(&home)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", &home)
            .env("LOG", &log)
            .status()
            .unwrap();
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        (said, status.code().unwrap_or(-1))
    }

    // covers: C-170
    #[cfg(unix)]
    #[test]
    fn antigravitys_setup_script_records_what_each_step_did_last() {
        for (pulls, outcome) in [("0", "0"), ("12", "12"), ("1", "1")] {
            let (said, code) = run_antigravity_setup(pulls);
            assert_eq!(code, 0, "{said}");
            assert_eq!(
                said.lines().last(),
                Some(
                    format!(
                        "hushrun hook record antigravity-setup build-pull={outcome} packages-pull={outcome} fetch=0"
                    )
                    .as_str()
                ),
                "{said}"
            );
        }
    }

    /// Claude Code on the web's setup script, run by `bash` in an empty folder with `hushrun` and
    /// `curl` faked first on `PATH`: what hushrun was asked, a line each, and the exit code.
    #[cfg(unix)]
    fn run_claude_setup(pulls: &str, lockfile: bool) -> (String, i32) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        // A repository of its own, as a session's checkout is: else the script looks for one
        // under /home/user, and on a machine that has one (a cloud session's) it goes there.
        let init = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&work)
            .status()
            .unwrap();
        assert!(init.success());
        if lockfile {
            std::fs::write(work.join("package-lock.json"), "{}").unwrap();
        }
        let log = dir.path().join("log");
        let fake = |name: &str, body: &str| {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake(
            "hushrun",
            &format!(
                "echo \"hushrun $*\" >> \"$LOG\"\ncase \"$1 $2\" in \"build pull\"|\"packages pull\") exit {pulls};; esac\nexit 0"
            ),
        );
        // Never the installer.
        fake("curl", "echo curl >> \"$LOG\"; exit 1");
        let script = dir.path().join("setup.sh");
        std::fs::write(
            &script,
            include_str!("../../../recipes/agent-clouds/claude-code-setup.sh"),
        )
        .unwrap();
        let status = Command::new("bash")
            .arg(&script)
            .current_dir(&work)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", dir.path())
            .env("LOG", &log)
            .status()
            .unwrap();
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        (said, status.code().unwrap_or(-1))
    }

    // covers: C-178
    #[cfg(unix)]
    #[test]
    fn claudes_setup_script_pulls_installs_through_the_store_and_records_what_it_did() {
        for (pulls, lockfile) in [("0", true), ("12", false), ("1", true)] {
            let (said, code) = run_claude_setup(pulls, lockfile);
            assert_eq!(code, 0, "{said}");
            let lines: Vec<&str> = said.lines().collect();
            let mut expected = vec!["hushrun build pull", "hushrun packages pull"];
            if lockfile {
                expected.push("hushrun packages exec -- npm ci");
            }
            expected.push("hushrun fetch");
            let record = format!(
                "hushrun hook record claude-setup build-pull={pulls} packages-pull={pulls} fetch=0"
            );
            expected.push(&record);
            assert_eq!(lines, expected, "{said}");
        }
        // No token, and no variable a token would be in.
        let script = include_str!("../../../recipes/agent-clouds/claude-code-setup.sh");
        for never in ["HUSHRUN_TOKEN=", "HUSHRUN_AGENT=", "Bearer", "hru_", "hra_"] {
            assert!(!script.contains(never), "{never}");
        }
        assert!(script.trim_end().ends_with("exit 0"), "{script}");
    }

    // covers: C-170, C-178
    #[test]
    fn a_step_is_written_by_its_word_and_the_code_it_ended_with() {
        assert_eq!(parse_step("build-pull=0"), Ok((Step::BuildPull, 0)));
        assert_eq!(parse_step("packages-pull=12"), Ok((Step::PackagesPull, 12)));
        assert_eq!(parse_step("fetch=1"), Ok((Step::Fetch, 1)));
        for bad in ["fetch", "install=0", "fetch=", "fetch=x", "=0"] {
            assert!(parse_step(bad).is_err(), "{bad}");
        }
        assert_eq!(By::of_word("cursor-build"), Some(By::CursorBuild));
        // Each setup reads back by the word it is written with.
        for by in By::ALL {
            assert_eq!(By::of_word(by.word()), Some(by));
            assert_eq!(by.snapshot(), by == By::ClaudeSetup);
        }
        assert_eq!(
            expected("claude-code-web"),
            [By::ClaudeSetup, By::SessionStart]
        );
        assert_eq!(expected("cursor-cloud"), [By::CursorBuild]);
        assert_eq!(
            expected("antigravity-remote"),
            [By::AntigravitySetup, By::SessionStart]
        );
        assert!(expected("codex-cloud").is_empty());
    }
}
