//! \[ADR 0143\] `hushrun build pull` (B-240): puts the repository's newest baked store where a run
//! reads one, for a sandbox whose image is fixed. It downloads the image the backend's registry
//! keeps for the repository and this platform (`<registry host>/<org>/<name>:hushrun-<platform>-latest`,
//! B-70), with a pull token (`HUSHRUN_REGISTRY_TOKEN`), the backend's credential here, or nothing
//! for a public repository; unpacks the store its layers hold under `hushrun/` into a folder beside
//! the destination; checks it (B-63's names and bytes, and, when `hushrun.yaml` names signers of
//! baked stores, its signature, B-67); and only then swaps it into place: `HUSHRUN_BUILD_LOWER`, or
//! `/hushrun`. A store that doesn't check out replaces nothing. Each run still verifies the store
//! as it begins, as it does any baked store.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use anyhow::anyhow;

use hushrun_build::baked::{self, Baked, Depth};
use hushrun_core::blocks::image::{self as tags, STORE_ROOT};

use crate::cli::{BuildPullArgs, GlobalOpts};
use crate::exit::{CmdResult, Exit, Failure};

/// The most bytes one layer may have: 8 GiB.
pub(crate) const MOST_LAYER: u64 = 8 << 30;

/// This machine's platform, in a tag's words (`linux-x64`).
pub(crate) fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "apple-darwin",
        "windows" => "pc-windows",
        os => os,
    };
    baked::platform_of(&format!("{}-unknown-{os}", std::env::consts::ARCH))
}

/// A registry to pull from, connected with the credential [`image_and_credential`] settled.
pub(crate) struct Source {
    pub(crate) image: hushrun_artifact::Repository,
    pub(crate) artifacts: hushrun_artifact::Artifacts,
    /// The credential is a session, which reads results and not the registry.
    session: bool,
}

impl Source {
    /// Connects to `image`'s registry with `credential`; with none for a host that isn't
    /// hushrun's registry, docker's credentials for it, as `bake --oci` reads them.
    pub(crate) fn connect(
        image: hushrun_artifact::Repository,
        credential: hushrun_artifact::credentials::Credential,
        insecure: bool,
    ) -> Result<Source, String> {
        use hushrun_artifact::credentials::{Credential, DockerConfig};
        let mut insecure_registries = Vec::new();
        if insecure {
            insecure_registries.push(image.host.clone());
        }
        // A session reads results, not the registry: said plainly when the registry refuses one.
        let session = matches!(&credential, Credential::Basic { password, .. }
            if password.starts_with(crate::session::PREFIX));
        // Another registry, with no hushrun credential for it: docker's, as `bake --oci` reads
        // them.
        let theirs = matches!(credential, Credential::Anonymous)
            && image.host != crate::hosted::registry_host(&crate::hosted::origin());
        let (docker, credentials) = if theirs {
            (DockerConfig::load().map_err(|e| e.to_string())?, Vec::new())
        } else {
            (
                DockerConfig::default(),
                vec![(image.host.clone(), credential)],
            )
        };
        let artifacts = hushrun_artifact::Artifacts::connect_with(
            docker,
            &hushrun_artifact::Options {
                insecure_registries,
                credentials,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Source {
            image,
            artifacts,
            session,
        })
    }

    /// What a refusal of `<image>:<tag>` says.
    pub(crate) fn refused(&self, tag: &str, e: hushrun_artifact::ArtifactError) -> String {
        let image = &self.image;
        if self.session && matches!(e, hushrun_artifact::ArtifactError::Denied { .. }) {
            return format!(
                "{image}:{tag}: this sandbox holds a session, which reads results and not the registry: set HUSHRUN_REGISTRY_TOKEN to a pull token an owner or admin makes for this repository"
            );
        }
        format!("{image}:{tag}: {e}")
    }

    /// The manifest `tag` names; `None` when it names nothing.
    pub(crate) fn tagged(&self, tag: &str) -> Result<Option<hushrun_artifact::Manifest>, String> {
        self.artifacts
            .tagged(&self.image, tag)
            .map_err(|e| self.refused(tag, e))
    }

    /// B-240, K-15: downloads the layers of `manifest` (what `tag` named) beside `dest`, unpacks
    /// what `unpack` takes of each into a folder there, and hands `check` the store's folder in
    /// it. Only when `check` passes does the store replace `dest`, by renames. Nothing is left
    /// behind either way. The bytes downloaded, what `check` said, and how many layers were
    /// already on disk.
    ///
    /// \[ADR 0191\] A layer `dest` was unpacked from, as this machine's record of the last pull
    /// there says, isn't downloaded: its files are linked from `dest` (copied where a link can't
    /// be made). `check` reads every byte all the same; a store that doesn't pass it so is pulled
    /// again whole, downloading every layer.
    pub(crate) fn pull_into<T>(
        &self,
        tag: &str,
        manifest: &hushrun_artifact::Manifest,
        dest: &Path,
        unpack: &Unpack<'_>,
        check: impl Fn(&Path) -> Result<T, String>,
    ) -> Result<(u64, T, usize), String> {
        let image = &self.image;
        // Unpacked beside the destination, so the swap is a rename on one file system; the
        // layers go to files there as they arrive, and each goes once it is unpacked.
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        let name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| unpack.root.into());
        fs::create_dir_all(&parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
        let staging = parent.join(format!(".{name}.pull-{}", std::process::id()));
        let downloads = parent.join(format!(".{name}.layers-{}", std::process::id()));
        let clean = || {
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_dir_all(&downloads);
        };
        let served = hushrun_artifact::Artifacts::layers(image, manifest)
            .map_err(|e| self.refused(tag, e))?;
        let record = pulled::read(dest);
        let attempt = |carry: bool| -> Result<(u64, T, pulled::Record), String> {
            clean();
            let mut downloaded = 0;
            let mut layers = Vec::new();
            for (digest, size) in &served {
                if carry
                    && let Some(files) = record.as_ref().and_then(|r| r.files_of(digest))
                    && pulled::carry(dest, &staging, unpack.root, files).is_ok()
                {
                    layers.push(pulled::Layer {
                        digest: digest.to_string(),
                        files: files.to_vec(),
                        carried: true,
                    });
                    continue;
                }
                let layer = downloads.join(digest.hex());
                self.artifacts
                    .pull_layer(image, digest, *size, MOST_LAYER, &layer)
                    .map_err(|e| self.refused(tag, e))?;
                downloaded += fs::metadata(&layer).map(|m| m.len()).unwrap_or(0);
                let file = fs::File::open(&layer)
                    .map_err(|e| format!("reading {}: {e}", layer.display()))?;
                let files = untar(io::BufReader::new(file), &staging, unpack)
                    .map_err(|e| format!("unpacking {image}:{tag}: {e}"))?;
                let _ = fs::remove_file(&layer);
                layers.push(pulled::Layer {
                    digest: digest.to_string(),
                    files: files
                        .iter()
                        .map(|f| f.to_string_lossy().into_owned())
                        .collect(),
                    carried: false,
                });
            }
            let said = check(&staging.join(unpack.root))?;
            Ok((downloaded, said, pulled::Record::new(dest, layers)))
        };
        let result = match attempt(true) {
            Err(why) if record.is_some() => {
                tracing::debug!(
                    "a pull from the layers on disk didn't check out ({why}): pulling it whole"
                );
                attempt(false)
            }
            result => result,
        };
        let (downloaded, said, record) = match result {
            Ok(done) => done,
            Err(why) => {
                clean();
                return Err(why);
            }
        };
        let carried = record.layers.iter().filter(|l| l.carried).count();
        let swapped = swap(&staging.join(unpack.root), dest)
            .map_err(|e| format!("putting it at {}: {e}", dest.display()));
        clean();
        swapped?;
        pulled::write(&record);
        Ok((downloaded, said, carried))
    }
}

/// \[ADR 0191\] This machine's record of the last pull into a folder: each layer of the image it
/// came from, by digest, with the files and links it unpacked there. One home, `<cache
/// dir>/pulled/<the folder's SHA-256>.json`, written whole after a pull swapped the store in;
/// never trusted for bytes, which the store's check reads.
pub(crate) mod pulled {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Serialize};

    const SCHEMA: &str = "hushrun.pulled/v1";

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub(crate) struct Layer {
        pub(crate) digest: String,
        /// From the image's root, as the layer holds them.
        pub(crate) files: Vec<String>,
        /// Linked from the folder this pull replaced, not downloaded: said, never kept.
        #[serde(skip)]
        pub(crate) carried: bool,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub(crate) struct Record {
        schema: String,
        dest: PathBuf,
        pub(crate) layers: Vec<Layer>,
    }

    impl Record {
        pub(crate) fn new(dest: &Path, layers: Vec<Layer>) -> Record {
            Record {
                schema: SCHEMA.to_string(),
                dest: absolute(dest),
                layers,
            }
        }

        /// The files of the layer `digest`, when the folder came from it.
        pub(crate) fn files_of(&self, digest: &hushrun_core::digest::Digest) -> Option<&[String]> {
            let digest = digest.to_string();
            self.layers
                .iter()
                .find(|layer| layer.digest == digest)
                .map(|layer| layer.files.as_slice())
        }
    }

    fn absolute(dest: &Path) -> PathBuf {
        std::path::absolute(dest).unwrap_or_else(|_| dest.to_path_buf())
    }

    fn path_of(dest: &Path) -> Option<PathBuf> {
        let cache = crate::context::cache_dir()?;
        let id = hushrun_core::digest::Digest::of(absolute(dest).to_string_lossy().as_bytes());
        Some(cache.join("pulled").join(format!("{}.json", id.hex())))
    }

    /// The record of the last pull into `dest`, when there is one that reads and is of `dest`.
    pub(crate) fn read(dest: &Path) -> Option<Record> {
        let bytes = fs::read(path_of(dest)?).ok()?;
        serde_json::from_slice::<Record>(&bytes)
            .ok()
            .filter(|record| record.schema == SCHEMA && record.dest == absolute(dest))
    }

    /// Writes `record` whole, through a temporary file and a rename. A record that can't be
    /// written costs the next pull its downloads, nothing more.
    pub(crate) fn write(record: &Record) {
        let Some(path) = path_of(&record.dest) else {
            return;
        };
        let written = (|| -> io::Result<()> {
            let dir = path.parent().unwrap_or(Path::new("."));
            fs::create_dir_all(dir)?;
            let temp = crate::outbox::temp_in(dir, "pulled");
            let done = fs::write(&temp, serde_json::to_vec(record)?)
                .and_then(|()| fs::rename(&temp, &path));
            if done.is_err() {
                let _ = fs::remove_file(&temp);
            }
            done
        })();
        if let Err(err) = written {
            tracing::debug!("the pull's record wasn't kept: {err}");
        }
    }

    /// Puts each of `files` (from the image's root, under `root`) of the folder `dest` into
    /// `staging` at the same place: a hard link, else a copy; a symbolic link made again. Any
    /// that is missing or isn't under `root` fails it, and the layer is downloaded.
    pub(crate) fn carry(
        dest: &Path,
        staging: &Path,
        root: &str,
        files: &[String],
    ) -> io::Result<()> {
        let missing = || io::Error::new(io::ErrorKind::NotFound, "a file of the layer");
        for file in files {
            let relative = super::safe(file).ok_or_else(missing)?;
            let inside = relative.strip_prefix(root).map_err(|_| missing())?;
            let from = dest.join(inside);
            let to = staging.join(&relative);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&to).is_ok() {
                fs::remove_file(&to)?;
            }
            let meta = fs::symlink_metadata(&from)?;
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&from)?;
                super::make_link(&target.to_string_lossy(), &to)?;
            } else if meta.is_file() {
                if fs::hard_link(&from, &to).is_err() {
                    fs::copy(&from, &to)?;
                }
            } else {
                return Err(missing());
            }
        }
        Ok(())
    }
}

pub fn run(global: &GlobalOpts, args: &BuildPullArgs) -> CmdResult {
    let failed = |why: String| Failure::new(Exit::Unexpected, anyhow!("build pull: {why}"));
    let usage = |why: String| Failure::new(Exit::Usage, anyhow!("build pull: {why}"));
    let dest = args
        .to
        .clone()
        .or_else(|| baked::named(&|name| hushrun_ci::var_os(name)))
        .unwrap_or_else(|| PathBuf::from(baked::DEFAULT_LOWER));
    let root = crate::cmd::login::repository_root(global);
    let (image, credential) = image_and_credential(
        args.image.as_deref(),
        "--image",
        root.as_deref(),
        &[PULL_TOKEN],
    )
    .map_err(usage)?;
    let tag = args
        .tag
        .clone()
        .unwrap_or_else(|| tags::latest_tag(&args.platform.clone().unwrap_or_else(platform)));
    let source = Source::connect(image, credential, args.insecure).map_err(failed)?;
    let image = &source.image;
    let Some(manifest) = source.tagged(&tag).map_err(failed)? else {
        return Err(Failure::new(
            Exit::NotPublished,
            anyhow!(
                "build pull: {image} has no {tag}: no baked store of this repository for this platform yet"
            ),
        ));
    };
    let label = source
        .artifacts
        .label(image, &manifest)
        .map_err(|e| failed(source.refused(&tag, e)))?;
    let mut pulled = Pulled {
        image: image.to_string(),
        tag: tag.clone(),
        digest: manifest.digest().to_string(),
        manifest: label.as_ref().map(|l| l.manifest.clone()),
        platform: label.as_ref().map(|l| l.platform.clone()),
        to: dest.clone(),
        state: State::Resolved,
        downloaded: 0,
        signer: None,
        carried: 0,
    };
    if args.resolve {
        return said(global, &pulled);
    }
    // B-240: the destination holds this store already: the image's label names the manifest its
    // `baked.json` has, and it passes the check a run makes as it begins.
    if !args.force
        && let Some(manifest) = &pulled.manifest
        && holds(&dest, manifest)
    {
        pulled.state = State::AlreadyThere;
        return said(global, &pulled);
    }
    let unpack = Unpack {
        root: STORE_ROOT,
        modes_and_links: None,
    };
    let (downloaded, signer, carried) = source
        .pull_into(&tag, &manifest, &dest, &unpack, |store| {
            let baked = Baked::read(store).map_err(|why| format!("{tag}: {}", why.0))?;
            baked::check_contents(store, Some(&baked), Depth::Bytes)
                .map_err(|why| format!("{tag}: {why}"))?;
            signature(global, store, args.require_signed, &dest)
        })
        .map_err(failed)?;
    pulled.state = State::Pulled;
    pulled.downloaded = downloaded;
    pulled.signer = signer;
    pulled.carried = carried;
    said(global, &pulled)
}

/// What a pull did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Pulled,
    AlreadyThere,
    Resolved,
}

/// What a pull read: the image, its tag, the digest the tag names, the store's manifest and
/// platform (from the image's label), where the store goes, and what it did.
struct Pulled {
    image: String,
    tag: String,
    digest: String,
    manifest: Option<String>,
    platform: Option<String>,
    to: PathBuf,
    state: State,
    downloaded: u64,
    /// Who signed the store, when `hushrun.yaml` names signers; `None` when it names none.
    signer: Option<String>,
    /// \[ADR 0191\] Layers already on disk, linked and not downloaded.
    carried: usize,
}

/// Whether `dest` holds the store whose manifest identity is `manifest`: its `baked.json` says so,
/// and it passes B-63's check by names, as a run checks a store when it begins.
fn holds(dest: &Path, manifest: &str) -> bool {
    Baked::read(dest).is_ok_and(|baked| {
        baked.manifest.to_string() == manifest
            && baked::check_contents(dest, Some(&baked), Depth::Names).is_ok()
    })
}

/// Says what happened: a line on stderr (the reference on stdout for `--resolve`), and with
/// `--format json` `hushrun.build-pull/v1` on stdout; on GitHub Actions, the step's outputs.
fn said(global: &GlobalOpts, pulled: &Pulled) -> CmdResult {
    use crate::output::Format;
    let (image, tag, digest, to) = (
        &pulled.image,
        &pulled.tag,
        &pulled.digest,
        pulled.to.display(),
    );
    let mut outputs = crate::output::Outputs::new();
    outputs.set("hushrun-image-digest", digest);
    outputs.set(
        "hushrun-manifest",
        pulled.manifest.clone().unwrap_or_default(),
    );
    crate::ci::Ci::from_process(global)
        .outputs(&outputs)
        .map_err(|e| anyhow!("build pull: writing the GitHub step outputs: {e}"))?;
    let json = global.format == Format::Json;
    if json {
        let mut value = serde_json::json!({
            "schema": "hushrun.build-pull/v1",
            "image": image,
            "tag": tag,
            "digest": digest,
            "manifest": pulled.manifest,
            "platform": pulled.platform,
            "state": match pulled.state {
                State::Pulled => "pulled",
                State::AlreadyThere => "already_there",
                State::Resolved => "resolved",
            },
        });
        if pulled.state != State::Resolved {
            value["to"] = to.to_string().into();
            value["downloaded_bytes"] = pulled.downloaded.into();
            value["layers_on_disk"] = pulled.carried.into();
            value["signature"] = if pulled.signer.is_some() {
                "named"
            } else {
                "not_checked"
            }
            .into();
            value["signed_by"] = pulled.signer.clone().into();
        }
        crate::output::print_json(&value)?;
    }
    match pulled.state {
        State::Resolved if !json => crate::output::print(&format!("{image}@{digest}\n"))?,
        State::Resolved => {}
        _ if global.quiet > 0 => {}
        State::AlreadyThere => {
            eprintln!(
                "hushrun: {to} holds {image}:{tag} ({digest}) already: nothing was downloaded"
            )
        }
        State::Pulled => {
            let trust = match &pulled.signer {
                Some(signer) => format!("signed by {signer}"),
                None => UNSIGNED.to_string(),
            };
            eprintln!("hushrun: pulled {image}:{tag} ({digest}) into {to}: {trust}")
        }
    }
    Ok(Exit::Ok)
}

/// What the line says of a store when `hushrun.yaml` names no signer of baked stores.
const UNSIGNED: &str = "hushrun.yaml names no signer of baked stores, so a run reuses it as the backend vouches, or with HUSHRUN_BUILD_LOWER_UNTRUSTED=1";

/// The variable that holds a pull token for `build pull` (B-240).
pub(crate) const PULL_TOKEN: &str = "HUSHRUN_REGISTRY_TOKEN";

/// The image to pull and the credential to pull it with: `given` (named by `--image`, or by a
/// variable `flag` names), else the repository's on its backend's registry; a pull token (the
/// first of `tokens` that is set and not empty), else the backend's credential here, else none.
pub(crate) fn image_and_credential(
    given: Option<&str>,
    flag: &str,
    root: Option<&Path>,
    tokens: &[&'static str],
) -> Result<
    (
        hushrun_artifact::Repository,
        hushrun_artifact::credentials::Credential,
    ),
    String,
> {
    use hushrun_artifact::credentials::Credential;
    let basic = |token: String| Credential::Basic {
        username: "hushrun".into(),
        password: token,
    };
    let pull_token = tokens.iter().find_map(|&name| {
        hushrun_ci::var(name)
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .map(|t| (name, t))
    });
    let backend = match crate::results::Backend::select(root) {
        Ok(crate::results::Selection::On(backend)) => Some(backend),
        _ => None,
    };
    let image = match given {
        Some(image) => {
            hushrun_artifact::Repository::parse(image.trim()).map_err(|e| e.to_string())?
        }
        None => {
            let base = backend.as_ref().and_then(|b| b.build_place()).ok_or_else(|| {
                format!(
                    "no backend names this repository's registry: pass {flag} <host>/<org>/<name>"
                )
            })?;
            let unnamed = || format!("this repository has no name the registry takes: pass {flag}");
            let repository = root
                .and_then(crate::cmd::setup::repository_id)
                .ok_or_else(unnamed)?;
            let name =
                hushrun_core::blocks::publish::image_name(&repository).ok_or_else(unnamed)?;
            let host = crate::hosted::registry_host(&base.host);
            hushrun_artifact::Repository::parse(&format!("{host}/{}/{name}", base.org))
                .map_err(|e| e.to_string())?
        }
    };
    // C-13: the environment's secret goes where someone named, never to a registry a
    // repository's file chose: `--image`, hushrun's own registry, or the registry of a backend the
    // environment names.
    let env_named = matches!(
        backend.as_ref().map(|b| b.place()),
        Some(crate::results::Place::Server {
            named_by: crate::results::NamedBy::Environment | crate::results::NamedBy::Agent,
            ..
        })
    );
    let hushruns = image.host == crate::hosted::registry_host(&crate::hosted::origin());
    if let Some((name, token)) = pull_token {
        if given.is_some() || hushruns || env_named {
            return Ok((image, basic(token)));
        }
        return Err(format!(
            "{name} goes only to a registry someone named, and {} is named by this repository's files: pass {flag} {image}, or set HUSHRUN_BACKEND",
            image.host
        ));
    }
    // The backend's own credential goes only to its own registry.
    let token = backend
        .as_ref()
        .and_then(|b| b.build_access())
        .and_then(|access| {
            let registry = crate::hosted::registry_host(&access.host);
            match access.credential {
                Some(crate::results::BuildCredential::Token(token)) if registry == image.host => {
                    Some(token)
                }
                _ => None,
            }
        });
    Ok((image, token.map_or(Credential::Anonymous, basic)))
}

/// B-67: who signed the store, checked when `hushrun.yaml` names signers of baked stores: one
/// that doesn't verify is refused. Without signers, `None`, which a run then reads as B-63 says,
/// unless `required` (`--require-signed`), which refuses it and leaves `dest` as it was.
fn signature(
    global: &GlobalOpts,
    store: &Path,
    required: bool,
    dest: &Path,
) -> Result<Option<String>, String> {
    use crate::context::{Content, Source};
    let signers = Content::open(global, Source::Repo(hushrun_vcs::Snapshot::Worktree))
        .ok()
        .and_then(|content| content.policy().ok().map(|p| p.build_baked.clone()));
    match signers {
        Some(trust) if !trust.signers.is_empty() => {
            let root =
                crate::cmd::build_relay::bake_image::run_root(&|name| hushrun_ci::var_os(name));
            let verified = crate::cmd::build_relay::bake_image::verify_store(
                store,
                &trust.signers,
                root.as_ref(),
            )
            .map_err(|why| format!("its signature doesn't verify: {why}"))?;
            Ok(Some(verified.signer.to_string()))
        }
        _ if required => Err(format!(
            "hushrun.yaml names no signer of baked stores, and --require-signed was given: {} is as it was. hushrun init --bake prints the lines to add",
            dest.display()
        )),
        _ => Ok(None),
    }
}

/// Puts `from` at `to`: what was there goes aside, then away.
pub(crate) fn swap(from: &Path, to: &Path) -> io::Result<()> {
    let aside = to.with_extension(format!("old-{}", std::process::id()));
    let had = to.exists();
    if had {
        fs::rename(to, &aside)?;
    }
    if let Err(err) = fs::rename(from, to) {
        if had {
            let _ = fs::rename(&aside, to);
        }
        return Err(err);
    }
    if had {
        let _ = fs::remove_dir_all(&aside);
    }
    Ok(())
}

/// Whether a link at a path (from the image's root) to a target may be kept.
pub(crate) type KeepsLink<'a> = &'a dyn Fn(&Path, &str) -> bool;

/// What [`untar`] takes of a layer.
pub(crate) struct Unpack<'a> {
    /// The folder at the image's root that holds the store: only entries under it are taken.
    pub(crate) root: &'a str,
    /// \[K-15\] A package store's: a file keeps whether its owner may run it (`0755`, else
    /// `0644`), and a link is kept where this says its target (the second argument) may be from
    /// its path (the first, from the image's root). Links are made after every file and folder,
    /// and never through another link. `None`: every file `0644`, and a link stops the unpack.
    pub(crate) modes_and_links: Option<KeepsLink<'a>>,
}

/// Unpacks the tar read from `from` into `into`, a file at a time: regular files and folders
/// under `unpack.root` only (and links where `unpack` keeps them), with no `..`, no absolute path
/// and nothing else (hard links, devices); ustar's prefix, GNU's long names and PAX's `path` read.
/// The files and links it made, from the image's root. \[ADR 0191\] A file it writes over is
/// removed first, never written through: it may be a link to another store's file.
pub(crate) fn untar(
    mut from: impl io::Read,
    into: &Path,
    unpack: &Unpack<'_>,
) -> io::Result<Vec<PathBuf>> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_string());
    let mut links: Vec<(PathBuf, String)> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    // A long name or a PAX header is read whole, and none is larger than this.
    const MOST_HEADER: u64 = 1 << 20;
    let mut long_name: Option<String> = None;
    let mut header = [0u8; 512];
    loop {
        match read_block(&mut from, &mut header)? {
            false => break,
            true if header.iter().all(|b| *b == 0) => break,
            true => {}
        }
        let field = |from: usize, len: usize| {
            let raw = &header[from..from + len];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(len);
            String::from_utf8_lossy(&raw[..end]).into_owned()
        };
        let size = u64::from_str_radix(field(124, 12).trim(), 8).map_err(|_| bad("a size"))?;
        let padding = size.div_ceil(512) * 512 - size;
        let kind = header[156];
        let mut data = io::Read::take(&mut from, size);
        let name = match long_name.take() {
            Some(name) => name,
            None => {
                let prefix = field(345, 155);
                let name = field(0, 100);
                if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                }
            }
        };
        let small = |data: &mut dyn io::Read| -> io::Result<Vec<u8>> {
            if size > MOST_HEADER {
                return Err(bad("a header larger than 1 MiB"));
            }
            let mut bytes = Vec::new();
            data.read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let relative = match kind {
            // GNU's long name, for the next entry.
            b'L' => {
                let bytes = small(&mut data)?;
                long_name = Some(
                    String::from_utf8_lossy(&bytes)
                        .trim_end_matches('\0')
                        .to_string(),
                );
                None
            }
            // PAX: its `path`, for the next entry; the rest isn't read.
            b'x' => {
                long_name = pax_path(&small(&mut data)?);
                None
            }
            b'g' => None,
            _ => {
                let relative = safe(&name).ok_or_else(|| bad("a path outside the store"))?;
                // Anything else the image holds isn't the store's.
                (relative.components().next().map(|c| c.as_os_str()) == Some(unpack.root.as_ref()))
                    .then_some(relative)
            }
        };
        match (kind, relative) {
            (b'0' | 0, Some(relative)) => {
                let path = into.join(&relative);
                if let Some(parent) = path.parent() {
                    make_dirs(parent)?;
                }
                if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_dir()) {
                    fs::remove_file(&path)?;
                }
                let mut file = fs::File::create(&path)?;
                io::copy(&mut data, &mut file)?;
                made.push(relative);
                // Whatever the umask: a baked store others could write isn't one (B-63, K-11).
                let runs = unpack.modes_and_links.is_some()
                    && u32::from_str_radix(field(100, 8).trim(), 8).is_ok_and(|m| m & 0o100 != 0);
                set_mode(&path, if runs { 0o755 } else { 0o644 })?;
            }
            (b'5', Some(relative)) => make_dirs(&into.join(relative))?,
            (b'2', Some(relative)) => {
                let target = field(157, 100);
                match unpack.modes_and_links {
                    Some(keeps) if keeps(&relative, &target) => links.push((relative, target)),
                    Some(_) => return Err(bad("a link out of its part")),
                    None => return Err(bad("an entry that is neither a file nor a folder")),
                }
            }
            (_, Some(_)) => return Err(bad("an entry that is neither a file nor a folder")),
            (_, None) => {}
        }
        // What wasn't read (an entry that isn't the store's), then the padding.
        io::copy(&mut data, &mut io::sink())?;
        if data.limit() > 0 {
            return Err(bad("a file runs past the layer"));
        }
        let skipped = io::copy(&mut io::Read::take(&mut from, padding), &mut io::sink())?;
        if skipped < padding {
            return Err(bad("a file runs past the layer"));
        }
    }
    // K-15: the links last, so no file is ever written through one, and none made through
    // another: each folder above a link is a folder, and nothing is at the link's path yet.
    for (relative, target) in links {
        let path = into.join(&relative);
        let mut above = into.to_path_buf();
        let parents: Vec<_> = relative.components().collect();
        for part in &parents[..parents.len().saturating_sub(1)] {
            above.push(part);
            match fs::symlink_metadata(&above) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(bad("a link under another link"));
                }
                _ => {}
            }
        }
        if let Some(parent) = path.parent() {
            make_dirs(parent)?;
        }
        if fs::symlink_metadata(&path).is_ok() {
            return Err(bad("a link where an entry is already"));
        }
        make_link(&target, &path)?;
        made.push(relative);
    }
    Ok(made)
}

#[cfg(unix)]
fn make_link(target: &str, path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(not(unix))]
fn make_link(_target: &str, _path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "a package store's links are made only on Unix",
    ))
}

/// Reads one 512-byte block; `false` at the end of the layer, an error part of the way in.
fn read_block(from: &mut impl io::Read, block: &mut [u8; 512]) -> io::Result<bool> {
    let mut read = 0;
    while read < block.len() {
        match from.read(&mut block[read..]) {
            Ok(0) if read == 0 => return Ok(false),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a header runs past the layer",
                ));
            }
            Ok(n) => read += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

/// `path` and its missing parents, each `0755` whatever the umask.
fn make_dirs(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        make_dirs(parent)?;
    }
    match fs::create_dir(path) {
        Ok(()) => set_mode(path, 0o755),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// A PAX extended header's `path`.
fn pax_path(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    text.lines().find_map(|line| {
        let (_, record) = line.split_once(' ')?;
        record.strip_prefix("path=").map(str::to_string)
    })
}

/// `name` as a relative path with no `..`, root or prefix; `None` otherwise.
fn safe(name: &str) -> Option<PathBuf> {
    let path = Path::new(name.trim_start_matches("./"));
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: Unpack<'static> = Unpack {
        root: STORE_ROOT,
        modes_and_links: None,
    };

    /// A ustar entry: its header and data, padded.
    fn entry(name: &str, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..name.len().min(100)].copy_from_slice(&name.as_bytes()[..name.len().min(100)]);
        header[100..107].copy_from_slice(b"0000644");
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        let mut out = header.to_vec();
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out
    }

    // covers: B-240
    #[test]
    fn a_layer_unpacks_the_store_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let long = format!("hushrun/hints/{}/{}", "a".repeat(64), "b".repeat(64));
        let mut tar = Vec::new();
        tar.extend(entry("hushrun/", b'5', b""));
        tar.extend(entry("hushrun/baked.json", b'0', b"{}"));
        tar.extend(entry("././@LongLink", b'L', long.as_bytes()));
        tar.extend(entry("ignored", b'0', b"hint"));
        tar.extend(entry("etc/passwd", b'0', b"not the store's"));
        tar.extend([0u8; 1024]);
        untar(&tar[..], dir.path(), &BUILD).unwrap();
        assert_eq!(
            fs::read(dir.path().join("hushrun/baked.json")).unwrap(),
            b"{}"
        );
        assert_eq!(fs::read(dir.path().join(&long)).unwrap(), b"hint");
        assert!(!dir.path().join("etc").exists());
        // A path out of the folder, or a link, stops it.
        for bad in [
            entry("hushrun/../../x", b'0', b"x"),
            entry("/hushrun/x", b'0', b"x"),
            entry("hushrun/link", b'2', b""),
        ] {
            assert!(untar(&bad[..], dir.path(), &BUILD).is_err());
        }
        // A layer that ends part of the way into an entry, or a header, stops it.
        let file = entry("hushrun/cut", b'0', &[7; 600]);
        assert!(untar(&file[..700], dir.path(), &BUILD).is_err());
        assert!(untar(&file[..100], dir.path(), &BUILD).is_err());
        assert!(untar(&file[..], dir.path(), &BUILD).is_ok());
        assert_eq!(fs::read(dir.path().join("hushrun/cut")).unwrap(), [7; 600]);
        assert_eq!(
            pax_path(b"30 path=hushrun/a/very/long/name\n"),
            Some("hushrun/a/very/long/name".into())
        );
        assert!(platform().contains('-'));
    }

    // covers: B-240
    #[test]
    fn a_swap_leaves_the_old_store_when_the_new_cant_go_in() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("hushrun");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("old"), b"old").unwrap();
        let from = dir.path().join("new");
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("baked.json"), b"new").unwrap();
        swap(&from, &to).unwrap();
        assert_eq!(fs::read(to.join("baked.json")).unwrap(), b"new");
        assert!(!to.join("old").exists());
        // From nowhere: what was there stays.
        assert!(swap(&dir.path().join("missing"), &to).is_err());
        assert_eq!(fs::read(to.join("baked.json")).unwrap(), b"new");
    }

    // covers: K-15
    #[test]
    fn a_file_unpacked_over_a_linked_one_never_writes_through_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let staging = dir.path().join("staging");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(staging.join("hushrun")).unwrap();
        fs::write(old.join("baked.json"), b"the old store's").unwrap();
        // ADR 0191: a layer on disk is linked from the store it replaces.
        fs::hard_link(old.join("baked.json"), staging.join("hushrun/baked.json")).unwrap();
        let mut tar = Vec::new();
        tar.extend(entry("hushrun/baked.json", b'0', b"{}"));
        tar.extend([0u8; 1024]);
        let made = untar(&tar[..], &staging, &BUILD).unwrap();
        assert_eq!(made, [PathBuf::from("hushrun/baked.json")]);
        assert_eq!(fs::read(staging.join("hushrun/baked.json")).unwrap(), b"{}");
        assert_eq!(
            fs::read(old.join("baked.json")).unwrap(),
            b"the old store's"
        );
    }

    // covers: B-240
    #[test]
    fn a_layer_whose_files_are_missing_isnt_carried() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("dest");
        let staging = dir.path().join("staging");
        fs::create_dir_all(dest.join("packs")).unwrap();
        fs::write(dest.join("packs/a.pack"), b"a").unwrap();
        let files = ["hushrun/packs/a.pack".to_string()];
        pulled::carry(&dest, &staging, STORE_ROOT, &files).unwrap();
        assert_eq!(
            fs::read(staging.join("hushrun/packs/a.pack")).unwrap(),
            b"a"
        );
        let gone = ["hushrun/packs/b.pack".to_string()];
        assert!(pulled::carry(&dest, &staging, STORE_ROOT, &gone).is_err());
        let outside = ["etc/passwd".to_string()];
        assert!(pulled::carry(&dest, &staging, STORE_ROOT, &outside).is_err());
    }
}
