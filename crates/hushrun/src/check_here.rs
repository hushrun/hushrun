//! \[ADR 0175\] What this machine remembers of a check (C-175): how its last runs here ended, on
//! which code, and how long each took. A fail never skips, and a mark is per key, so without this
//! nothing could tell a check that has never passed on this machine from one that failed once.
//!
//! One file a check, `<cache dir>/checks/<id>.json` (`hushrun.check-here/v1`), the id over what
//! names the check but its code, as `durations/<id>` had it: the check's name, directory, scope,
//! repository and command, and its last [`MOST_RUNS`] runs here, `{key, tree, verdict, at,
//! durationMs}`. A run adds its own after COMMAND exits, pass or fail, holding `checks.lock` from
//! reading the file to the rename of the new one, written whole through a temporary file: two
//! runs at once keep both, and a crash leaves the old file or the new one.
//!
//! Nothing here is a verdict. How a check stands here is [`standing`]'s, decided when it is read,
//! from the runs of the last 30 days and what a lookup says of the code elsewhere; `hushrun run`,
//! `ready`, `doctor` and `why` all ask it. Runs older than 30 days are left out when read, and
//! dropped when the file is written again; a file nobody wrote for 30 days is swept. Never in CI:
//! nothing is written, and a failure here never stops CI, or anyone else, from skipping.

use std::collections::BTreeSet;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use hushrun_core::digest::Digest;

use crate::cmd::setup::docs;
use crate::results::{RunResult, Verdict};

/// The schema of a record.
pub const SCHEMA: &str = "hushrun.check-here/v1";

/// How many runs a record keeps: the newest.
pub const MOST_RUNS: usize = 20;

/// How long a run counts: 30 days after it ended here, by this machine's clock.
pub const KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// A temporary file a writer that stopped left goes after a day.
const TEMP_KEPT_MS: u128 = 24 * 60 * 60 * 1000;

/// The least number of fails, and of versions of the code they were on, that say a check has
/// never passed here, when none of its runs here passed.
pub const NEVER_FAILS: usize = 3;
pub const NEVER_KEYS: usize = 2;

/// What names a check but its code: what a record is the record of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub check: String,
    pub cwd: String,
    pub scope: String,
    pub repository: Option<String>,
    /// As a result keeps it: with every word that holds a secret redacted (C-10).
    pub command: Vec<String>,
}

impl Name {
    /// The name of `result`'s check.
    pub fn of(result: &RunResult) -> Name {
        Name {
            check: result.check.to_string(),
            cwd: result.cwd.clone(),
            scope: result.scope.to_string(),
            repository: result.repository.clone(),
            command: result.command.clone(),
        }
    }

    /// The record's id: the first 32 hex digits of the SHA-256 of the name's parts, as
    /// `durations/<id>` was named (C-174).
    pub fn id(&self) -> String {
        let name = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.check,
            self.cwd,
            self.scope,
            self.repository.as_deref().unwrap_or_default(),
            self.command.join("\0")
        );
        Digest::of(name.as_bytes()).hex()[..32].to_string()
    }

    fn is(&self, record: &Record) -> bool {
        record.check == self.check
            && record.cwd == self.cwd
            && record.scope == self.scope
            && record.repository == self.repository
            && record.command == self.command
    }
}

/// One run of the check here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// The run key, hex.
    pub key: String,
    /// The git tree the run's files were, in the worktree the one `git write-tree` made: what
    /// `hushrun why` compares the files now with. None outside git and under `--digest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// `pass` or `fail`.
    pub verdict: Verdict,
    /// When it ended, in milliseconds since the epoch, by this machine's clock.
    pub at: i64,
    pub duration_ms: u64,
}

/// A check's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub schema: String,
    pub check: String,
    pub cwd: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub command: Vec<String>,
    /// Oldest first.
    pub runs: Vec<Run>,
}

impl Record {
    fn new(name: &Name) -> Record {
        Record {
            schema: SCHEMA.to_string(),
            check: name.check.clone(),
            cwd: name.cwd.clone(),
            scope: name.scope.clone(),
            repository: name.repository.clone(),
            command: name.command.clone(),
            runs: Vec::new(),
        }
    }

    /// What names the check.
    pub fn name(&self) -> Name {
        Name {
            check: self.check.clone(),
            cwd: self.cwd.clone(),
            scope: self.scope.clone(),
            repository: self.repository.clone(),
            command: self.command.clone(),
        }
    }

    /// The runs that count at `now`, oldest first: those of the last 30 days.
    pub fn kept(&self, now: i64) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(move |run| counts(run, now))
    }

    /// The newest run that counts at `now`.
    pub fn newest(&self, now: i64) -> Option<&Run> {
        self.kept(now).last()
    }

    /// The newest pass that counts at `now`.
    pub fn last_pass(&self, now: i64) -> Option<&Run> {
        self.kept(now)
            .filter(|run| run.verdict == Verdict::Pass)
            .last()
    }
}

fn counts(run: &Run, now: i64) -> bool {
    now.saturating_sub(run.at) < KEPT_MS
}

/// Who holds a pass of a key a lookup found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Ci,
    AnotherMachine,
}

impl By {
    /// Who recorded `pass`, a lookup's answer: CI, or a machine (C-14).
    pub fn of(pass: &RunResult) -> By {
        match pass.provider {
            hushrun_core::run::Provider::Local => By::AnotherMachine,
            _ => By::Ci,
        }
    }
}

/// What a lookup said of the code elsewhere: a pass of `key`, by CI or a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    pub key: String,
    pub by: By,
}

/// How a check stands on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Here {
    /// Nothing, or too little, to say.
    Unknown,
    /// It passed here, and never failed.
    Passes,
    /// It failed here `fails` times on `keys` versions of the code, the first at `since`, and
    /// never passed.
    NeverPassed {
        fails: usize,
        keys: usize,
        since: i64,
    },
    /// It failed here on `key`, last at `at`, which passed elsewhere and never here.
    FailsHereOnly { key: String, at: i64, by: By },
    /// It passed and failed here.
    Mixed,
}

/// \[ADR 0175\] The one function that says how a check stands here (C-175), from its `record`,
/// what a lookup found of the code `elsewhere`, and `now`, the reader's clock. Evaluated whenever
/// it is read, never kept:
///
/// - a fail here of the key a lookup found a pass of elsewhere, with no pass of it here, is
///   [`Here::FailsHereOnly`];
/// - at least [`NEVER_FAILS`] fails over at least [`NEVER_KEYS`] keys, and no pass, is
///   [`Here::NeverPassed`];
/// - passes alone are [`Here::Passes`], passes and fails [`Here::Mixed`], and anything else,
///   no record or one that doesn't read included, [`Here::Unknown`].
///
/// Only the runs of the last 30 days count.
pub fn standing(record: Option<&Record>, elsewhere: Option<&Elsewhere>, now: i64) -> Here {
    let Some(record) = record else {
        return Here::Unknown;
    };
    let runs: Vec<&Run> = record.kept(now).collect();
    if let Some(elsewhere) = elsewhere {
        let of_key = || runs.iter().filter(|run| run.key == elsewhere.key);
        let passed_here = of_key().any(|run| run.verdict == Verdict::Pass);
        let failed_at = of_key()
            .filter(|run| run.verdict == Verdict::Fail)
            .map(|run| run.at)
            .max();
        if let (false, Some(at)) = (passed_here, failed_at) {
            return Here::FailsHereOnly {
                key: elsewhere.key.clone(),
                at,
                by: elsewhere.by,
            };
        }
    }
    let passes = runs.iter().filter(|r| r.verdict == Verdict::Pass).count();
    let fails: Vec<&&Run> = runs.iter().filter(|r| r.verdict == Verdict::Fail).collect();
    let keys: BTreeSet<&str> = fails.iter().map(|run| run.key.as_str()).collect();
    match (passes, fails.len()) {
        (0, n) if n >= NEVER_FAILS && keys.len() >= NEVER_KEYS => Here::NeverPassed {
            fails: n,
            keys: keys.len(),
            since: fails.iter().map(|run| run.at).min().unwrap_or(now),
        },
        (0, _) => Here::Unknown,
        (_, 0) => Here::Passes,
        _ => Here::Mixed,
    }
}

/// \[C-175\] What the run that added `run` to the record says at the end of its last line: that
/// the check has never passed here, once for each key, the first time a fail of that key finds it
/// so. `before` is the record as the run found it, `after` as it left it. Nothing but a fail says
/// it.
pub fn run_note(before: Option<&Record>, after: &Record, run: &Run, now: i64) -> Option<String> {
    if run.verdict != Verdict::Fail {
        return None;
    }
    let Here::NeverPassed { fails, keys, .. } = standing(Some(after), None, now) else {
        return None;
    };
    let told = before.is_some_and(|before| {
        matches!(standing(Some(before), None, now), Here::NeverPassed { .. })
            && before
                .kept(now)
                .any(|old| old.key == run.key && old.verdict == Verdict::Fail)
    });
    (!told).then(|| {
        format!(
            "; {} has failed here {fails} times on {keys} versions of the code and never passed here",
            after.check
        )
    })
}

/// \[C-175\] `hushrun ready`'s note for a check that `here`, as [`standing`] says, fails here only,
/// at `now`.
pub fn ready_note(check: &str, here: &Here, now: i64) -> Option<String> {
    let Here::FailsHereOnly { at, by, .. } = here else {
        return None;
    };
    let when = crate::cmd::wrap::ago(now - at);
    Some(match by {
        By::Ci => format!(
            "{check} passes in CI and failed here on the same files ({when}): this machine differs from CI; hushrun doctor says what it knows"
        ),
        By::AnotherMachine => format!(
            "{check} passed on another machine and failed here on the same files ({when}): this machine differs from that one; hushrun doctor says what it knows"
        ),
    })
}

/// \[C-175\] `hushrun doctor`'s `checks` line for a check that `here` never passed.
pub fn doctor_line(check: &str, here: &Here) -> Option<String> {
    let Here::NeverPassed { fails, since, .. } = here else {
        return None;
    };
    let date = hushrun_core::time::Time::from_millis(*since)
        .map(|time| time.to_string().chars().take(10).collect::<String>())
        .unwrap_or_default();
    Some(format!(
        "{check}: never passed on this machine ({fails} runs since {date})"
    ))
}

/// `<cache dir>/checks`.
pub fn directory() -> Option<PathBuf> {
    crate::context::cache_dir().map(|cache| cache.join("checks"))
}

fn path_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Holds `checks.lock` in `dir` while it lives.
struct Lock(#[allow(dead_code)] std::fs::File);

impl Lock {
    fn take(dir: &Path) -> io::Result<Lock> {
        std::fs::create_dir_all(dir)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("checks.lock"))?;
        file.lock()?;
        Ok(Lock(file))
    }
}

/// The record of `name` in `dir`, when one reads and is that check's. One that doesn't read, a
/// file cut short included, is none: the check stands [`Here::Unknown`].
pub fn read(dir: &Path, name: &Name) -> Option<Record> {
    read_path(&path_of(dir, &name.id())).filter(|record| name.is(record))
}

fn read_path(path: &Path) -> Option<Record> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice::<Record>(&bytes)
        .ok()
        .filter(|record| record.schema == SCHEMA)
}

/// Every record in `dir` that reads, of `repository`'s checks: what `hushrun doctor` and `hushrun
/// why NAME` look through.
pub fn all(dir: &Path, repository: Option<&str>) -> Vec<Record> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut records: Vec<Record> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let record = read_path(&path)?;
            // The file of its own name, and no other.
            let id = path.file_stem()?.to_str()?;
            (record.name().id() == id).then_some(record)
        })
        .filter(|record| record.repository.as_deref() == repository)
        .collect();
    records.sort_by(|a, b| (&a.check, &a.command).cmp(&(&b.check, &b.command)));
    records
}

/// \[ADR 0175\] Adds `run` to the record of `name` in `dir`, at `now`: read, changed and written
/// whole while `checks.lock` is held, so that a run at the same time keeps its own too. Runs older
/// than 30 days go, and the newest [`MOST_RUNS`] stay. The record as it was, if any, and as it is.
pub fn keep(dir: &Path, name: &Name, run: Run, now: i64) -> io::Result<(Option<Record>, Record)> {
    let _lock = Lock::take(dir)?;
    let before = read(dir, name);
    let mut after = before.clone().unwrap_or_else(|| Record::new(name));
    after.runs.retain(|old| counts(old, now));
    after.runs.push(run);
    let extra = after.runs.len().saturating_sub(MOST_RUNS);
    after.runs.drain(..extra);
    write(dir, &name.id(), &after)?;
    Ok((before, after))
}

/// Writes `record` whole, as `<id>.json`. The caller holds the lock.
fn write(dir: &Path, id: &str, record: &impl Serialize) -> io::Result<()> {
    let temp = crate::outbox::temp_in(dir, id);
    let written = (|| -> io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(record)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&temp, path_of(dir, id))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Removes the records nobody wrote for 30 days, whose runs all count no more, and temporary
/// files a writer that stopped left a day ago. A run calls it once COMMAND is over.
pub fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .map_or(0, |age| age.as_millis());
        let gone = if name.starts_with('.') {
            age > TEMP_KEPT_MS
        } else {
            name.ends_with(".json") && age > KEPT_MS as u128
        };
        if gone && let Err(err) = std::fs::remove_file(&path) {
            tracing::debug!("{}: not swept: {err}", path.display());
        }
    }
}

/// \[ADR 0175\] How long the check of `like` took when it last ran here, within 30 days of `now`,
/// as its record says (C-174).
pub fn known_duration(like: &RunResult, now: i64) -> Option<u64> {
    let record = read(&directory()?, &Name::of(like))?;
    record.newest(now).map(|run| run.duration_ms)
}

/// \[ADR 0194\] The schema of what a server said of how long a repository's checks take (C-194).
pub const TOLD_SCHEMA: &str = "hushrun.check-times/v1";

/// \[ADR 0194\] What a server said of how long each of a repository's checks takes, by the
/// check's name: `<cache dir>/checks/told-<id>.json`, the id over the server's URL and the
/// repository. Nothing in it is a verdict: [`told_duration`] reads a figure only within 30 days of
/// when it was said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub schema: String,
    pub base: String,
    pub repository: String,
    pub checks: std::collections::BTreeMap<String, Said>,
}

/// \[ADR 0194\] One check's time, as a server said it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Said {
    /// Milliseconds.
    pub duration_ms: u64,
    /// When the server said it, in milliseconds since the epoch, by this machine's clock.
    pub at: i64,
}

/// How often a figure the server says again is written again, to keep `at` fresh.
const TOLD_AGAIN_MS: i64 = 24 * 60 * 60 * 1000;

fn told_id(base: &str, repository: &str) -> String {
    let id = Digest::of(format!("{base}\n{}", repository.to_ascii_lowercase()).as_bytes()).hex();
    format!("told-{}", &id[..32])
}

fn read_told(path: &Path, base: &str, repository: &str) -> Option<Told> {
    let told: Told = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (told.schema == TOLD_SCHEMA
        && told.base == base
        && told.repository.eq_ignore_ascii_case(repository))
    .then_some(told)
}

/// \[ADR 0194\] Keeps what `base` said at `now` of how long checks of `repository` take, each
/// `(check, milliseconds)` (C-194): read, changed and written whole while `checks.lock` is held. A
/// figure is written when it is new or differs, or when the one kept is a day old; the file isn't
/// written when nothing changes.
pub fn tell(
    dir: &Path,
    base: &str,
    repository: &str,
    figures: &[(String, u64)],
    now: i64,
) -> io::Result<()> {
    if figures.is_empty() {
        return Ok(());
    }
    let _lock = Lock::take(dir)?;
    let id = told_id(base, repository);
    let path = path_of(dir, &id);
    let mut told = read_told(&path, base, repository).unwrap_or_else(|| Told {
        schema: TOLD_SCHEMA.to_string(),
        base: base.to_string(),
        repository: repository.to_string(),
        checks: Default::default(),
    });
    let mut changed = false;
    for (check, duration_ms) in figures {
        let stale = |said: &Said| {
            said.duration_ms != *duration_ms || now.saturating_sub(said.at) >= TOLD_AGAIN_MS
        };
        if told.checks.get(check).is_none_or(stale) {
            told.checks.insert(
                check.clone(),
                Said {
                    duration_ms: *duration_ms,
                    at: now,
                },
            );
            changed = true;
        }
    }
    told.checks
        .retain(|_, said| now.saturating_sub(said.at) < KEPT_MS);
    if !changed {
        return Ok(());
    }
    write(dir, &id, &told)
}

/// \[ADR 0194\] How long `base` last said `check` of `repository` takes, when it said so within 30
/// days of `now` (C-194).
pub fn told_duration(
    dir: &Path,
    base: &str,
    repository: &str,
    check: &str,
    now: i64,
) -> Option<u64> {
    let told = read_told(&path_of(dir, &told_id(base, repository)), base, repository)?;
    let said = told.checks.get(check)?;
    (now.saturating_sub(said.at) < KEPT_MS).then_some(said.duration_ms)
}

/// \[ADR 0201\] The schema of what this machine heard from a server, whatever the repository
/// (C-201).
pub const HEARD_SCHEMA: &str = "hushrun.server-heard/v1";

/// \[ADR 0201\] What this machine last heard from a server: how long a new process's first
/// request took to be answered here, and whether a lookup's answer said the org shares build
/// blocks. `<cache dir>/checks/heard-<id>.json`, the id over the server's URL. No verdict: each
/// figure is read only within its time ([`ANSWER_KEPT_MS`], [`KEPT_MS`]), decided when it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    pub schema: String,
    pub base: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<AnswerHeard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<SharingHeard>,
}

/// \[ADR 0201\] How long a new process's first request to the server took to be answered here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerHeard {
    /// Milliseconds, from when the request was sent until its answer was read.
    pub ms: u64,
    /// When, in milliseconds since the epoch, by this machine's clock.
    pub at: i64,
}

/// \[ADR 0201\] Whether a lookup's answer carried `Hushrun-Build: on`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharingHeard {
    pub on: bool,
    /// When, in milliseconds since the epoch, by this machine's clock.
    pub at: i64,
}

/// \[ADR 0201\] How long an answer's time counts: a day. A machine's network changes (a laptop
/// moves, a sandbox is new), and a sandbox lives hours.
pub const ANSWER_KEPT_MS: i64 = 24 * 60 * 60 * 1000;

/// \[ADR 0201\] How often an answer's time that hardly changed is written again: an hour.
const ANSWER_AGAIN_MS: i64 = 60 * 60 * 1000;

fn heard_id(base: &str) -> String {
    let id = Digest::of(base.as_bytes()).hex();
    format!("heard-{}", &id[..32])
}

fn read_heard(path: &Path, base: &str) -> Option<Heard> {
    let heard: Heard = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (heard.schema == HEARD_SCHEMA && heard.base == base).then_some(heard)
}

/// \[ADR 0201\] Keeps what `base` was heard to do at `now` (C-201): `answer_ms`, how long a new
/// process's first request to it took to be answered, and `sharing`, whether a lookup's answer
/// said the org shares. Read, changed and written whole while `checks.lock` is held, and only
/// when something changed: an answer's time a quarter or more away from the one kept, or the kept
/// one an hour old; a sharing word that differs, or the kept one a day old.
pub fn hear(
    dir: &Path,
    base: &str,
    answer_ms: Option<u64>,
    sharing: Option<bool>,
    now: i64,
) -> io::Result<()> {
    if answer_ms.is_none() && sharing.is_none() {
        return Ok(());
    }
    let _lock = Lock::take(dir)?;
    let id = heard_id(base);
    let path = path_of(dir, &id);
    let mut heard = read_heard(&path, base).unwrap_or_else(|| Heard {
        schema: HEARD_SCHEMA.to_string(),
        base: base.to_string(),
        answer: None,
        sharing: None,
    });
    let mut changed = false;
    if let Some(ms) = answer_ms {
        let again = heard.answer.as_ref().is_none_or(|kept| {
            let (new, old) = (u128::from(ms), u128::from(kept.ms));
            new * 4 >= old * 5
                || new * 4 <= old * 3
                || now.saturating_sub(kept.at) >= ANSWER_AGAIN_MS
        });
        if again {
            heard.answer = Some(AnswerHeard { ms, at: now });
            changed = true;
        }
    }
    if let Some(on) = sharing {
        let again = heard
            .sharing
            .as_ref()
            .is_none_or(|kept| kept.on != on || now.saturating_sub(kept.at) >= TOLD_AGAIN_MS);
        if again {
            heard.sharing = Some(SharingHeard { on, at: now });
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    write(dir, &id, &heard)
}

/// \[ADR 0201\] How long a new process's first request to `base` last took to be answered here,
/// when that was within a day of `now` (C-201).
pub fn answer_here(dir: &Path, base: &str, now: i64) -> Option<u64> {
    let answer = read_heard(&path_of(dir, &heard_id(base)), base)?.answer?;
    (now.saturating_sub(answer.at) < ANSWER_KEPT_MS).then_some(answer.ms)
}

/// \[ADR 0201\] Whether `base`'s last lookup answer said the org shares build blocks, when it
/// said so within 30 days of `now` (C-201).
pub fn sharing_heard(dir: &Path, base: &str, now: i64) -> Option<bool> {
    let sharing = read_heard(&path_of(dir, &heard_id(base)), base)?.sharing?;
    (now.saturating_sub(sharing.at) < KEPT_MS).then_some(sharing.on)
}

/// \[ADR 0176\] The files that differ between the git trees `old` and `new` in the repository at
/// `root`, from one `git diff-tree`: `None` when git can't say, as when `old` was pruned.
pub fn changed(root: &Path, old: &str, new: &str) -> Option<Vec<String>> {
    if old == new {
        return Some(Vec::new());
    }
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-only",
            old,
            new,
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(
        out.stdout
            .split(|b| *b == 0)
            .filter(|path| !path.is_empty())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect(),
    )
}

/// \[ADR 0176\] Whether every one of `changed`, the files of a check's scope that changed, is
/// documentation, as `hushrun init` leaves it out, and nothing hushrun can read says the check's
/// `command` reads them: it reads the documentation, as init decides it for its scopes, or a word
/// of it names one of them. The documentation and its readers are `cmd/setup/docs.rs`'s, the one
/// answer init, the run, `hushrun why` and `hushrun ready` take; `root` is the repository's.
pub fn only_documentation(command: &[String], changed: &[String], root: &Path) -> bool {
    !changed.is_empty() && changed.iter().all(|path| docs::documentation(path)) && {
        let reads = docs::reads_documentation(&command.join(" "), root) != docs::Prose::No;
        !reads && !names_one(command, changed)
    }
}

/// Whether a word of `command` names one of `files`, by its path or its name.
fn names_one(command: &[String], files: &[String]) -> bool {
    command.iter().any(|word| {
        files.iter().any(|file| {
            word.contains(file.as_str())
                || file
                    .rsplit('/')
                    .next()
                    .is_some_and(|base| word.contains(base))
        })
    })
}

/// Which of the check's sentences a [`why_line`] says: the run that happened, or the one that
/// would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tense {
    Ran,
    Runs,
}

/// \[ADR 0176\] Why `check`, whose command is `command`, ran or runs, as `hushrun why NAME` and
/// `hushrun ready` say it, from what changed since its last pass here `ago`: `changed`, the files
/// in its scope from one `git diff-tree`, or `None` when that can't be told, which says less.
/// `root` is the repository's, for [`only_documentation`].
pub fn why_line(
    check: &str,
    tense: Tense,
    command: &[String],
    changed: Option<&[String]>,
    ago: &str,
    root: &Path,
) -> String {
    let verb = match tense {
        Tense::Ran => "ran",
        Tense::Runs => "runs",
    };
    let Some(changed) = changed else {
        return format!("{check} {verb}: its files changed since it last passed here, {ago}");
    };
    if changed.is_empty() {
        return format!(
            "{check} {verb}: none of its files changed since it last passed here, {ago}: what else its key holds did, its command, its rule or what its scope declares outside the repository"
        );
    }
    let mut line = match changed.len() {
        1..=3 => format!(
            "{check} {verb}: only {} changed since it last passed here",
            listed(changed)
        ),
        n => format!(
            "{check} {verb}: {n} of its files changed since it last passed here, {} among them",
            listed(&changed[..3])
        ),
    };
    if only_documentation(command, changed, root) {
        let it = if changed.len() == 1 { "it" } else { "them" };
        let would = match tense {
            Tense::Ran => "would have skipped this run",
            Tense::Runs => "would skip it",
        };
        line.push_str(&format!(
            ". Nothing hushrun can read says {check} reads {it}; a scope that leaves {it} out {would}: hushrun init leaves documentation out"
        ));
    }
    line
}

/// `a`, `a and b`, `a, b and c`.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests;
