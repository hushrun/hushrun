//! \[ADR 0171\] This machine's own passes (C-171): a pass this machine recorded on a server skips
//! the same key again without asking, for a short while after the server last had nothing newer
//! to say of it.
//!
//! One file a key and server, `<cache dir>/passes/<key>-<server>.json`, holds the pass and its one
//! state, moved by [`decide`] and nowhere else:
//!
//! | From | To | When |
//! |---|---|---|
//! | none, any | `trusted` | the server took this machine's pass of the key (2xx) |
//! | `trusted` | `trusted`, checked again | a lookup's answer for the key is a pass |
//! | `trusted` | `contested` | a lookup's answer is a fail, or no result, or says the repository's CI reuses only CI's results, or says watch mode is on; or this machine recorded a fail of the key |
//! | `contested` | `contested` | anything but a new pass of this machine's |
//!
//! Whether a `trusted` entry skips is judged when it is read, by [`judge`]: only within
//! [`window`] of `checked_at`, the last time the server was asked or took the pass, by this
//! machine's clock; past it the run asks, as it did before there were entries. Nothing is frozen
//! when the entry is written.
//!
//! \[ADR 0210\] Watch mode: while the newest lookup answered for a repository at a server said
//! watch mode is on (`"watch": true`), no entry of that repository skips, however trusted
//! ([`own`]). A pass recorded while watched is still this machine's own, and skips once a lookup
//! says watch mode is off. What the lookups said is one file a server,
//! `<cache dir>/passes/watch-<server>.json`, moved by [`heard`] and nowhere else: each
//! repository's newest answer, kept only while one said watch, and never replaced by an answer
//! to an older request.
//!
//! An entry is written whole, through a temporary file and a rename, holding `passes.lock`; a
//! writer that asked the server about a key reads the entry again under the lock and changes it
//! only if it was recorded before the request was sent ([`observed`]), so a refresh that comes
//! back late never undoes a newer run. An entry answers only the credential that recorded it, the same kind and
//! whose, as the outbox sends an entry only as who wrote it (C-143). Never in CI.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use hushrun_core::digest::Digest;

use crate::results::{RunResult, Verdict};

/// The schema of an entry.
pub const SCHEMA: &str = "hushrun.own-pass/v1";

/// How long after the server was last asked, or took the pass, an entry skips without asking:
/// 10 minutes. `HUSHRUN_OWN_PASS_SECONDS` sets another, 3,600 at most; 0 turns it off.
pub const WINDOW_MS: i64 = 10 * 60 * 1000;

/// The most `HUSHRUN_OWN_PASS_SECONDS` sets: an hour.
pub const MOST_WINDOW_MS: i64 = 60 * 60 * 1000;

/// The variable that sets the window, in seconds.
pub const WINDOW_VARIABLE: &str = "HUSHRUN_OWN_PASS_SECONDS";

/// How long an entry stays once nothing reads it as trusted any more: 7 days after it was
/// recorded.
const KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// How far ahead of this machine's clock a time in an entry may be before the entry is taken as
/// written by another clock, and asks.
const SKEW_MS: i64 = 60 * 1000;

/// The window from `value`, what [`WINDOW_VARIABLE`] holds: a whole number of seconds, an hour
/// at most. Anything else is the default, and says nothing: a run that asks costs a request.
pub fn window_of(value: Option<&str>) -> i64 {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(text) => match text.parse::<i64>() {
            Ok(seconds) if seconds >= 0 => seconds.saturating_mul(1000).min(MOST_WINDOW_MS),
            _ => WINDOW_MS,
        },
        None => WINDOW_MS,
    }
}

/// The window of this process: [`WINDOW_VARIABLE`], else [`WINDOW_MS`].
pub fn window() -> i64 {
    window_of(hushrun_ci::var(WINDOW_VARIABLE).ok().as_deref())
}

/// An entry's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The server took the pass, and has said nothing against it since.
    Trusted,
    /// The server said something else of the key since: the run asks.
    Contested,
}

/// What a lookup's answer says of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Said {
    /// The verdict of the newest result it answered, if it answered one.
    pub newest: Option<Verdict>,
    /// It answered from CI's results only (`ciOnly`).
    pub ci_only: bool,
    /// \[ADR 0210\] Watch mode is on for the repository (`watch`): nothing is reused.
    pub watch: bool,
}

/// What happened to a key, as far as an entry goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The server took this machine's pass of the key.
    Recorded,
    /// A lookup's answer for the key.
    Said(Said),
    /// This machine recorded a fail of the key.
    FailedHere,
}

/// The one function that moves an entry's state. `None` for `state` is no entry.
pub fn decide(state: Option<State>, event: Event) -> Option<State> {
    match (state, event) {
        (_, Event::Recorded) => Some(State::Trusted),
        (None, _) => None,
        (Some(State::Contested), _) => Some(State::Contested),
        (Some(State::Trusted), Event::FailedHere) => Some(State::Contested),
        (Some(State::Trusted), Event::Said(said)) => {
            if !said.ci_only && !said.watch && said.newest == Some(Verdict::Pass) {
                Some(State::Trusted)
            } else {
                Some(State::Contested)
            }
        }
    }
}

/// Whether an entry in `state`, last checked at `checked_at`, skips its key at `now` without
/// asking, with a window of `window` milliseconds: judged when read, never when written.
pub fn judge(state: State, checked_at: i64, now: i64, window: i64) -> bool {
    state == State::Trusted && now - checked_at < window && checked_at <= now + SKEW_MS
}

/// One entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub schema: String,
    pub state: State,
    /// The run key, hex.
    pub key: String,
    /// The SHA-256 of the pass's body, hex: with `recorded_at`, which pass this entry is.
    pub id: String,
    /// The server's org URL the pass was recorded at.
    pub base: String,
    /// Who recorded it, as the outbox names a credential (C-143). Only the same reads it.
    pub credential: String,
    /// The pass, as it was recorded.
    pub result: RunResult,
    /// When the server took it, in milliseconds since the epoch, by this machine's clock.
    pub recorded_at: i64,
    /// When the request was sent whose answer last left the entry `trusted`: the record itself,
    /// or a lookup.
    pub checked_at: i64,
    /// Why it is contested, in a few words, for a person who reads the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contested_by: Option<String>,
}

/// `<cache dir>/passes`.
pub fn directory() -> Option<PathBuf> {
    crate::context::cache_dir().map(|cache| cache.join("passes"))
}

fn stem(key: &str, base: &str) -> String {
    format!("{key}-{}", &Digest::of(base.as_bytes()).hex()[..16])
}

fn path_of(dir: &Path, key: &str, base: &str) -> PathBuf {
    dir.join(format!("{}.json", stem(key, base)))
}

/// Holds `passes.lock` in `dir` while it lives.
struct Lock(#[allow(dead_code)] std::fs::File);

impl Lock {
    fn take(dir: &Path) -> io::Result<Lock> {
        std::fs::create_dir_all(dir)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("passes.lock"))?;
        if let Err(err) = file.lock() {
            tracing::debug!("can't lock this machine's passes: {err}");
        }
        Ok(Lock(file))
    }
}

/// The entry of `key` for `base`, when one reads and is the one its name says.
pub fn read(dir: &Path, key: &str, base: &str) -> Option<Entry> {
    let bytes = std::fs::read(path_of(dir, key, base)).ok()?;
    serde_json::from_slice::<Entry>(&bytes)
        .ok()
        .filter(|entry| entry.schema == SCHEMA && entry.key == key && entry.base == base)
}

/// Writes `entry` whole. The caller holds the lock.
fn write(dir: &Path, entry: &Entry) -> io::Result<()> {
    let temp = crate::outbox::temp_in(dir, &entry.key);
    let written = (|| -> io::Result<()> {
        let mut file = crate::credentials::create_private(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(entry)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&temp, path_of(dir, &entry.key, &entry.base))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The server at `base` took `result`, this machine's result of `key`, in answer to a request
/// sent at `sent_at` with `credential`: a pass is the key's entry from now on, `trusted`; a fail
/// contests the entry there is.
pub fn recorded(
    dir: &Path,
    key: &Digest,
    base: &str,
    credential: &str,
    result: &RunResult,
    sent_at: i64,
) -> io::Result<()> {
    match result.result {
        Verdict::Pass => {}
        Verdict::Fail => return failed_here(dir, key, base),
        Verdict::Skip => return Ok(()),
    }
    let id = Digest::of(&serde_json::to_vec(result)?).hex();
    let _lock = Lock::take(dir)?;
    let existing = read(dir, &key.hex(), base);
    // The same pass taken again, as a flush that sends an entry twice has it, changes nothing: a
    // record is no lookup, and says nothing new of what came after the pass.
    if let Some(existing) = &existing
        && existing.id == id
        && existing.credential == credential
    {
        return Ok(());
    }
    let Some(state) = decide(existing.map(|entry| entry.state), Event::Recorded) else {
        return Ok(());
    };
    write(
        dir,
        &Entry {
            schema: SCHEMA.to_string(),
            state,
            key: key.hex(),
            id,
            base: base.to_string(),
            credential: credential.to_string(),
            result: result.clone(),
            recorded_at: sent_at,
            checked_at: sent_at,
            contested_by: None,
        },
    )
}

/// This machine recorded a fail of `key` at `base`: the entry there is, if any, is contested.
fn failed_here(dir: &Path, key: &Digest, base: &str) -> io::Result<()> {
    if read(dir, &key.hex(), base).is_none() {
        return Ok(());
    }
    let _lock = Lock::take(dir)?;
    let Some(mut entry) = read(dir, &key.hex(), base) else {
        return Ok(());
    };
    let Some(state) = decide(Some(entry.state), Event::FailedHere) else {
        return Ok(());
    };
    if state != entry.state {
        entry.state = state;
        entry.contested_by = Some("this machine recorded a fail of it".to_string());
        write(dir, &entry)?;
    }
    Ok(())
}

/// A lookup of `key` at `base`, sent at `asked_at`, was answered `said`. The entry is read
/// again with the lock held, and moves only if it was recorded before the request was sent: an
/// answer that comes back after a newer run of this machine's says nothing of that run's pass,
/// and changes nothing.
pub fn observed(dir: &Path, key: &Digest, base: &str, said: Said, asked_at: i64) -> io::Result<()> {
    // Most keys have no entry: nothing to lock for.
    if read(dir, &key.hex(), base).is_none() {
        return Ok(());
    }
    let _lock = Lock::take(dir)?;
    let Some(mut entry) = read(dir, &key.hex(), base) else {
        return Ok(());
    };
    if entry.recorded_at > asked_at {
        return Ok(());
    }
    let Some(state) = decide(Some(entry.state), Event::Said(said)) else {
        return Ok(());
    };
    match state {
        // Never back in time: two lookups may be answered out of order.
        State::Trusted if entry.state == State::Trusted => {
            if asked_at <= entry.checked_at {
                return Ok(());
            }
            entry.checked_at = asked_at;
        }
        State::Contested if entry.state == State::Trusted => {
            entry.state = State::Contested;
            entry.contested_by = Some(
                if said.watch {
                    "watch mode is on for the repository"
                } else if said.ci_only {
                    "the repository's CI reuses only CI's results"
                } else if said.newest == Some(Verdict::Fail) {
                    "the server's newest result of it is a fail"
                } else {
                    "the server has no result of it"
                }
                .to_string(),
            );
        }
        _ => return Ok(()),
    }
    write(dir, &entry)
}

/// The pass of `key` this machine recorded at `base` with `credential`, when it skips the key
/// now without asking ([`judge`]), and the entry it is in: \[ADR 0210\] never while the newest
/// lookup answered for its repository there, or for none named, said watch mode is on
/// ([`watched`]).
pub fn own(
    dir: &Path,
    key: &Digest,
    base: &str,
    credential: &str,
    now: i64,
    window: i64,
) -> Option<Entry> {
    let entry = read(dir, &key.hex(), base)?;
    (entry.credential == credential
        && entry.result.result == Verdict::Pass
        && judge(entry.state, entry.checked_at, now, window)
        && !watched(dir, base, entry.result.repository.as_deref())
        && !watched(dir, base, None))
    .then_some(entry)
}

/// \[ADR 0210\] The schema of the file of what lookups at a server said of watch mode.
pub const WATCH_SCHEMA: &str = "hushrun.own-pass-watch/v1";

/// \[ADR 0210\] What lookups at a server said of watch mode: each repository's newest answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Watch {
    schema: String,
    base: String,
    /// By repository, as a result names it; `""` for a lookup that named none.
    repositories: std::collections::BTreeMap<String, Heard>,
}

/// \[ADR 0210\] One repository's newest answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Heard {
    /// It said watch mode is on.
    watching: bool,
    /// When its request was sent, in milliseconds since the epoch, by this machine's clock.
    asked_at: i64,
}

fn watch_path(dir: &Path, base: &str) -> PathBuf {
    dir.join(format!(
        "watch-{}.json",
        &Digest::of(base.as_bytes()).hex()[..16]
    ))
}

fn read_watch(dir: &Path, base: &str) -> Option<Watch> {
    let bytes = std::fs::read(watch_path(dir, base)).ok()?;
    serde_json::from_slice::<Watch>(&bytes)
        .ok()
        .filter(|watch| watch.schema == WATCH_SCHEMA && watch.base == base)
}

/// \[ADR 0210\] Whether the newest lookup answered for `repository` at `base` said watch mode
/// is on.
pub fn watched(dir: &Path, base: &str, repository: Option<&str>) -> bool {
    read_watch(dir, base).is_some_and(|watch| {
        watch
            .repositories
            .get(repository.unwrap_or_default())
            .is_some_and(|heard| heard.watching)
    })
}

/// \[ADR 0210\] The one function that moves what is kept of a repository's watch mode: the
/// answer to a request sent at `asked_at` that said `watching`, over what is kept, `kept`. The
/// newest request wins, whatever order the answers came in; an answer that says watch mode is off,
/// of a repository nothing is kept of, keeps nothing.
fn hear(kept: Option<Heard>, watching: bool, asked_at: i64) -> Option<Heard> {
    match kept {
        Some(kept) if kept.asked_at >= asked_at => Some(kept),
        None if !watching => None,
        _ => Some(Heard { watching, asked_at }),
    }
}

/// \[ADR 0210\] A lookup at `base` for `repository`, sent at `asked_at`, said whether watch
/// mode is on: kept, under the lock, through [`hear`]. A server that never says it writes
/// nothing.
pub fn heard(
    dir: &Path,
    base: &str,
    repository: Option<&str>,
    watching: bool,
    asked_at: i64,
) -> io::Result<()> {
    let repository = repository.unwrap_or_default();
    // Most servers never say watch: nothing to lock for.
    if !watching
        && read_watch(dir, base).is_none_or(|watch| !watch.repositories.contains_key(repository))
    {
        return Ok(());
    }
    let _lock = Lock::take(dir)?;
    let mut watch = read_watch(dir, base).unwrap_or_else(|| Watch {
        schema: WATCH_SCHEMA.to_string(),
        base: base.to_string(),
        repositories: Default::default(),
    });
    let kept = watch.repositories.get(repository).copied();
    let next = hear(kept, watching, asked_at);
    if next == kept {
        return Ok(());
    }
    match next {
        Some(next) => {
            watch.repositories.insert(repository.to_string(), next);
        }
        None => {
            watch.repositories.remove(repository);
        }
    }
    let path = watch_path(dir, base);
    let temp = crate::outbox::temp_in(dir, "watch");
    let written = (|| -> io::Result<()> {
        let mut file = crate::credentials::create_private(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&watch)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Removes the entries recorded 7 days ago or more, which no window reaches, and temporary files
/// a writer that stopped left a day ago. A flush calls it: never a run on its way to COMMAND.
pub fn prune(dir: &Path, now: i64) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let Ok(_lock) = Lock::take(dir) else {
        return;
    };
    for e in read_dir.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".tmp") {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() >= 24 * 60 * 60);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
            continue;
        }
        // \[ADR 0210\] What lookups said of watch mode is no entry: it stays.
        if !name.ends_with(".json") || name.starts_with("watch-") {
            continue;
        }
        let stale = std::fs::read(e.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Entry>(&bytes).ok())
            .is_none_or(|entry| now - entry.recorded_at >= KEPT_MS);
        if stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://a/o/acme";
    const WHO: &str = "your login: a@x";

    fn result(verdict: &str, started: &str) -> RunResult {
        serde_json::from_value(serde_json::json!({
            "schema": "hushrun.run-result/v0",
            "check": "unit",
            "result": verdict,
            "exitCode": if verdict == "pass" { 0 } else { 1 },
            "command": ["true"],
            "cwd": "",
            "scope": "default",
            "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            "startedAt": started,
            "durationMs": 10,
            "provider": "local",
            "tool": "hushrun 0.23.0",
        }))
        .unwrap()
    }

    fn pass() -> RunResult {
        result("pass", "2026-12-01T10:00:00.000Z")
    }

    const PASSED: Said = Said {
        newest: Some(Verdict::Pass),
        ci_only: false,
        watch: false,
    };
    const FAILED: Said = Said {
        newest: Some(Verdict::Fail),
        ci_only: false,
        watch: false,
    };

    // covers: C-171
    #[test]
    fn one_function_moves_every_state() {
        use Event as E;
        use State as S;
        let none = Said {
            newest: None,
            ci_only: false,
            watch: false,
        };
        let ci_only = Said {
            newest: Some(Verdict::Pass),
            ci_only: true,
            watch: false,
        };
        // \[ADR 0210\] Watch mode: a pass in the answer, as a server that sent `wouldReuse` in its
        // `result` would, still contests.
        let watch = Said {
            newest: Some(Verdict::Pass),
            ci_only: false,
            watch: true,
        };
        // Only this machine's own pass makes an entry, or trusts one again.
        for state in [None, Some(S::Trusted), Some(S::Contested)] {
            assert_eq!(decide(state, E::Recorded), Some(S::Trusted));
        }
        for event in [E::Said(PASSED), E::Said(FAILED), E::FailedHere] {
            assert_eq!(decide(None, event), None);
            assert_eq!(decide(Some(S::Contested), event), Some(S::Contested));
        }
        assert_eq!(decide(Some(S::Trusted), E::Said(PASSED)), Some(S::Trusted));
        for said in [FAILED, none, ci_only, watch] {
            assert_eq!(decide(Some(S::Trusted), E::Said(said)), Some(S::Contested));
        }
        assert_eq!(decide(Some(S::Trusted), E::FailedHere), Some(S::Contested));
    }

    // covers: C-171
    #[test]
    fn trust_is_judged_when_read_within_the_window() {
        let w = WINDOW_MS;
        assert!(judge(State::Trusted, 1_000, 1_000, w));
        assert!(judge(State::Trusted, 1_000, 1_000 + w - 1, w));
        assert!(!judge(State::Trusted, 1_000, 1_000 + w, w));
        assert!(!judge(State::Contested, 1_000, 1_000, w));
        // A window of 0 trusts nothing, and a time from another clock's future neither.
        assert!(!judge(State::Trusted, 1_000, 1_000, 0));
        assert!(!judge(State::Trusted, 1_000 + SKEW_MS + 1, 1_000, w));
        assert_eq!(window_of(None), WINDOW_MS);
        assert_eq!(window_of(Some("")), WINDOW_MS);
        assert_eq!(window_of(Some("0")), 0);
        assert_eq!(window_of(Some("90")), 90_000);
        assert_eq!(window_of(Some("86400")), MOST_WINDOW_MS);
        assert_eq!(window_of(Some("-5")), WINDOW_MS);
        assert_eq!(window_of(Some("soon")), WINDOW_MS);
    }

    // covers: C-171
    #[test]
    fn a_recorded_pass_skips_its_key_for_its_credential_until_the_window_ends() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        recorded(dir.path(), &key, BASE, WHO, &pass(), 1_000).unwrap();
        let own = |who: &str, now: i64| own(dir.path(), &key, BASE, who, now, WINDOW_MS);
        assert!(own(WHO, 2_000).is_some());
        assert!(own("your login: b@x", 2_000).is_none());
        assert!(own(WHO, 1_000 + WINDOW_MS).is_none());
        // Another server's, and another key's, are other entries.
        assert!(super::own(dir.path(), &key, "https://b/o/acme", WHO, 2_000, WINDOW_MS).is_none());
        let other = Digest::of(b"two");
        assert!(super::own(dir.path(), &other, BASE, WHO, 2_000, WINDOW_MS).is_none());
        // A skip is never an entry, and a fail makes none.
        let skip = result("skip", "2026-12-01T10:00:00.000Z");
        recorded(dir.path(), &other, BASE, WHO, &skip, 1_000).unwrap();
        recorded(
            dir.path(),
            &other,
            BASE,
            WHO,
            &result("fail", "2026-12-01T10:00:00.000Z"),
            1_000,
        )
        .unwrap();
        assert!(read(dir.path(), &other.hex(), BASE).is_none());
    }

    // covers: C-171
    #[test]
    fn a_lookups_answer_checks_the_entry_again_or_contests_it() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        recorded(dir.path(), &key, BASE, WHO, &pass(), 1_000).unwrap();
        // A pass, asked later: the window starts again from when it was asked.
        observed(dir.path(), &key, BASE, PASSED, 5_000).unwrap();
        let entry = read(dir.path(), &key.hex(), BASE).unwrap();
        assert_eq!((entry.state, entry.checked_at), (State::Trusted, 5_000));
        // An older answer that comes back late doesn't move it back.
        observed(dir.path(), &key, BASE, PASSED, 3_000).unwrap();
        assert_eq!(
            read(dir.path(), &key.hex(), BASE).unwrap().checked_at,
            5_000
        );
        // A fail contests it, and no later pass of a lookup's trusts it again.
        observed(dir.path(), &key, BASE, FAILED, 6_000).unwrap();
        let entry = read(dir.path(), &key.hex(), BASE).unwrap();
        assert_eq!(entry.state, State::Contested);
        assert!(entry.contested_by.unwrap().contains("fail"));
        observed(dir.path(), &key, BASE, PASSED, 7_000).unwrap();
        assert_eq!(
            read(dir.path(), &key.hex(), BASE).unwrap().state,
            State::Contested
        );
        assert!(own(dir.path(), &key, BASE, WHO, 7_001, WINDOW_MS).is_none());
        // This machine's next pass is a new entry, trusted.
        let next = result("pass", "2026-12-01T11:00:00.000Z");
        recorded(dir.path(), &key, BASE, WHO, &next, 8_000).unwrap();
        assert!(own(dir.path(), &key, BASE, WHO, 8_001, WINDOW_MS).is_some());
        // A fail of this machine's contests it too.
        recorded(
            dir.path(),
            &key,
            BASE,
            WHO,
            &result("fail", "2026-12-01T11:05:00.000Z"),
            9_000,
        )
        .unwrap();
        assert!(own(dir.path(), &key, BASE, WHO, 9_001, WINDOW_MS).is_none());
    }

    // covers: C-171
    #[test]
    fn an_answer_about_an_entry_that_was_replaced_meanwhile_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        recorded(dir.path(), &key, BASE, WHO, &pass(), 1_000).unwrap();
        // The refresh asked at 2,000; before its answer, a fail, came back, this machine ran
        // the check again and recorded a newer pass.
        let next = result("pass", "2026-12-01T11:00:00.000Z");
        recorded(dir.path(), &key, BASE, WHO, &next, 3_000).unwrap();
        observed(dir.path(), &key, BASE, FAILED, 2_000).unwrap();
        let entry = read(dir.path(), &key.hex(), BASE).unwrap();
        assert_eq!((entry.state, entry.recorded_at), (State::Trusted, 3_000));
        // The same pass taken twice, as a flush may send it, is one entry, its window unmoved.
        recorded(dir.path(), &key, BASE, WHO, &next, 9_000).unwrap();
        assert_eq!(
            read(dir.path(), &key.hex(), BASE).unwrap().checked_at,
            3_000
        );
    }

    // covers: C-171
    #[test]
    fn an_entry_goes_a_week_after_it_was_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        recorded(dir.path(), &key, BASE, WHO, &pass(), 1_000).unwrap();
        std::fs::write(dir.path().join("other.json"), b"{").unwrap();
        prune(dir.path(), 1_000 + KEPT_MS - 1);
        assert!(read(dir.path(), &key.hex(), BASE).is_some());
        assert!(!dir.path().join("other.json").exists());
        prune(dir.path(), 1_000 + KEPT_MS);
        assert!(read(dir.path(), &key.hex(), BASE).is_none());
    }

    // covers: C-210
    #[test]
    fn the_newest_answer_about_watch_mode_wins() {
        let on = |at| Heard {
            watching: true,
            asked_at: at,
        };
        let off = |at| Heard {
            watching: false,
            asked_at: at,
        };
        // Nothing kept: watch mode on is kept, off keeps nothing.
        assert_eq!(hear(None, true, 5), Some(on(5)));
        assert_eq!(hear(None, false, 5), None);
        // A newer answer replaces what is kept, either way.
        assert_eq!(hear(Some(on(5)), false, 6), Some(off(6)));
        assert_eq!(hear(Some(off(6)), true, 7), Some(on(7)));
        // An answer to an older request, come back late, changes nothing.
        assert_eq!(hear(Some(on(7)), false, 6), Some(on(7)));
        assert_eq!(hear(Some(off(7)), true, 7), Some(off(7)));
    }

    // covers: C-210
    #[test]
    fn no_own_pass_skips_while_its_repository_is_watched() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        let mut mine = pass();
        mine.repository = Some("github.com/acme/app".into());
        // Watch mode was on when this machine recorded its pass: it is still its own...
        heard(dir.path(), BASE, Some("github.com/acme/app"), true, 500).unwrap();
        recorded(dir.path(), &key, BASE, WHO, &mine, 1_000).unwrap();
        let entry = read(dir.path(), &key.hex(), BASE).unwrap();
        assert_eq!(entry.state, State::Trusted);
        // ...but it skips nothing while the newest answer for its repository says watch.
        assert!(own(dir.path(), &key, BASE, WHO, 2_000, WINDOW_MS).is_none());
        // Another repository, or another server, isn't watched.
        assert!(!watched(dir.path(), BASE, Some("github.com/acme/other")));
        assert!(!watched(
            dir.path(),
            "https://b/o/acme",
            Some("github.com/acme/app")
        ));
        // An older answer that says it's off changes nothing; a newer one lets it skip.
        heard(dir.path(), BASE, Some("github.com/acme/app"), false, 400).unwrap();
        assert!(own(dir.path(), &key, BASE, WHO, 2_000, WINDOW_MS).is_none());
        heard(dir.path(), BASE, Some("github.com/acme/app"), false, 1_500).unwrap();
        assert!(own(dir.path(), &key, BASE, WHO, 2_000, WINDOW_MS).is_some());
        // A flush's prune keeps what was heard.
        heard(dir.path(), BASE, Some("github.com/acme/app"), true, 1_600).unwrap();
        prune(dir.path(), 1_000 + KEPT_MS);
        assert!(watched(dir.path(), BASE, Some("github.com/acme/app")));
        // A server that never says watch writes nothing.
        let quiet = tempfile::tempdir().unwrap();
        heard(quiet.path(), BASE, None, false, 1).unwrap();
        assert_eq!(std::fs::read_dir(quiet.path()).unwrap().count(), 0);
    }
}
