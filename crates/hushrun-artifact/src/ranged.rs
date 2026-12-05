//! \[ADR 0195\] A large blob downloaded as several byte ranges at once: each range is written at
//! its place in one file as it arrives, a range whose answer breaks off is asked again from the
//! byte it reached, and the file is checked whole against the blob's digest. One stream from a
//! registry is often slower than the link: hushrun's builds a layer from many objects as it is
//! read, and several ranges read them at once.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use futures_util::future::try_join_all;
use hushrun_core::digest::Digest;
use sha2::{Digest as _, Sha256};

use crate::registry::{ArtifactError, Ranged, Registry, Repository};

/// The least bytes worth a range of their own: a blob under twice this comes in one request.
pub(crate) const PART_LEAST: u64 = 16 << 20;
/// The most ranges of one blob asked at once.
pub(crate) const PARTS_MOST: u64 = 8;
/// How many times a range is asked, each going on from the byte the one before reached.
const ATTEMPTS: usize = 3;

/// The ranges `size` bytes are asked in, `from..to` each, in order: one when it is under two
/// [`PART_LEAST`], else as many as fit, at most [`PARTS_MOST`], of about the same size.
pub(crate) fn parts(size: u64) -> Vec<(u64, u64)> {
    let count = (size / PART_LEAST).clamp(1, PARTS_MOST);
    let each = size.div_ceil(count).max(1);
    (0..count)
        .map(|i| (i * each, ((i + 1) * each).min(size)))
        .filter(|(from, to)| from < to)
        .collect()
}

/// What [`download`] made of the blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Downloaded {
    /// The file at `path` is the blob: its digest checked.
    Checked,
    /// The registry answers a range with the whole blob: what the file holds is no blob.
    Whole,
}

/// Downloads the blob `digest` of `repository`, `size` bytes as the manifest says, into the file
/// `path` as [`parts`] cuts it, every range at once. On an error, or [`Downloaded::Whole`], what
/// the file holds is no blob.
pub(crate) async fn download(
    registry: &dyn Registry,
    repository: &Repository,
    digest: &Digest,
    size: u64,
    path: &Path,
) -> Result<Downloaded, ArtifactError> {
    let io = |e: io::Error| ArtifactError::Invalid(format!("writing {}: {e}", path.display()));
    let file = File::create(path).map_err(io)?;
    file.set_len(size).map_err(io)?;
    let answers = try_join_all(
        parts(size)
            .into_iter()
            .map(|(from, to)| part(registry, repository, digest, &file, from, to)),
    )
    .await?;
    if answers.contains(&Ranged::Whole) {
        return Ok(Downloaded::Whole);
    }
    drop(file);
    let actual = hashed(path)
        .map_err(|e| ArtifactError::Invalid(format!("reading {}: {e}", path.display())))?;
    if actual != *digest {
        return Err(ArtifactError::DigestMismatch {
            what: repository.at_digest(digest),
            expected: digest.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(Downloaded::Checked)
}

/// Bytes `from..to` of the blob into `file` at their place: asked up to [`ATTEMPTS`] times while
/// the answer breaks off, each time from the byte the last one reached.
async fn part(
    registry: &dyn Registry,
    repository: &Repository,
    digest: &Digest,
    file: &File,
    from: u64,
    to: u64,
) -> Result<Ranged, ArtifactError> {
    let what = repository.at_digest(digest);
    let mut at = from;
    let mut broke = None;
    for _ in 0..ATTEMPTS {
        let start = at;
        let mut write = |bytes: &[u8]| -> Result<(), ArtifactError> {
            let end = at + bytes.len() as u64;
            if end > to {
                return Err(ArtifactError::Invalid(format!(
                    "{what}: more bytes than the range {from}-{} asked",
                    to - 1
                )));
            }
            write_at(file, bytes, at)
                .map_err(|e| ArtifactError::Invalid(format!("writing {what}: {e}")))?;
            at = end;
            Ok(())
        };
        let answer = registry
            .pull_blob_range(repository, digest, start, to, &mut write)
            .await;
        match answer {
            Ok(Ranged::Whole) => return Ok(Ranged::Whole),
            Ok(Ranged::Part) if at == to => return Ok(Ranged::Part),
            Ok(Ranged::Part) => {
                broke = Some(ArtifactError::Network(format!(
                    "{what}: the range {from}-{} ended at byte {at}",
                    to - 1
                )));
            }
            Err(e @ ArtifactError::Network(_)) => broke = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(broke.unwrap_or_else(|| ArtifactError::Network(format!("{what}: no answer"))))
}

/// The SHA-256 of the file at `path`.
fn hashed(path: &Path) -> io::Result<Digest> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(Digest::from_bytes(hasher.finalize().into()))
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, at)
}

#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8], mut at: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    while !bytes.is_empty() {
        let n = file.seek_write(bytes, at)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use hushrun_core::digest::Digest;
    use hushrun_testkit::http::{Reply, Request, Response, Server};

    use crate::credentials::DockerConfig;
    use crate::{ArtifactError, Artifacts, Manifest, OCI_MANIFEST, OciRegistry, Repository};

    /// How a fake registry answers a ranged GET of its blob.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Ranges {
        /// 206 with the bytes asked for.
        Answered,
        /// 200 with the whole blob, as a registry that knows no ranges does.
        Ignored,
        /// 206, but the first answer for each range's end is cut halfway.
        CutOnce,
        /// 206 with other bytes than the blob's.
        Corrupt,
    }

    /// A registry on the loopback that serves one blob, answering ranges as `ranges` says. Each
    /// GET of the blob waits a little, so that requests made at once overlap: the most at once,
    /// and every `Range` header asked (`None` for a GET of the whole), are kept.
    struct BlobRegistry {
        server: Server,
        blob: Arc<Vec<u8>>,
        asked: Arc<Mutex<Vec<Option<String>>>>,
        most_at_once: Arc<AtomicUsize>,
    }

    impl BlobRegistry {
        fn start(blob: Vec<u8>, ranges: Ranges) -> BlobRegistry {
            let blob = Arc::new(blob);
            let asked: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
            let most_at_once = Arc::new(AtomicUsize::new(0));
            let at_once = Arc::new(AtomicUsize::new(0));
            let cut: Arc<Mutex<BTreeMap<u64, ()>>> = Arc::default();
            let (held, log, most) = (blob.clone(), asked.clone(), most_at_once.clone());
            let server = Server::start(move |request: Request| {
                if request.path == "/v2/" {
                    return Reply::Send(Response::new(200));
                }
                if !request.path.contains("/blobs/sha256:") {
                    return Reply::Send(Response::new(404));
                }
                let range = request.header("range").map(str::to_string);
                log.lock().unwrap().push(range.clone());
                let now = at_once.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(150));
                at_once.fetch_sub(1, Ordering::SeqCst);
                let whole = Response::bytes(200, held.as_slice());
                let Some(range) = range.filter(|_| ranges != Ranges::Ignored) else {
                    return Reply::Send(whole);
                };
                let (a, b) = range
                    .strip_prefix("bytes=")
                    .and_then(|s| s.split_once('-'))
                    .unwrap();
                let from: u64 = a.parse().unwrap();
                let to: u64 = if b.is_empty() {
                    held.len() as u64
                } else {
                    b.parse::<u64>().unwrap() + 1
                };
                let mut body = held[from as usize..to as usize].to_vec();
                if ranges == Ranges::Corrupt {
                    body.iter_mut().for_each(|b| *b = !*b);
                }
                let part = Response::bytes(206, body).header(
                    "content-range",
                    format!("bytes {from}-{}/{}", to - 1, held.len()),
                );
                if ranges == Ranges::CutOnce && cut.lock().unwrap().insert(to, ()).is_none() {
                    return Reply::Cut(part);
                }
                Reply::Send(part)
            });
            BlobRegistry {
                server,
                blob,
                asked,
                most_at_once,
            }
        }

        fn repository(&self) -> Repository {
            Repository {
                host: self.server.addr().to_string(),
                path: "acme/shop".into(),
            }
        }

        fn artifacts(&self) -> Artifacts {
            let host = self.server.addr().to_string();
            Artifacts::with_registry(Arc::new(
                OciRegistry::new(DockerConfig::default(), vec![host]).unwrap(),
            ))
            .unwrap()
        }

        /// An image whose one layer is the blob.
        fn manifest(&self) -> Manifest {
            let json = serde_json::json!({
                "schemaVersion": 2,
                "mediaType": OCI_MANIFEST,
                "config": {
                    "mediaType": "application/vnd.oci.image.config.v1+json",
                    "digest": Digest::of(b"{}").to_string(),
                    "size": 2,
                },
                "layers": [{
                    "mediaType": "application/vnd.oci.image.layer.v1.tar",
                    "digest": Digest::of(&self.blob).to_string(),
                    "size": self.blob.len(),
                }],
            });
            Manifest {
                media_type: OCI_MANIFEST.into(),
                bytes: serde_json::to_vec(&json).unwrap(),
            }
        }

        fn pull(&self) -> Result<Vec<u8>, ArtifactError> {
            let dir = tempfile::tempdir().unwrap();
            let pulled = self.artifacts().pull_layers(
                &self.repository(),
                &self.manifest(),
                1 << 30,
                &dir.path().join("layers"),
            )?;
            Ok(std::fs::read(&pulled[0]).unwrap())
        }

        fn asked(&self) -> Vec<Option<String>> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[test]
    fn ranges_cover_a_blob_once_in_order() {
        use super::{PART_LEAST, PARTS_MOST, parts};
        assert!(parts(0).is_empty());
        assert_eq!(parts(5), [(0, 5)]);
        assert_eq!(parts(2 * PART_LEAST - 1), [(0, 2 * PART_LEAST - 1)]);
        for size in [2 * PART_LEAST, 136_838_656, 8 << 30, (40 << 20) + 5] {
            let cut = parts(size);
            assert!(
                cut.len() >= 2 && cut.len() as u64 <= PARTS_MOST,
                "{size}: {cut:?}"
            );
            assert_eq!(cut.first().unwrap().0, 0);
            assert_eq!(cut.last().unwrap().1, size);
            assert!(cut.windows(2).all(|w| w[0].1 == w[1].0), "{cut:?}");
        }
        assert_eq!(parts(136_838_656).len(), 8);
    }

    /// 40 MiB and a bit, of bytes that aren't all alike.
    fn big() -> Vec<u8> {
        (0..(40usize << 20) + 5).map(|i| (i % 251) as u8).collect()
    }

    // covers: B-240
    #[test]
    fn a_large_layer_comes_down_in_ranges_at_once_and_is_checked_whole() {
        let fake = BlobRegistry::start(big(), Ranges::Answered);
        assert_eq!(fake.pull().unwrap(), *fake.blob);
        let asked = fake.asked();
        assert!(asked.len() >= 2, "{asked:?}");
        assert!(asked.iter().all(Option::is_some), "{asked:?}");
        assert!(fake.most_at_once.load(Ordering::SeqCst) >= 2, "{asked:?}");
    }

    // covers: B-240
    #[test]
    fn a_small_layer_comes_down_in_one_request() {
        let fake = BlobRegistry::start(vec![9u8; 4096], Ranges::Answered);
        assert_eq!(fake.pull().unwrap(), vec![9u8; 4096]);
        assert_eq!(fake.asked(), [None]);
    }

    // covers: B-240
    #[test]
    fn a_registry_that_answers_a_range_whole_still_gives_the_layer() {
        let fake = BlobRegistry::start(big(), Ranges::Ignored);
        assert_eq!(fake.pull().unwrap(), *fake.blob);
        // The whole, asked once without a range, after the ranges answered whole.
        assert_eq!(fake.asked().last(), Some(&None));
    }

    // covers: B-240
    #[test]
    fn a_range_cut_short_is_asked_again_from_where_it_stopped() {
        let fake = BlobRegistry::start(big(), Ranges::CutOnce);
        assert_eq!(fake.pull().unwrap(), *fake.blob);
        let asked = fake.asked();
        // No download of the whole: each range went on from the byte its cut answer reached.
        assert!(asked.iter().all(Option::is_some), "{asked:?}");
        let starts: Vec<u64> = asked
            .iter()
            .flatten()
            .map(|r| {
                r["bytes=".len()..]
                    .split('-')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect();
        // Each range twice (cut, then the rest), and never the same byte asked twice.
        assert!(starts.len() >= 4, "{asked:?}");
        let distinct: std::collections::BTreeSet<u64> = starts.iter().copied().collect();
        assert_eq!(distinct.len(), starts.len(), "{asked:?}");
    }

    // covers: B-240
    #[test]
    fn ranges_that_arent_the_layer_are_never_kept() {
        // Ranges of other bytes: the layer is downloaded again whole, and that one is checked.
        let fake = BlobRegistry::start(big(), Ranges::Corrupt);
        assert_eq!(fake.pull().unwrap(), *fake.blob);
        let asked = fake.asked();
        assert_eq!(asked.last(), Some(&None), "{asked:?}");
        assert!(asked.len() >= 3, "{asked:?}");
    }
}
