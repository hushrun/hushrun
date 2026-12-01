//! B-36: what `hushrun build fetch` saves for a sandbox, and the relay of a later run that reads
//! only it. The folder's own lifecycle (written whole, fresh for a day, swept) is
//! `hushrun_build::prefetched`; this is what is in `saved.json`, and how a relay takes it in.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Instant, SystemTime};

use hushrun_build::model::{Kind, Mode};
use hushrun_build::outbox;
use hushrun_build::prefetched;
use hushrun_build::share::{Org, Sharing, what_a_run_does};
use hushrun_build::store::Store;
use hushrun_core::blocks::{self, Base64, Found, FoundHints, Hex32, Policy};
use serde::{Deserialize, Serialize};

use super::{Download, Fetch, Phase, Relay, Stop};

/// `saved.json`'s schema: v2 names each row's kind and keeps the `cc/1` manifests.
pub(crate) const SCHEMA: &str = "hushrun.build-prefetched/v2";
/// The schema before Go packages and C and C++ objects were fetched: every row is `rustc/1`'s.
const SCHEMA_V1: &str = "hushrun.build-prefetched/v1";

/// One block a fetch kept: the backend's row (its link dropped) and its kind, whose word is in
/// its address. A v1 row has no kind, and is `rustc/1`'s.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    #[serde(flatten)]
    pub(crate) found: Found,
    #[serde(default)]
    pub(crate) kind: Kind,
}

/// A manifest a later relay decides by where a live one would ask the server (B-60: which C and
/// C++ first keys the check's builds compiled, and the blocks each was paired with): the pairs
/// every `open` of the fetch answered for one kind and platform, each once.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub(crate) kind: Kind,
    pub(crate) platform: String,
    pub(crate) pairs: Vec<blocks::Pair>,
}

/// `saved.json`: no token, and no link (a row's `get` is dropped).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Saved {
    pub(crate) schema: String,
    /// When it was fetched, in milliseconds since the epoch: [`prefetched::is_fresh`] reads it.
    pub(crate) fetched_ms: u64,
    /// Who it was fetched from: a downloaded block's record names them.
    pub(crate) host: String,
    pub(crate) org: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repository: Option<String>,
    pub(crate) policy: Policy,
    /// The rows of the blocks whose packs are in `packs/<address>.pack`, each with its kind.
    pub(crate) found: Vec<Row>,
    /// Sealed hints, by first-key address (each kind's address is its own).
    pub(crate) hints: Vec<FoundHints>,
    /// The `cc/1` manifests, by target triple: none in v1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) manifests: Vec<Manifest>,
}

impl Saved {
    /// The store's fetch, when it is fresh at `now` and reads as one.
    pub(crate) fn load(store: &Store, now: SystemTime) -> Option<(Saved, PathBuf)> {
        let folder = prefetched::fresh(store, now)?;
        let bytes = std::fs::read(folder.join(prefetched::SAVED)).ok()?;
        let saved: Saved = serde_json::from_slice(&bytes).ok()?;
        (saved.schema == SCHEMA || saved.schema == SCHEMA_V1).then_some((saved, folder))
    }

    /// B-36: whether this fetch may serve a run whose backend is `place` and whose repository is
    /// `repository`: only one of the same host, org and repository, and only while that backend
    /// answered nothing in the run. An answer always wins over a fetch: that the org doesn't
    /// share, a 401 or a 403 included. A run that names no backend, or no repository, is not the
    /// fetch's.
    pub(crate) fn serves(
        &self,
        place: Option<&crate::results::BuildPlace>,
        repository: Option<&str>,
    ) -> bool {
        place.is_some_and(|place| {
            !place.answered && place.host == self.host && place.org == self.org
        }) && self.repository.is_some()
            && self.repository.as_deref() == repository
    }

    /// The org's mode, as the policy said it.
    pub(crate) fn org(&self) -> Org {
        if !self.policy.sharing {
            return Org::NotSharing;
        }
        Org::Shares(Some(match self.policy.mode {
            Some(blocks::Mode::On) => Mode::On,
            _ => Mode::Observe,
        }))
    }
}

fn pack_path(folder: &Path, address: &Hex32) -> PathBuf {
    folder
        .join(prefetched::PACKS)
        .join(format!("{address}.pack"))
}

/// What a fetch left: in all, and for each kind and platform it asked for; and what it couldn't
/// ask for, so that the fetch says what a later run will compile.
pub(crate) struct Fetched {
    pub(crate) blocks: usize,
    pub(crate) bytes: u64,
    pub(crate) hints: usize,
    pub(crate) kinds: Vec<KindFetched>,
    pub(crate) missed: Vec<Missed>,
}

/// The blocks of one kind and platform a fetch kept, and how many its manifests named (the
/// rest this store held already, or were programs, B-30).
pub(crate) struct KindFetched {
    pub(crate) kind: Kind,
    pub(crate) platform: String,
    pub(crate) named: usize,
    pub(crate) blocks: usize,
    pub(crate) bytes: u64,
}

/// A kind and platform whose manifest a fetch asked for and didn't get, and the backend's
/// answer, in words: its blocks compile in a later run as they would with no fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missed {
    pub(crate) kind: Kind,
    pub(crate) platform: String,
    pub(crate) why: String,
}

/// What a bake's or a fetch's relay downloaded: each check's manifest of each kind for its
/// platform, the sealed packs that arrived with their kinds and rows, the sealed hints, the
/// repository's trusted scope as `open` named it (the `protected/…` scope among those the bake
/// reads), and the kinds whose manifest `open` didn't answer.
pub(crate) struct Parts {
    pub(crate) manifests: Vec<(Option<Hex32>, Kind, String, Vec<blocks::Pair>)>,
    pub(crate) arrived: Vec<(Kind, Found, PathBuf)>,
    pub(crate) hints: Vec<FoundHints>,
    pub(crate) trusted_scope: Option<String>,
    pub(crate) missed: Vec<Missed>,
}

impl Relay {
    /// B-63, `hushrun build bake --from backend`: [`Relay::fetch_kinds`] of every block the
    /// manifests name, held here or not, programs too.
    pub(crate) fn fetch_parts(
        self: &Arc<Relay>,
        checks: &[Option<Hex32>],
        wanted: &[(Kind, String)],
    ) -> Result<Parts, String> {
        // B-63: a bake downloads every block the manifests name, programs too.
        self.whole.store(true, std::sync::atomic::Ordering::SeqCst);
        self.fetch_kinds(checks, wanted)
    }

    /// B-36, B-63: for each of `checks` (`None`: no check, the repository's newest manifests),
    /// the check's `open` and the prefetch of its `rustc/1` manifest, then for each other kind
    /// and platform of `wanted`, an `open` for its manifest alone and the prefetch of it; then
    /// every download to its end (ADR 0144). No `close`, no upload. A bake's relay (`whole`)
    /// takes every block; a fetch's what the store lacks, as B-30's prefetch does, and only
    /// where the org's mode reuses downloads, as for `rustc/1`. An `open` of a kind that fails
    /// is [`Missed`]: the rest is fetched. The packs stay in the run's `incoming/` until
    /// [`Relay::drop_incoming`]. The error is the line to say.
    pub(crate) fn fetch_kinds(
        self: &Arc<Relay>,
        checks: &[Option<Hex32>],
        wanted: &[(Kind, String)],
    ) -> Result<Parts, String> {
        let whole = self.whole.load(std::sync::atomic::Ordering::SeqCst);
        let relay = self.clone();
        let wanted = wanted.to_vec();
        let checks = checks.to_vec();
        let (manifests, missed) = self.runtime.block_on(async move {
            let mut manifests = Vec::new();
            let mut missed: Vec<Missed> = Vec::new();
            for check in checks {
                relay.clone().open(check).await;
                if let Phase::Stopped(stop) = relay.state().phase.clone() {
                    return Err(match stop {
                        Stop::Off(why) | Stop::Offline(why) | Stop::Refused(why) => why,
                    });
                }
                let rustc = relay
                    .state()
                    .policy
                    .as_ref()
                    .map(|p| p.manifest.clone())
                    .unwrap_or_default();
                let platform = relay.platform().await;
                manifests.push((check, Kind::Rustc, platform, rustc));
                relay.clone().prefetch_at_first_miss().await;
                // Shared `observe` never reuses a download (B-33): a fetch keeps nothing then,
                // as `prefetch_at_first_miss` keeps no crate.
                if !whole && relay.state().sharing != Sharing::On {
                    continue;
                }
                for (kind, platform) in wanted.iter().filter(|(k, _)| *k != Kind::Rustc) {
                    let body = blocks::OpenRequest {
                        kind: kind.word().to_string(),
                        repository: relay.config.repository.clone(),
                        commit: relay.config.commit.clone(),
                        check,
                        platform: platform.clone(),
                    };
                    let manifest = match relay
                        .client
                        .post::<_, Policy>(blocks::OPEN_PATH, &body, relay.config.tuning.open, None)
                        .await
                    {
                        Ok(answered) => answered.body.manifest,
                        Err(failure) => {
                            if !missed
                                .iter()
                                .any(|m| m.kind == *kind && m.platform == *platform)
                            {
                                missed.push(Missed {
                                    kind: *kind,
                                    platform: platform.clone(),
                                    why: failure.line(),
                                });
                            }
                            continue;
                        }
                    };
                    relay.clone().prefetch_in(*kind, manifest.clone()).await;
                    manifests.push((check, *kind, platform.clone(), manifest));
                }
            }
            loop {
                let busy = relay
                    .state()
                    .fetches
                    .values()
                    .any(|f| matches!(f.state, Download::Queued | Download::Downloading));
                // ADR 0144: every download to its end, or its server's silence.
                if !busy {
                    break;
                }
                relay.pump();
                tokio::time::sleep(relay.config.tuning.tick).await;
            }
            Ok((manifests, missed))
        })?;
        let mut state = self.state();
        let arrived = state
            .fetches
            .values()
            .filter_map(|f| match &f.state {
                Download::Arrived(path) => Some((f.kind, f.found.clone(), path.clone())),
                _ => None,
            })
            .collect();
        let hints = state
            .sealed_hints
            .iter()
            .map(|(address, lists)| FoundHints {
                address: *address,
                lists: lists.iter().map(|l| Base64(l.clone())).collect(),
            })
            .collect();
        let trusted_scope = state.policy.as_ref().and_then(|policy| {
            policy
                .read
                .iter()
                .find(|scope| blocks::is_trusted_scope(scope))
                .cloned()
        });
        state.fetches.clear();
        drop(state);
        Ok(Parts {
            manifests,
            arrived,
            trusted_scope,
            hints,
            missed,
        })
    }

    /// B-75: for each check of `checks`, the newest `rustc/1` manifest `open` answers and the
    /// commit its run named, downloading nothing. `Err` when the backend stops the relay.
    pub(crate) fn newest_manifests(
        self: &Arc<Relay>,
        checks: &[Option<Hex32>],
    ) -> Result<Vec<Newest>, String> {
        let relay = self.clone();
        let checks = checks.to_vec();
        self.runtime.block_on(async move {
            let mut out = Vec::new();
            for check in checks {
                relay.clone().open(check).await;
                let state = relay.state();
                if let Phase::Stopped(stop) = state.phase.clone() {
                    return Err(match stop {
                        Stop::Off(why) | Stop::Offline(why) | Stop::Refused(why) => why,
                    });
                }
                let (pairs, commit) = state
                    .policy
                    .as_ref()
                    .map(|p| (p.manifest.clone(), p.manifest_commit.clone()))
                    .unwrap_or_default();
                out.push((check, pairs, commit));
            }
            Ok(out)
        })
    }

    /// Removes this relay's `incoming/` folder, with any pack a fetch left there.
    pub(crate) fn drop_incoming(&self) {
        let _ = std::fs::remove_dir_all(outbox::run_folder(
            &self.config.store,
            outbox::INCOMING,
            &self.run,
        ));
    }

    /// B-36, `hushrun build fetch`: [`Relay::fetch_kinds`] of the kinds and platforms of
    /// `wanted` (the `rustc/1` manifest always, by the check's own `open`), then the sealed
    /// packs, hints, policy, rows with their kinds, and `cc/1` manifests saved whole into the
    /// store's `prefetched/`. The error is the line to say.
    pub(crate) fn fetch_for_later(
        self: &Arc<Relay>,
        checks: &[Option<Hex32>],
        wanted: &[(Kind, String)],
    ) -> Result<Fetched, String> {
        let parts = match self.fetch_kinds(checks, wanted) {
            Ok(parts) => parts,
            Err(why) => {
                self.drop_incoming();
                return Err(why);
            }
        };
        let Some(policy) = self.state().policy.clone() else {
            self.drop_incoming();
            return Err("the backend gave no policy".into());
        };
        let Parts {
            manifests,
            arrived,
            hints,
            missed,
            ..
        } = parts;
        let fetched_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let saved = Saved {
            schema: SCHEMA.to_string(),
            fetched_ms,
            host: self.by.host.clone(),
            org: self.by.org.clone(),
            repository: self.config.repository.clone(),
            policy,
            found: arrived
                .iter()
                .map(|(kind, found, _)| Row {
                    found: Found {
                        get: None,
                        ..found.clone()
                    },
                    kind: *kind,
                })
                .collect(),
            hints,
            manifests: saved_manifests(&manifests),
        };
        let report = Fetched {
            blocks: arrived.len(),
            bytes: arrived.iter().map(|(_, f, _)| f.bytes).sum(),
            hints: saved.hints.len(),
            kinds: kinds_fetched(&manifests, &arrived),
            missed,
        };
        let written = prefetched::replace(&self.config.store, |folder| {
            for (_, found, path) in &arrived {
                std::fs::rename(path, pack_path(folder, &found.address))?;
            }
            let bytes = serde_json::to_vec(&saved).map_err(std::io::Error::other)?;
            std::fs::write(folder.join(prefetched::SAVED), bytes)
        });
        self.drop_incoming();
        written.map_err(|err| format!("{}: {err}", self.config.store.root().display()))?;
        Ok(report)
    }

    /// B-36: a check of a run that reads only a fetch: no `open`, the saved policy, every saved
    /// pack linked into this run's `incoming/` to be opened when a wrapper brings its key, and
    /// the saved hints. Nothing is uploaded, reported or closed: the client sends nothing.
    pub(crate) fn take_in_saved(self: &Arc<Relay>, saved: &Saved, folder: &Path) {
        let incoming = outbox::run_folder(&self.config.store, outbox::INCOMING, &self.run);
        let _ = std::fs::create_dir_all(&incoming);
        let does = what_a_run_does(
            self.config.caller,
            self.config.local,
            self.config.own,
            saved.org(),
        );
        let mut state = self.state();
        state.sharing = does.sharing;
        state.uploads = false;
        state.policy = Some(saved.policy.clone());
        state.manifest = None;
        let now = Instant::now();
        for Row { found, kind } in &saved.found {
            let link = incoming.join(format!("{}.pack", found.address));
            let from = pack_path(folder, &found.address);
            if std::fs::hard_link(&from, &link).is_err() && std::fs::copy(&from, &link).is_err() {
                continue;
            }
            state.found.insert(found.address, (found.clone(), now));
            state.fetches.insert(
                found.address,
                Fetch {
                    kind: *kind,
                    found: found.clone(),
                    looked_up: now,
                    state: Download::Arrived(link),
                    bytes: found.bytes,
                    started: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                    waited: false,
                },
            );
        }
        let mut asked = HashSet::new();
        for hints in &saved.hints {
            asked.insert(hints.address);
            state.sealed_hints.insert(
                hints.address,
                hints.lists.iter().map(|l| l.0.clone()).collect(),
            );
        }
        state.hints_asked.extend(asked);
        // B-60: a C or C++ first key the fetch's manifests name is asked of the saved blocks
        // and hints, as a live relay asks the server; one they don't name, of nothing.
        for manifest in saved.manifests.iter().filter(|m| m.kind == Kind::Cc) {
            state.cc_manifests.insert(
                (manifest.kind, manifest.platform.clone()),
                super::CcManifest::Got {
                    named: manifest.pairs.iter().fold(
                        std::collections::HashMap::new(),
                        |mut named: std::collections::HashMap<Hex32, HashSet<Hex32>>, pair| {
                            named.entry(pair.hint()).or_default().insert(pair.block());
                            named
                        },
                    ),
                    pairs: None,
                },
            );
        }
        state.phase = match does.sharing {
            hushrun_build::share::Sharing::Off(off) => {
                Phase::Stopped(Stop::Off(off.reason().to_string()))
            }
            _ => Phase::Answering,
        };
    }
}

/// The manifests a fetch saves (B-36): those a later relay decides by, `cc/1`'s, each kind and
/// platform once, with the pairs of every check's in order, each pair once.
fn saved_manifests(
    manifests: &[(Option<Hex32>, Kind, String, Vec<blocks::Pair>)],
) -> Vec<Manifest> {
    let mut saved: Vec<Manifest> = Vec::new();
    for (_, kind, platform, pairs) in manifests.iter().filter(|m| m.1 == Kind::Cc) {
        let at = match saved
            .iter()
            .position(|m| m.kind == *kind && m.platform == *platform)
        {
            Some(at) => at,
            None => {
                saved.push(Manifest {
                    kind: *kind,
                    platform: platform.clone(),
                    pairs: Vec::new(),
                });
                saved.len() - 1
            }
        };
        let mut seen: HashSet<blocks::Pair> = saved[at].pairs.iter().copied().collect();
        for pair in pairs {
            if seen.insert(*pair) {
                saved[at].pairs.push(*pair);
            }
        }
    }
    saved
}

/// What a fetch kept of each kind and platform it asked for, in the order it asked.
fn kinds_fetched(
    manifests: &[(Option<Hex32>, Kind, String, Vec<blocks::Pair>)],
    arrived: &[(Kind, Found, PathBuf)],
) -> Vec<KindFetched> {
    let mut kinds: Vec<KindFetched> = Vec::new();
    for (_, kind, platform, _) in manifests {
        if kinds.iter().any(|k| k.kind == *kind) {
            continue;
        }
        let named: HashSet<Hex32> = manifests
            .iter()
            .filter(|m| m.1 == *kind)
            .flat_map(|m| m.3.iter().map(blocks::Pair::block))
            .collect();
        let of_kind = arrived.iter().filter(|(k, _, _)| k == kind);
        kinds.push(KindFetched {
            kind: *kind,
            platform: platform.clone(),
            named: named.len(),
            blocks: of_kind.clone().count(),
            bytes: of_kind.map(|(_, f, _)| f.bytes).sum(),
        });
    }
    kinds
}

/// B-75: a check's newest manifest as `open` answers it, and the commit its run named.
pub(crate) type Newest = (Option<Hex32>, Vec<blocks::Pair>, Option<String>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::BuildPlace;

    fn saved(repository: Option<&str>) -> Saved {
        Saved {
            schema: SCHEMA.into(),
            fetched_ms: 0,
            host: "https://api.example.com".into(),
            org: "acme".into(),
            repository: repository.map(str::to_string),
            policy: serde_json::from_value(serde_json::json!({
                "sharing": true, "keptDays": 30, "allowanceBytes": 0, "heldBytes": 0
            }))
            .unwrap(),
            found: Vec::new(),
            hints: Vec::new(),
            manifests: Vec::new(),
        }
    }

    fn place(host: &str, org: &str, answered: bool) -> BuildPlace {
        BuildPlace {
            host: host.into(),
            org: org.into(),
            answered,
        }
    }

    // covers: B-36
    #[test]
    fn a_fetch_saved_before_go_and_c_reads_as_crates_and_a_new_one_keeps_each_kind() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("build"));
        let row = serde_json::json!({
            "address": "11".repeat(32), "scope": "protected/1", "bytes": 3,
            "packSha256": "22".repeat(32), "outputs": "33".repeat(32), "costMs": 5,
            "class": "library"
        });
        let mut v1 = serde_json::to_value(saved(Some("github.com/acme/shop"))).unwrap();
        v1["schema"] = SCHEMA_V1.into();
        v1["fetchedMs"] = 1_800_000_000_000u64.into();
        v1["found"] = serde_json::json!([row]);
        v1.as_object_mut().unwrap().remove("manifests");
        prefetched::replace(&store, |folder| {
            std::fs::write(folder.join(prefetched::SAVED), v1.to_string())
        })
        .unwrap();
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_060);
        let (read, _) = Saved::load(&store, at).expect("a v1 fetch is read");
        assert_eq!(read.found.len(), 1);
        assert_eq!(read.found[0].kind, Kind::Rustc);
        assert!(read.manifests.is_empty());
        // A v2 row keeps its kind, and the `cc/1` manifests are kept, each pair once.
        let mut v2 = read.clone();
        v2.schema = SCHEMA.into();
        v2.found[0].kind = Kind::Cc;
        let pair = |a: u8, b: u8| blocks::Pair(Hex32([a; 32]), Hex32([b; 32]));
        let platform = "x86_64-linux-gnu".to_string();
        v2.manifests = saved_manifests(&[
            (
                None,
                Kind::Rustc,
                "x86_64-unknown-linux-gnu".into(),
                vec![pair(9, 9)],
            ),
            (
                None,
                Kind::Cc,
                platform.clone(),
                vec![pair(1, 2), pair(3, 4)],
            ),
            (
                Some(Hex32([5; 32])),
                Kind::Cc,
                platform.clone(),
                vec![pair(3, 4), pair(5, 6)],
            ),
        ]);
        assert_eq!(v2.manifests.len(), 1);
        assert_eq!(
            v2.manifests[0].pairs,
            vec![pair(1, 2), pair(3, 4), pair(5, 6)]
        );
        prefetched::replace(&store, |folder| {
            std::fs::write(
                folder.join(prefetched::SAVED),
                serde_json::to_vec(&v2).unwrap(),
            )
        })
        .unwrap();
        let (read, _) = Saved::load(&store, at).expect("a v2 fetch is read");
        assert_eq!(read.found[0].kind, Kind::Cc);
        assert_eq!(read.found[0].found.address, Hex32([0x11; 32]));
        assert_eq!(read.manifests[0].platform, platform);
        // Another schema is no fetch.
        let mut other = v1.clone();
        other["schema"] = "hushrun.build-prefetched/v9".into();
        prefetched::replace(&store, |folder| {
            std::fs::write(folder.join(prefetched::SAVED), other.to_string())
        })
        .unwrap();
        assert!(Saved::load(&store, at).is_none());
    }

    // covers: B-36
    #[test]
    fn a_fetch_serves_only_its_host_org_and_repository_while_the_backend_answered_nothing() {
        let shop = Some("github.com/acme/shop");
        let fetch = saved(shop);
        let here = place("https://api.example.com", "acme", false);
        assert!(fetch.serves(Some(&here), shop));
        assert!(!fetch.serves(Some(&here), Some("github.com/acme/other")));
        assert!(!fetch.serves(Some(&here), None));
        assert!(!fetch.serves(Some(&place("https://api.example.com", "beta", false)), shop));
        assert!(!fetch.serves(
            Some(&place("https://other.example.com", "acme", false)),
            shop
        ));
        // Any answer from the backend wins: sharing off, 401, 403.
        assert!(!fetch.serves(Some(&place("https://api.example.com", "acme", true)), shop));
        // A run that names no backend, or a fetch that names no repository, is no match.
        assert!(!fetch.serves(None, shop));
        assert!(!saved(None).serves(Some(&here), None));
    }
}
