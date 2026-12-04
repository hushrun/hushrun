//! \[ADR 0142\] The results outbox (C-143): a result a server couldn't be reached to record waits in
//! `<cache dir>/outbox/<key>-<server>.json` until a later run, `hushrun ready` or `hushrun flush` reaches it,
//! and while the server is out of reach, lookups read it, so a check this machine passed skips.
//!
//! Each entry has one state, decided by [`decide`] and nowhere else:
//!
//! | From | To | When |
//! |---|---|---|
//! | none | `pending` | a result's request didn't reach its server, or a skip is left for a flush |
//! | none | `ran` | \[ADR 0173\] a run ended, and left the check that its files didn't change, and its record, for after it |
//! | `ran` | `pending` | the files are still the ones the run started on |
//! | `ran` | `dropped` | they aren't, or can't be read: the result is for no code |
//! | `ran` | `expired` | 7 days passed |
//! | `pending` | `sent` | the server took it (2xx) |
//! | `pending` | `refused` | the server refused it for good (4xx but 408 and 429) |
//! | `pending` | `expired` | 7 days passed, by this machine's clock when read |
//!
//! `sent`, `refused` and `expired` stay as they are. An entry is written whole, through a
//! temporary file and a rename, and every read-change-write holds `outbox.lock`, so two runs at
//! once never lose an entry. One flush runs at a time, holding `flush.lock`; it takes
//! `outbox.lock` only to settle an entry, never across a request, and settles one only if it is
//! still the entry it sent, so a run that keeps a result never waits for a flush, and a flush
//! that can't take its lock leaves the work to the one that has it. A newer result of the same key replaces an entry still pending: the server
//! answers the newest anyway. Sending again is safe: the entry's `id` is its body's SHA-256, and
//! the server keeps one result of a key per body.
//!
//! Never in CI: a runner's cache is shared with no one, and whoever could write a cache CI restores
//! could have a job send what they wrote with its own credential (ADR 0067). An entry is sent only
//! to the server it was for, with the credential that wrote it: the same kind, and the same
//! account's or token's. A settled entry goes 7 days after it settled; a sent one answers lookups
//! for as long as a pending one would.

use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use hushrun_core::digest::Digest;

use crate::results::RunResult;

/// The schema of an entry.
pub const SCHEMA: &str = "hushrun.outbox/v1";

/// How long a pending entry waits before it is given up: 7 days.
pub const KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// An entry's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// \[ADR 0173\] A run ended with this result; nothing yet says its files stayed as they
    /// were while it ran.
    Ran,
    /// \[ADR 0173\] The files changed: the result is for neither version, and is never sent.
    Dropped,
    Pending,
    Sent,
    Refused,
    Expired,
}

/// What a try to send an entry found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The server took it.
    Accepted,
    /// The server refused it for good.
    Refused,
    /// It didn't reach the server, or the server failed (5xx, 408, 429).
    Unreachable,
    /// \[ADR 0173\] The files are the ones the run started on.
    Unchanged,
    /// \[ADR 0173\] The files aren't the ones the run started on, or can't be read.
    Changed,
}

/// The one function that decides an entry's state: what it was, when it was written, the time
/// now, and what a try to send it found, if one was made.
pub fn decide(state: State, created_at: i64, now: i64, outcome: Option<Outcome>) -> State {
    match (state, outcome) {
        (State::Ran, Some(Outcome::Unchanged)) => State::Pending,
        (State::Ran, Some(Outcome::Changed)) => State::Dropped,
        (State::Pending, Some(Outcome::Accepted)) => State::Sent,
        (State::Pending, Some(Outcome::Refused)) => State::Refused,
        (State::Ran | State::Pending, _) if now - created_at >= KEPT_MS => State::Expired,
        (state, _) => state,
    }
}

/// One entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub schema: String,
    pub state: State,
    /// The run key, hex.
    pub key: String,
    /// The SHA-256 of the result's body, hex: what makes sending it again the same result.
    pub id: String,
    /// The server's org URL it is for.
    pub base: String,
    /// Who wrote it: the credential's kind and whose it is (a login's email, else a digest of the
    /// token). Only the same sends it.
    pub credential: String,
    pub result: RunResult,
    /// When it was written, in milliseconds since the epoch.
    pub created_at: i64,
    #[serde(default)]
    pub attempts: u32,
    /// Why the last try didn't send it, in the server's words: never a credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// When it was sent, refused or given up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<i64>,
    /// \[ADR 0173\] Where the files of a `ran` entry are, to see whether they changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Files>,
    /// \[ADR 0173\] The run that left it ended before anything came of it: what came of it, a
    /// refusal or a drop, is still to tell, by the next run of its check.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untold: bool,
}

/// \[ADR 0173\] What a later process needs to digest the files a run started on again: where
/// hushrun ran, and what of its command line says which files and whose `hushrun.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// The directory hushrun ran in, absolute.
    pub dir: PathBuf,
    /// `--scope`, as given.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// `--config`, as given, from `dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<PathBuf>,
    /// `--config-ref`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_ref: Option<String>,
}

/// `<cache dir>/outbox`.
pub fn directory() -> Option<PathBuf> {
    crate::context::cache_dir().map(|cache| cache.join("outbox"))
}

/// Milliseconds since the epoch, now.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Holds `outbox.lock` in `dir` while it lives.
pub struct Lock(#[allow(dead_code)] std::fs::File);

impl Lock {
    /// Waits for the lock.
    pub fn take(dir: &Path) -> io::Result<Lock> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("outbox.lock"))?;
        if let Err(err) = file.lock() {
            tracing::debug!("can't lock the outbox: {err}");
        }
        Ok(Lock(file))
    }

    /// The lock, when nothing else holds it.
    pub fn try_take(dir: &Path) -> io::Result<Option<Lock>> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("outbox.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Lock(file))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(err)) => {
                tracing::debug!("can't lock the outbox: {err}");
                Ok(Some(Lock(file)))
            }
        }
    }
}

/// An entry's file name, without `.json`: its key and the first 16 hex digits of its server's
/// SHA-256, so one server's entry never replaces another's.
fn stem(key: &str, base: &str) -> String {
    format!("{key}-{}", &Digest::of(base.as_bytes()).hex()[..16])
}

fn path_of(dir: &Path, key: &str, base: &str) -> PathBuf {
    dir.join(format!("{}.json", stem(key, base)))
}

/// The entry in the file named `stem`, when it reads and is the one its name says.
fn read_stem(dir: &Path, name: &str) -> Option<Entry> {
    let bytes = std::fs::read(dir.join(format!("{name}.json"))).ok()?;
    serde_json::from_slice::<Entry>(&bytes)
        .ok()
        .filter(|entry| entry.schema == SCHEMA && stem(&entry.key, &entry.base) == name)
}

/// The entry of `key` for `base`, when there is one that reads.
pub fn read(dir: &Path, key: &str, base: &str) -> Option<Entry> {
    read_stem(dir, &stem(key, base))
}

/// A temporary file's name in `dir` no other writer, here or in another process, picks.
pub(crate) fn temp_in(dir: &Path, name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    dir.join(format!(".{name}-{}-{n}-{nanos}.tmp", std::process::id()))
}

/// Writes `entry` whole: a temporary file and a rename. The caller holds the lock.
pub fn write(dir: &Path, entry: &Entry) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temp = temp_in(dir, &entry.key);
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

/// Keeps `result` of `key` for `base`, pending, with the lock held: a newer result replaces an
/// older one still pending, and the same result (same body) is kept once. A skip never replaces
/// a pass or a fail. One still pending is the result the server has not taken yet (C-171). A
/// fail already sent, or a result refused, stays the entry it is (C-143), and keeping the skip
/// fails so the run records it itself.
pub fn keep(
    dir: &Path,
    key: &Digest,
    base: &str,
    credential: &str,
    result: &RunResult,
) -> io::Result<()> {
    keep_as(dir, key, base, credential, result, None, false)
}

/// \[ADR 0173\] Keeps `result`, with which a run just ended, for a flush to check and send
/// (C-173): `ran` with `files`, where they are, when they could have changed under the run;
/// `pending` without, as for a run of a revision. What comes of it is still to tell.
pub fn leave(
    dir: &Path,
    key: &Digest,
    base: &str,
    credential: &str,
    result: &RunResult,
    files: Option<Files>,
) -> io::Result<()> {
    keep_as(dir, key, base, credential, result, files, true)
}

fn keep_as(
    dir: &Path,
    key: &Digest,
    base: &str,
    credential: &str,
    result: &RunResult,
    files: Option<Files>,
    untold: bool,
) -> io::Result<()> {
    let body = serde_json::to_vec(result)?;
    let id = Digest::of(&body).hex();
    let _lock = Lock::take(dir)?;
    if let Some(existing) = read(dir, &key.hex(), base) {
        if existing.id == id
            && existing.credential == credential
            && existing.state == State::Pending
            && files.is_none()
        {
            return Ok(());
        }
        if existing.credential == credential
            && existing.result.result != crate::results::Verdict::Skip
            && result.result == crate::results::Verdict::Skip
        {
            if matches!(existing.state, State::Pending | State::Ran) {
                return Ok(());
            }
            if matches!(existing.state, State::Sent | State::Refused) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a pass or a fail of this key is already kept",
                ));
            }
        }
    }
    write(
        dir,
        &Entry {
            schema: SCHEMA.to_string(),
            state: if files.is_some() {
                State::Ran
            } else {
                State::Pending
            },
            key: key.hex(),
            id,
            base: base.to_string(),
            credential: credential.to_string(),
            result: result.clone(),
            created_at: now_ms(),
            attempts: 0,
            last_error: None,
            settled_at: None,
            files,
            untold,
        },
    )
}

/// \[ADR 0173\] What came of the results earlier runs of this check left (C-173) that nobody was
/// told: each entry `dropped` or `refused` and still `untold` that `mine` takes, marked told
/// under the lock, so that one run says it once.
pub fn tell(dir: &Path, mine: &dyn Fn(&Entry) -> bool) -> Vec<Entry> {
    let untold = |entry: &Entry| {
        entry.untold && matches!(entry.state, State::Dropped | State::Refused) && mine(entry)
    };
    // Most runs find nothing: no lock for that.
    if !entries(dir).iter().any(untold) {
        return Vec::new();
    }
    let Ok(_lock) = Lock::take(dir) else {
        return Vec::new();
    };
    let mut told = Vec::new();
    for mut entry in entries(dir) {
        if !untold(&entry) {
            continue;
        }
        entry.untold = false;
        if write(dir, &entry).is_ok() {
            told.push(entry);
        }
    }
    told
}

/// Every entry that reads, in no order.
pub fn entries(dir: &Path) -> Vec<Entry> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read_dir
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let name = name.strip_suffix(".json")?;
            (!name.starts_with('.'))
                .then(|| read_stem(dir, name))
                .flatten()
        })
        .collect()
}

/// \[C-143\] A pass or fail of `key` this machine kept for `base`, pending or sent, that counts by
/// `counts`: what a lookup answers while the server is out of reach. Never a skip: a skip
/// answers no lookup (C-10).
pub fn local(
    dir: &Path,
    key: &Digest,
    base: &str,
    counts: &dyn Fn(&RunResult) -> bool,
) -> Option<RunResult> {
    let entry = read(dir, &key.hex(), base)?;
    let now = now_ms();
    let state = decide(entry.state, entry.created_at, now, None);
    // A sent entry answers as long as a pending one would: then the server's answer is the one.
    let fresh = now - entry.created_at < KEPT_MS;
    (fresh
        && entry.result.result != crate::results::Verdict::Skip
        && matches!(state, State::Pending | State::Sent)
        && counts(&entry.result))
    .then_some(entry.result)
}

/// What a flush did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Flushed {
    pub sent: usize,
    pub refused: usize,
    pub expired: usize,
    pub pending: usize,
    /// \[ADR 0173\] Results of runs whose files changed, which are never sent.
    pub dropped: usize,
}

/// Holds `flush.lock` in `dir` while it lives: one flush at a time. It is another lock than
/// [`Lock`], which a flush takes only to write an entry, so a run that keeps a result never
/// waits for a flush's requests.
pub struct Flushing(#[allow(dead_code)] std::fs::File);

impl Flushing {
    /// The lock, when no other flush holds it; with `wait`, once the flush that holds it is
    /// done, for that long at most.
    pub fn take(dir: &Path, wait: Option<std::time::Duration>) -> io::Result<Option<Flushing>> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("flush.lock"))?;
        let until = wait.map(|wait| std::time::Instant::now() + wait);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(Flushing(file))),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if until.is_none_or(|until| std::time::Instant::now() >= until) {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(std::fs::TryLockError::Error(err)) => {
                    tracing::debug!("can't lock the outbox's flush: {err}");
                    return Ok(Some(Flushing(file)));
                }
            }
        }
    }
}

/// What a try to send an entry found, and why it didn't go, in the server's words.
pub type Tried = (Outcome, Option<String>);

/// How a flush goes about it.
pub struct Sender<'a> {
    /// Whether pending skips go too: a run that is about to decide leaves them (C-171).
    pub skips: bool,
    /// How long to wait for a flush under way before leaving it to that flush: `hushrun ready`
    /// and `hushrun flush` wait, since what they say next depends on it; a run never does.
    pub wait: Option<std::time::Duration>,
    /// \[ADR 0173\] Whether the files of a `ran` entry are still the ones its run started on:
    /// [`Outcome::Unchanged`] or [`Outcome::Changed`].
    pub check: &'a mut dyn FnMut(&Entry) -> Outcome,
    /// Sends one entry, and says what the try found.
    pub send: &'a mut dyn FnMut(&Entry) -> Tried,
    /// Sends several skips in one request, and says what the server made of each, in order:
    /// `None` for each the request didn't settle, such as where the server has no such request,
    /// which then goes alone.
    pub send_skips: &'a mut dyn FnMut(&[Entry]) -> Vec<Option<Tried>>,
}

/// Settles `seen` by [`decide`] with what a try to send it found, holding the lock only for
/// this: the entry is read again, and changed only if it is still the one that was sent (the
/// same body, state and time), so a newer result kept meanwhile stays as it is. The state before
/// and after; `None` when the entry is another by now.
fn settle(
    dir: &Path,
    seen: &Entry,
    tried: Option<(Outcome, Option<String>)>,
    now: i64,
) -> io::Result<Option<(State, State)>> {
    let _lock = Lock::take(dir)?;
    let Some(mut entry) = read(dir, &seen.key, &seen.base).filter(|entry| {
        entry.id == seen.id && entry.state == seen.state && entry.created_at == seen.created_at
    }) else {
        return Ok(None);
    };
    let before = entry.state;
    let outcome = tried.as_ref().map(|(outcome, _)| *outcome);
    let state = decide(before, entry.created_at, now, outcome);
    if let Some((found, why)) = tried {
        if !matches!(found, Outcome::Unchanged | Outcome::Changed) {
            entry.attempts += 1;
        }
        entry.last_error = why;
    }
    if state != before {
        entry.state = state;
        entry.settled_at = Some(now);
    }
    // A skip the server took answers nothing more, and a pass it took is this machine's own
    // from then on (C-171), which a lookup out of reach reads: neither stays here. A fail does,
    // to answer one.
    if state == State::Sent && entry.result.result != crate::results::Verdict::Fail {
        std::fs::remove_file(path_of(dir, &entry.key, &entry.base))?;
    } else if outcome.is_some() || state != before {
        write(dir, &entry)?;
    }
    Ok(Some((before, state)))
}

/// Sends the entries pending for `base` with `credential`, each with `send`, which says what the
/// try found; settles each by [`decide`]. Entries for another server or credential stay as they
/// are. `None` when another flush holds the lock.
pub fn flush(
    dir: &Path,
    base: &str,
    credential: &str,
    send: &mut dyn FnMut(&Entry) -> (Outcome, Option<String>),
) -> io::Result<Option<Flushed>> {
    flush_with(
        dir,
        base,
        credential,
        Sender {
            skips: true,
            wait: None,
            check: &mut |_| Outcome::Changed,
            send,
            send_skips: &mut |skips| vec![None; skips.len()],
        },
    )
}

/// As [`flush`], as `sender` says: one flush at a time (`flush.lock`), each entry settled under
/// `outbox.lock` and never held across a request. Pending skips go last, in one request when the
/// server takes one.
pub fn flush_with(
    dir: &Path,
    base: &str,
    credential: &str,
    sender: Sender<'_>,
) -> io::Result<Option<Flushed>> {
    let Some(_flushing) = Flushing::take(dir, sender.wait)? else {
        return Ok(None);
    };
    let mut flushed = Flushed::default();
    let now = now_ms();
    let mut count = |settled: Option<(State, State)>, ours: bool| match settled {
        Some((before, State::Sent)) if before != State::Sent => flushed.sent += 1,
        Some((before, State::Refused)) if before != State::Refused => flushed.refused += 1,
        Some((before, State::Expired)) if before != State::Expired => flushed.expired += 1,
        Some((before, State::Dropped)) if before != State::Dropped => flushed.dropped += 1,
        // Still pending; or another entry by now, which a newer run kept, pending too.
        Some((_, State::Pending)) | None if ours => flushed.pending += 1,
        _ => {}
    };
    // A server out of reach is out of reach for the rest: the others wait for the next flush.
    let mut down = false;
    let mut skips = Vec::new();
    for mut entry in entries(dir) {
        let ours = entry.base == base && entry.credential == credential;
        // \[ADR 0173\] First whether a run's files stayed as they were, whoever's the entry
        // is: that needs no server. Unchanged, it is pending, and goes on as one.
        if decide(entry.state, entry.created_at, now, None) == State::Ran {
            let found = (sender.check)(&entry);
            let why = (found == Outcome::Changed)
                .then(|| "the files changed while it ran, or right after".to_string());
            match settle(dir, &entry, Some((found, why)), now)? {
                Some((_, State::Pending)) => match read(dir, &entry.key, &entry.base) {
                    Some(now_pending) => entry = now_pending,
                    None => continue,
                },
                settled => {
                    count(settled, ours);
                    continue;
                }
            }
        }
        let pending = decide(entry.state, entry.created_at, now, None) == State::Pending;
        if pending && ours && entry.result.result == crate::results::Verdict::Skip {
            skips.push(entry);
            continue;
        }
        let tried = (pending && ours && !down).then(|| (sender.send)(&entry));
        down |= matches!(tried, Some((Outcome::Unreachable, _)));
        count(settle(dir, &entry, tried, now)?, ours);
    }
    if !sender.skips || down {
        for _ in &skips {
            count(Some((State::Pending, State::Pending)), true);
        }
    } else {
        let mut together = if skips.len() > 1 {
            (sender.send_skips)(&skips)
        } else {
            Vec::new()
        }
        .into_iter();
        for entry in &skips {
            let tried = match together.next().flatten() {
                Some(found) => Some(found),
                None if down => None,
                None => Some((sender.send)(entry)),
            };
            down |= matches!(tried, Some((Outcome::Unreachable, _)));
            count(settle(dir, entry, tried, now)?, true);
        }
    }
    let _lock = Lock::take(dir)?;
    prune(dir, now);
    Ok(Some(flushed))
}

/// How long a settled entry, or a temporary file a writer left, stays: 7 days.
const SETTLED_MS: i64 = KEPT_MS;

/// Removes what no run needs any more, with the lock held: an entry settled 7 days ago, and a
/// temporary file a writer that stopped left a day ago.
fn prune(dir: &Path, now: i64) {
    for entry in entries(dir) {
        if !matches!(entry.state, State::Pending | State::Ran)
            && entry.settled_at.is_some_and(|at| now - at >= SETTLED_MS)
        {
            let _ = std::fs::remove_file(path_of(dir, &entry.key, &entry.base));
        }
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for e in read_dir.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() >= 24 * 60 * 60);
        if name.starts_with('.') && name.ends_with(".tmp") && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result() -> RunResult {
        serde_json::from_value(serde_json::json!({
            "schema": "hushrun.run-result/v0",
            "check": "unit",
            "result": "pass",
            "exitCode": 0,
            "command": ["true"],
            "cwd": "",
            "scope": "default",
            "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            "startedAt": "2026-11-23T10:00:00.000Z",
            "durationMs": 10,
            "provider": "local",
            "tool": "hushrun 0.20.0",
        }))
        .unwrap()
    }

    // covers: C-143
    #[test]
    fn one_function_decides_every_state() {
        let day = 24 * 60 * 60 * 1000;
        use Outcome as O;
        use State as S;
        assert_eq!(decide(S::Pending, 0, day, Some(O::Accepted)), S::Sent);
        assert_eq!(decide(S::Pending, 0, day, Some(O::Refused)), S::Refused);
        assert_eq!(decide(S::Pending, 0, day, Some(O::Unreachable)), S::Pending);
        assert_eq!(decide(S::Pending, 0, day, None), S::Pending);
        assert_eq!(decide(S::Pending, 0, 7 * day, None), S::Expired);
        assert_eq!(
            decide(S::Pending, 0, 7 * day, Some(O::Unreachable)),
            S::Expired
        );
        // A run's result is pending once its files are seen unchanged, and never sent before.
        assert_eq!(decide(S::Ran, 0, day, Some(O::Unchanged)), S::Pending);
        assert_eq!(decide(S::Ran, 0, day, Some(O::Changed)), S::Dropped);
        assert_eq!(decide(S::Ran, 0, day, Some(O::Accepted)), S::Ran);
        assert_eq!(decide(S::Ran, 0, day, None), S::Ran);
        assert_eq!(decide(S::Ran, 0, 7 * day, None), S::Expired);
        assert_eq!(decide(S::Pending, 0, day, Some(O::Changed)), S::Pending);
        // Settled stays settled, whatever a later try says.
        for state in [S::Sent, S::Refused, S::Expired, S::Dropped] {
            for outcome in [
                None,
                Some(O::Accepted),
                Some(O::Refused),
                Some(O::Unreachable),
                Some(O::Unchanged),
                Some(O::Changed),
            ] {
                assert_eq!(decide(state, 0, 30 * day, outcome), state);
            }
        }
    }

    // covers: C-143, C-171
    #[test]
    fn a_skip_does_not_replace_a_pass_that_is_still_pending_and_a_run_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        keep(dir.path(), &key, "https://a/o/acme", "token", &result()).unwrap();
        let mut skip = result();
        skip.result = crate::results::Verdict::Skip;
        keep(dir.path(), &key, "https://a/o/acme", "token", &skip).unwrap();
        let entry = read(dir.path(), &key.hex(), "https://a/o/acme").unwrap();
        assert_eq!(entry.result.result, crate::results::Verdict::Pass);

        let mut tries = 0;
        let flushed = flush_with(
            dir.path(),
            "https://a/o/acme",
            "token",
            Sender {
                skips: false,
                wait: None,
                check: &mut |_| Outcome::Changed,
                send: &mut |_| {
                    tries += 1;
                    (Outcome::Accepted, None)
                },
                send_skips: &mut |skips| vec![None; skips.len()],
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!((tries, flushed.sent), (1, 1));
        // The server took the pass, so its entry is gone, and the skip is kept in its own right.
        assert!(read(dir.path(), &key.hex(), "https://a/o/acme").is_none());
        keep(dir.path(), &key, "https://a/o/acme", "token", &skip).unwrap();
        // A fail the server took stays, to answer a lookup out of reach, and no skip replaces it.
        let failed_key = Digest::of(b"failed");
        let mut failed = result();
        failed.result = crate::results::Verdict::Fail;
        keep(
            dir.path(),
            &failed_key,
            "https://a/o/acme",
            "token",
            &failed,
        )
        .unwrap();
        flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            (Outcome::Accepted, None)
        })
        .unwrap();
        let err = keep(dir.path(), &failed_key, "https://a/o/acme", "token", &skip).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        let entry = read(dir.path(), &failed_key.hex(), "https://a/o/acme").unwrap();
        assert_eq!(entry.state, State::Sent);
        assert_eq!(entry.result.result, crate::results::Verdict::Fail);
    }

    // covers: C-143
    #[test]
    fn a_run_keeps_a_result_while_a_flush_is_sending_and_a_newer_result_stays() {
        let dir = tempfile::tempdir().unwrap();
        let base = "https://a/o/acme";
        let key = Digest::of(b"one");
        keep(dir.path(), &key, base, "token", &result()).unwrap();
        let other = Digest::of(b"two");
        let mut newer = result();
        newer.duration_ms = 11;
        // While the flush waits for its answer, a run keeps another key's result, and a newer
        // result of the key being sent: neither waits for the flush, and the answer about the
        // older result doesn't settle the newer one.
        let flushed = flush(dir.path(), base, "token", &mut |entry| {
            if entry.key == key.hex() {
                keep(dir.path(), &other, base, "token", &result()).unwrap();
                keep(dir.path(), &key, base, "token", &newer).unwrap();
            }
            (Outcome::Accepted, None)
        })
        .unwrap()
        .unwrap();
        assert_eq!(flushed.pending, 1);
        let entry = read(dir.path(), &key.hex(), base).unwrap();
        assert_eq!(
            (entry.state, entry.result.duration_ms),
            (State::Pending, 11)
        );
        // A second flush at the same time leaves the work to the first.
        let _held = Flushing::take(dir.path(), None).unwrap().unwrap();
        assert!(
            flush(dir.path(), base, "token", &mut |_| (
                Outcome::Accepted,
                None
            ))
            .unwrap()
            .is_none()
        );
    }

    // covers: C-143
    #[test]
    fn a_skip_answers_no_lookup_goes_once_taken_and_several_go_together() {
        let dir = tempfile::tempdir().unwrap();
        let base = "https://a/o/acme";
        let mut skip = result();
        skip.result = crate::results::Verdict::Skip;
        let keys: Vec<Digest> = (0..3).map(|n| Digest::of(&[n])).collect();
        for key in &keys {
            keep(dir.path(), key, base, "token", &skip).unwrap();
            assert!(local(dir.path(), key, base, &|_| true).is_none());
        }
        let fail = Digest::of(b"fail");
        let mut failed = result();
        failed.result = crate::results::Verdict::Fail;
        keep(dir.path(), &fail, base, "token", &failed).unwrap();
        let (mut alone, mut together) = (0, 0);
        let flushed = flush_with(
            dir.path(),
            base,
            "token",
            Sender {
                skips: true,
                wait: None,
                check: &mut |_| Outcome::Changed,
                send: &mut |_| {
                    alone += 1;
                    (Outcome::Accepted, None)
                },
                send_skips: &mut |skips| {
                    together += skips.len();
                    vec![Some((Outcome::Accepted, None)); skips.len()]
                },
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!((alone, together, flushed.sent), (1, 3, 4));
        // The skips are gone; the fail stays, to answer a lookup out of reach.
        let left = entries(dir.path());
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].state, State::Sent);
        assert!(local(dir.path(), &fail, base, &|_| true).is_some());
    }

    // covers: C-143
    #[test]
    fn a_skip_the_request_of_several_didnt_settle_goes_alone_and_only_it() {
        let dir = tempfile::tempdir().unwrap();
        let base = "https://a/o/acme";
        let mut skip = result();
        skip.result = crate::results::Verdict::Skip;
        let keys: Vec<Digest> = (0..3).map(|n| Digest::of(&[n])).collect();
        for key in &keys {
            keep(dir.path(), key, base, "token", &skip).unwrap();
        }
        let mut alone = Vec::new();
        let flushed = flush_with(
            dir.path(),
            base,
            "token",
            Sender {
                skips: true,
                wait: None,
                check: &mut |_| Outcome::Changed,
                send: &mut |entry| {
                    alone.push(entry.key.clone());
                    (Outcome::Accepted, None)
                },
                // The request of several took the first and the last; a later request of the
                // batch, the middle one's, wasn't taken (413).
                send_skips: &mut |skips| {
                    let mut found = vec![Some((Outcome::Accepted, None)); skips.len()];
                    found[1] = None;
                    found
                },
            },
        )
        .unwrap()
        .unwrap();
        let mut sent = entries(dir.path());
        sent.retain(|entry| entry.state == State::Pending);
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(flushed.sent, 3);
        assert_eq!(alone.len(), 1, "{alone:?}");
    }

    // covers: C-173
    #[test]
    fn a_runs_result_is_sent_only_once_its_files_are_seen_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let base = "https://a/o/acme";
        let files = || {
            Some(Files {
                dir: PathBuf::from("/repo"),
                scopes: Vec::new(),
                config: None,
                config_ref: None,
            })
        };
        let (same, changed) = (Digest::of(b"same"), Digest::of(b"changed"));
        leave(dir.path(), &same, base, "token", &result(), files()).unwrap();
        leave(dir.path(), &changed, base, "token", &result(), files()).unwrap();
        // While it is `ran` it answers no lookup: nothing says it is for this code.
        assert_eq!(
            read(dir.path(), &same.hex(), base).unwrap().state,
            State::Ran
        );
        assert!(local(dir.path(), &same, base, &|_| true).is_none());
        // A skip never takes its place.
        let mut skip = result();
        skip.result = crate::results::Verdict::Skip;
        keep(dir.path(), &same, base, "token", &skip).unwrap();
        assert_eq!(
            read(dir.path(), &same.hex(), base).unwrap().state,
            State::Ran
        );

        let mut sent = Vec::new();
        let flushed = flush_with(
            dir.path(),
            base,
            "token",
            Sender {
                skips: true,
                wait: None,
                check: &mut |entry| {
                    if entry.key == same.hex() {
                        Outcome::Unchanged
                    } else {
                        Outcome::Changed
                    }
                },
                send: &mut |entry| {
                    sent.push(entry.key.clone());
                    (Outcome::Refused, Some("the plan's limit".into()))
                },
                send_skips: &mut |skips| vec![None; skips.len()],
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(sent, [same.hex()]);
        assert_eq!((flushed.dropped, flushed.refused), (1, 1));
        let dropped = read(dir.path(), &changed.hex(), base).unwrap();
        assert_eq!(dropped.state, State::Dropped);
        assert_eq!(dropped.attempts, 0);
        // What came of both is told once, to whoever they are of.
        assert!(tell(dir.path(), &|_| false).is_empty());
        let told = tell(dir.path(), &|_| true);
        assert_eq!(told.len(), 2);
        assert!(tell(dir.path(), &|_| true).is_empty());
        // A dropped result is never sent, by any later flush.
        let mut tries = 0;
        flush(dir.path(), base, "token", &mut |_| {
            tries += 1;
            (Outcome::Accepted, None)
        })
        .unwrap();
        assert_eq!(tries, 0);
        // A result left with no files to check, as a run of a revision's, is pending at once.
        let rev = Digest::of(b"rev");
        leave(dir.path(), &rev, base, "token", &result(), None).unwrap();
        assert_eq!(
            read(dir.path(), &rev.hex(), base).unwrap().state,
            State::Pending
        );
    }

    // covers: C-143
    #[test]
    fn a_flush_sends_each_entry_once_and_only_to_its_server() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        keep(dir.path(), &key, "https://a/o/acme", "token", &result()).unwrap();
        // The same result again is the same entry.
        keep(dir.path(), &key, "https://a/o/acme", "token", &result()).unwrap();
        let other = Digest::of(b"two");
        keep(dir.path(), &other, "https://b/o/acme", "token", &result()).unwrap();
        assert_eq!(entries(dir.path()).len(), 2);

        // Another credential sends nothing.
        let mut tries = 0;
        let flushed = flush(dir.path(), "https://a/o/acme", "login", &mut |_| {
            tries += 1;
            (Outcome::Accepted, None)
        })
        .unwrap()
        .unwrap();
        assert_eq!((tries, flushed.sent), (0, 0));

        // Out of reach: it stays pending, counted.
        let flushed = flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            (Outcome::Unreachable, Some("connection refused".into()))
        })
        .unwrap()
        .unwrap();
        assert_eq!(flushed.pending, 1);
        assert_eq!(
            read(dir.path(), &key.hex(), "https://a/o/acme")
                .unwrap()
                .attempts,
            1
        );

        let mut sent = Vec::new();
        let flushed = flush(dir.path(), "https://a/o/acme", "token", &mut |entry| {
            sent.push(entry.key.clone());
            (Outcome::Accepted, None)
        })
        .unwrap()
        .unwrap();
        assert_eq!(sent, [key.hex()]);
        assert_eq!(flushed.sent, 1);
        // A pass the server took is this machine's own from then on (C-171): its entry goes.
        assert!(read(dir.path(), &key.hex(), "https://a/o/acme").is_none());
        // Sent once: a later flush doesn't send it again; the other server's entry waits.
        let mut again = 0;
        flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            again += 1;
            (Outcome::Accepted, None)
        })
        .unwrap();
        assert_eq!(again, 0);
        assert_eq!(
            read(dir.path(), &other.hex(), "https://b/o/acme")
                .unwrap()
                .state,
            State::Pending
        );
        // A lookup out of reach answers what still waits, for its server only.
        assert!(local(dir.path(), &other, "https://b/o/acme", &|_| true).is_some());
        assert!(local(dir.path(), &other, "https://a/o/acme", &|_| true).is_none());
    }

    // covers: C-143
    #[test]
    fn a_week_old_entry_expires_and_is_never_sent() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"old");
        keep(dir.path(), &key, "https://a/o/acme", "token", &result()).unwrap();
        let mut entry = read(dir.path(), &key.hex(), "https://a/o/acme").unwrap();
        entry.created_at -= KEPT_MS;
        write(dir.path(), &entry).unwrap();
        let mut tries = 0;
        let flushed = flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            tries += 1;
            (Outcome::Accepted, None)
        })
        .unwrap()
        .unwrap();
        assert_eq!((tries, flushed.expired), (0, 1));
        assert_eq!(
            read(dir.path(), &key.hex(), "https://a/o/acme")
                .unwrap()
                .state,
            State::Expired
        );
        assert!(local(dir.path(), &key, "https://a/o/acme", &|_| true).is_none());
    }

    // covers: C-143
    #[test]
    fn runs_keeping_results_at_once_lose_none() {
        let dir = tempfile::tempdir().unwrap();
        let threads: Vec<_> = (0..16)
            .map(|n| {
                let dir = dir.path().to_path_buf();
                std::thread::spawn(move || {
                    let key = Digest::of(format!("{n}").as_bytes());
                    keep(&dir, &key, "https://a/o/acme", "token", &result()).unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(entries(dir.path()).len(), 16);
    }

    // covers: C-143
    #[test]
    fn one_key_waits_for_two_servers_apart() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        keep(dir.path(), &key, "https://a/o/acme", "token: 1", &result()).unwrap();
        keep(dir.path(), &key, "https://b/o/acme", "token: 1", &result()).unwrap();
        assert_eq!(entries(dir.path()).len(), 2);
        assert!(read(dir.path(), &key.hex(), "https://a/o/acme").is_some());
        assert!(read(dir.path(), &key.hex(), "https://b/o/acme").is_some());
    }

    // covers: C-143
    #[test]
    fn another_accounts_credential_of_the_same_kind_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        keep(
            dir.path(),
            &key,
            "https://a/o/acme",
            "your login: a@x",
            &result(),
        )
        .unwrap();
        let mut tries = 0;
        flush(
            dir.path(),
            "https://a/o/acme",
            "your login: b@x",
            &mut |_| {
                tries += 1;
                (Outcome::Accepted, None)
            },
        )
        .unwrap();
        assert_eq!(tries, 0);
    }

    // covers: C-143
    #[test]
    fn a_settled_entry_and_a_left_temporary_file_go_after_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"one");
        let mut failed = result();
        failed.result = crate::results::Verdict::Fail;
        keep(dir.path(), &key, "https://a/o/acme", "token", &failed).unwrap();
        flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            (Outcome::Accepted, None)
        })
        .unwrap();
        let mut entry = read(dir.path(), &key.hex(), "https://a/o/acme").unwrap();
        assert_eq!(entry.state, State::Sent);
        // A sent entry a week old answers no lookup, and goes at the next flush.
        entry.created_at -= KEPT_MS;
        entry.settled_at = Some(now_ms() - KEPT_MS);
        write(dir.path(), &entry).unwrap();
        assert!(local(dir.path(), &key, "https://a/o/acme", &|_| true).is_none());
        let temp = dir.path().join(".left-1-0-0.tmp");
        std::fs::write(&temp, b"{").unwrap();
        let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&temp)
            .unwrap()
            .set_modified(day_ago)
            .unwrap();
        flush(dir.path(), "https://a/o/acme", "token", &mut |_| {
            (Outcome::Accepted, None)
        })
        .unwrap();
        assert!(entries(dir.path()).is_empty());
        assert!(!temp.exists());
    }
}

// --- What `hushrun fetch` saved -----------------------------------------------------------------

/// \[ADR 0142\] How long what `hushrun fetch` saved is read: 24 hours (C-144).
pub const FETCHED_MS: i64 = 24 * 60 * 60 * 1000;

/// One result `hushrun fetch` saved, sealed by its SHA-256 over the server, the key and the result.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Fetched {
    schema: String,
    base: String,
    key: String,
    result: RunResult,
    fetched_at: i64,
    seal: String,
}

const FETCHED_SCHEMA: &str = "hushrun.fetched/v1";

fn seal(base: &str, key: &str, result: &RunResult) -> String {
    let body = serde_json::to_vec(result).unwrap_or_default();
    let mut text = format!("{FETCHED_SCHEMA}\n{base}\n{key}\n").into_bytes();
    text.extend_from_slice(&body);
    Digest::of(&text).hex()
}

/// `<cache dir>/fetched`.
pub fn fetched_directory() -> Option<PathBuf> {
    crate::context::cache_dir().map(|cache| cache.join("fetched"))
}

/// Saves `result`, the server `base`'s answer for `key`, whole.
pub fn save_fetched(dir: &Path, base: &str, key: &Digest, result: &RunResult) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let entry = Fetched {
        schema: FETCHED_SCHEMA.to_string(),
        base: base.to_string(),
        key: key.hex(),
        result: result.clone(),
        fetched_at: now_ms(),
        seal: seal(base, &key.hex(), result),
    };
    let temp = temp_in(dir, &key.hex());
    let written = (|| -> io::Result<()> {
        let mut file = crate::credentials::create_private(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&entry)?)?;
        file.sync_all()?;
        std::fs::rename(&temp, path_of(dir, &key.hex(), base))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// \[C-144\] What `hushrun fetch` saved for `key` from `base` within 24 hours, its seal whole, that
/// counts by `counts`.
pub fn fetched(
    dir: &Path,
    key: &Digest,
    base: &str,
    counts: &dyn Fn(&RunResult) -> bool,
) -> Option<RunResult> {
    let bytes = std::fs::read(path_of(dir, &key.hex(), base)).ok()?;
    let entry: Fetched = serde_json::from_slice(&bytes).ok()?;
    let good = entry.schema == FETCHED_SCHEMA
        && entry.base == base
        && entry.key == key.hex()
        && entry.seal == seal(base, &entry.key, &entry.result)
        && now_ms() - entry.fetched_at < FETCHED_MS
        && entry.fetched_at <= now_ms() + 60_000;
    (good && counts(&entry.result)).then_some(entry.result)
}

#[cfg(test)]
mod fetched_tests {
    use super::*;

    // covers: C-144
    #[test]
    fn what_fetch_saved_is_read_for_its_server_for_a_day_and_whole() {
        let dir = tempfile::tempdir().unwrap();
        let key = Digest::of(b"k");
        let result: RunResult = serde_json::from_value(serde_json::json!({
            "schema": "hushrun.run-result/v0", "check": "unit", "result": "pass", "exitCode": 0,
            "command": ["true"], "cwd": "", "scope": "default",
            "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            "startedAt": "2026-11-23T10:00:00.000Z", "durationMs": 10, "provider": "local",
            "tool": "hushrun 0.20.0",
        }))
        .unwrap();
        save_fetched(dir.path(), "https://a/o/acme", &key, &result).unwrap();
        assert!(fetched(dir.path(), &key, "https://a/o/acme", &|_| true).is_some());
        assert!(fetched(dir.path(), &key, "https://b/o/acme", &|_| true).is_none());
        // Edited, it doesn't read.
        let path = path_of(dir.path(), &key.hex(), "https://a/o/acme");
        let mut entry: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        entry["result"]["result"] = serde_json::json!("pass ");
        entry["result"]["durationMs"] = serde_json::json!(11);
        std::fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
        assert!(fetched(dir.path(), &key, "https://a/o/acme", &|_| true).is_none());
        // A day old, it doesn't either.
        save_fetched(dir.path(), "https://a/o/acme", &key, &result).unwrap();
        let mut entry: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        entry["fetched_at"] = serde_json::json!(now_ms() - FETCHED_MS);
        std::fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
        assert!(fetched(dir.path(), &key, "https://a/o/acme", &|_| true).is_none());
    }
}
