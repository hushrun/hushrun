//! The disk cache of `hushrun repeats` (C-211): GitHub's answers, one file each, keyed by the
//! request, so a rerun asks GitHub only for what may have changed, and `--offline` asks nothing.
//!
//! The folder of a repository is `<hushrun's cache>/repeats/<owner>__<name>/`, or
//! `<--cache DIR>/<owner>__<name>/`, so one `--cache` folder serves many repositories (the study
//! runs one per target). Below it: `answers/` (this file's), `clone.git` and `heads/` (see
//! [`super::clone`]).
//!
//! Each answer is written whole: to a temporary file in the same folder, then renamed over the
//! old one, so an interrupted run leaves either the old answer or the new one, never half of
//! one. The caller says how long an answer stays good ([`Keep`]): an answer about a completed
//! run never changes and is kept forever; one about something still moving expires, and is used
//! after that only offline.

// Until mod.rs's run calls it.
#![allow(dead_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hushrun_core::time::Time;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// How long an answer stays good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// It never changes: a completed run's jobs.
    Forever,
    /// Until then; after that only `--offline` reads it.
    Until(Time),
    /// Not written at all: a run still in progress.
    Never,
}

/// The folder of `repo` (`OWNER/NAME`): below `over` (`--cache DIR`) when given, else below
/// hushrun's cache folder. Nothing when neither is known (`HUSHRUN_CACHE_DIR` set empty, no
/// home).
pub fn folder(repo: &str, over: Option<&Path>) -> Option<PathBuf> {
    let root = match over {
        Some(dir) => dir.to_path_buf(),
        None => crate::context::cache_dir()?.join("repeats"),
    };
    Some(root.join(repo.replace('/', "__")))
}

/// The answers of one repository.
#[derive(Debug)]
pub struct Cache {
    dir: PathBuf,
    hits: AtomicU64,
    asked: AtomicU64,
}

/// What a cache file holds: the request, so a file says what it answers, and until when it is
/// good, then the answer as GitHub gave it.
#[derive(Serialize, Deserialize)]
struct Envelope {
    key: String,
    /// Milliseconds since the epoch; none for forever.
    until: Option<i64>,
    body: String,
}

impl Cache {
    /// The answers below `folder` (see [`folder`]); the folder is made when first written.
    pub fn new(folder: &Path) -> Cache {
        Cache {
            dir: folder.join("answers"),
            hits: AtomicU64::new(0),
            asked: AtomicU64::new(0),
        }
    }

    /// The answer to `key`, when there is one still good at `now`, or any when `stale` (offline).
    /// A hit is counted.
    pub fn get(&self, key: &str, now: Time, stale: bool) -> Option<String> {
        let bytes = std::fs::read(self.file(key)).ok()?;
        let envelope: Envelope = serde_json::from_slice(&bytes).ok()?;
        // Two keys with the same hash: not this one.
        if envelope.key != key {
            return None;
        }
        if let Some(until) = envelope.until
            && !stale
            && now.millis() >= until
        {
            return None;
        }
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(envelope.body)
    }

    /// Keeps `body` as the answer to `key`, as `keep` says. A cache that can't be written is no
    /// reason to stop: the answer was read, and only a rerun pays.
    pub fn put(&self, key: &str, body: &str, keep: Keep) {
        let until = match keep {
            Keep::Never => return,
            Keep::Forever => None,
            Keep::Until(time) => Some(time.millis()),
        };
        let envelope = Envelope {
            key: key.to_string(),
            until,
            body: body.to_string(),
        };
        let Ok(bytes) = serde_json::to_vec(&envelope) else {
            return;
        };
        let _ = self.write(key, &bytes);
    }

    fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(bytes)?;
        file.persist(self.file(key)).map_err(|e| e.error)?;
        Ok(())
    }

    /// Counts one question asked of GitHub.
    pub fn asked(&self) {
        self.asked.fetch_add(1, Ordering::Relaxed);
    }

    /// Answers taken from the cache, and questions asked of GitHub, so far: `ReadCounts.cached`
    /// and `ReadCounts.asked`.
    pub fn counts(&self) -> (u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.asked.load(Ordering::Relaxed),
        )
    }

    /// A key's file: its SHA-256, since a request holds `/`, `?` and `:`.
    fn file(&self, key: &str) -> PathBuf {
        let hash = hex::encode(Sha256::digest(key.as_bytes()));
        self.dir.join(format!("{}.json", &hash[..32]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> Time {
        Time::from_millis(1_790_000_000_000 + minutes * 60_000).unwrap()
    }

    // covers: C-211
    #[test]
    fn answers_are_kept_as_the_caller_says() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path());
        let key = "repos/acme/shop/actions/runs/1/jobs?filter=all&per_page=100&page=1#attempt=1";
        assert_eq!(cache.get(key, at(0), false), None);
        cache.put(key, "{\"jobs\":[]}", Keep::Forever);
        assert_eq!(
            cache.get(key, at(1_000_000), false).as_deref(),
            Some("{\"jobs\":[]}")
        );

        // An answer about something still moving expires; offline, it is still read.
        let window = "repos/acme/shop/actions/runs?per_page=100&created=a..b&page=1";
        cache.put(window, "{}", Keep::Until(at(10)));
        assert_eq!(cache.get(window, at(9), false).as_deref(), Some("{}"));
        assert_eq!(cache.get(window, at(10), false), None);
        assert_eq!(cache.get(window, at(10), true).as_deref(), Some("{}"));

        // A run in progress is never written; a new answer replaces the old one whole.
        cache.put("in-progress", "{}", Keep::Never);
        assert_eq!(cache.get("in-progress", at(0), true), None);
        cache.put(key, "{\"jobs\":[1]}", Keep::Forever);
        assert_eq!(
            cache.get(key, at(0), false).as_deref(),
            Some("{\"jobs\":[1]}")
        );
        // No temporary file is left behind.
        let files = std::fs::read_dir(dir.path().join("answers"))
            .unwrap()
            .count();
        assert_eq!(files, 2);

        cache.asked();
        assert_eq!(cache.counts(), (4, 1));
    }

    #[test]
    fn a_damaged_file_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path());
        cache.put("k", "{}", Keep::Forever);
        std::fs::write(cache.file("k"), "{\"key\":").unwrap();
        assert_eq!(cache.get("k", at(0), true), None);
        assert_eq!(cache.counts(), (0, 0));
    }

    #[test]
    fn each_repository_has_its_folder() {
        let over = Path::new("/tmp/study/cache");
        assert_eq!(
            folder("acme/shop", Some(over)),
            Some(over.join("acme__shop"))
        );
        if let Some(default) = folder("acme/shop", None) {
            assert!(default.ends_with("repeats/acme__shop"), "{default:?}");
        }
    }
}
