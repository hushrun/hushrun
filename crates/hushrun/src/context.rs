//! Finding the content a command works on: the repository or directory, the snapshot,
//! `hushrun.yaml`, and the scope digests.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow};

use hushrun_core::digest::Digest;
use hushrun_core::event::SourceInfo;
use hushrun_core::names::ScopeName;
use hushrun_core::policy::{NamedRepository, POLICY_FILE, Policy, RepositoryFrom};
use hushrun_core::scope::{External, Scope, Scopes};
use hushrun_core::yaml::ConfigErrors;
use hushrun_vcs::{Detected, Listing, Snapshot, Vcs, digest_scopes};

use crate::cli::{GlobalOpts, ScopeOpts};
use crate::exit::Failure;
use crate::results::ExternalInput;

/// `hushrun.yaml` as it is at git ref `reference` (`--config-ref`, T-5): for a pull request,
/// as its base branch has it, reviewed, rather than as the change under evaluation says.
fn policy_at(vcs: &dyn Vcs, reference: &str) -> Result<Policy, Failure> {
    if reference.is_empty()
        || reference.starts_with('-')
        || reference.contains([':', '\0'])
        || reference.chars().any(char::is_whitespace)
    {
        return Err(Failure::usage(anyhow!(
            "--config-ref {reference:?} isn't a git ref such as origin/main"
        )));
    }
    let bytes = vcs.read_file_at(reference, POLICY_FILE).map_err(|e| {
        Failure::usage(anyhow!(
            "reading {POLICY_FILE} at {reference} (--config-ref): {e}. In a shallow checkout, fetch the base branch first, such as `git fetch --depth=1 origin main`"
        ))
    })?;
    Ok(parse_policy(
        &format!("{POLICY_FILE}@{reference}"),
        &bytes,
        vcs.root(),
    )?)
}

/// \[ADR 0177\] The repository's id for a `hushrun.yaml` that names none (C-2): the CI provider's,
/// else the `origin` remote's of the clone at `root`, as a run with no file takes it (C-10).
pub fn repository_elsewhere(root: &Path) -> Option<NamedRepository> {
    let ci = hushrun_ci::context(&hushrun_ci::Env::from_process()).repository;
    match ci {
        Some(id) => Some(NamedRepository {
            id,
            from: RepositoryFrom::Ci,
        }),
        None => crate::cmd::init::origin_repository(root).map(|id| NamedRepository {
            id,
            from: RepositoryFrom::Origin,
        }),
    }
}

/// \[ADR 0177\] `hushrun.yaml`'s bytes, as every command that reads the file of the clone at `root`
/// takes them (C-2): a file that records no events may name no repository, which
/// [`repository_elsewhere`] then gives.
pub fn parse_policy(file: &str, bytes: &[u8], root: &Path) -> Result<Policy, ConfigErrors> {
    Policy::parse_with(file, bytes, || repository_elsewhere(root))
}

/// The directory hushrun runs in: `-C`, or the current directory.
pub fn start_dir(global: &GlobalOpts) -> Result<PathBuf, Failure> {
    let cwd = std::env::current_dir().context("reading the current directory")?;
    Ok(match &global.repo {
        Some(dir) => cwd.join(dir),
        None => cwd,
    })
}

/// `$HUSHRUN_CACHE_DIR`, or `<OS cache dir>/hushrun`. An empty `HUSHRUN_CACHE_DIR` disables
/// caching.
pub fn cache_dir() -> Option<PathBuf> {
    match hushrun_ci::var_os("HUSHRUN_CACHE_DIR") {
        Some(dir) if dir.is_empty() => None,
        Some(dir) => Some(PathBuf::from(dir)),
        None => dirs::cache_dir().map(|d| d.join(hushrun_core::PRODUCT)),
    }
}

/// How many checkouts below the start a line names at most (C-177).
const BELOW_CAP: usize = 20;

/// \[ADR 0186\] The git checkouts one and two levels below `start`, as paths from it with `/`, in
/// name order, at most [`BELOW_CAP`], and whether there are more: a folder holding `.git` (a
/// folder, or a file, as a worktree's) is one, and isn't looked into. Only folder listings and
/// whether `.git` is there are read; folders whose names start with `.`, and links, are passed
/// by (C-177).
pub fn checkouts_below(start: &Path) -> (Vec<String>, bool) {
    let folders = |dir: &Path| -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut folders: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                (!name.starts_with('.')).then(|| (name, entry.path()))
            })
            .collect();
        folders.sort();
        folders
    };
    let is_checkout = |dir: &Path| std::fs::symlink_metadata(dir.join(".git")).is_ok();
    let mut found = Vec::new();
    for (name, dir) in folders(start) {
        let below = match is_checkout(&dir) {
            true => vec![name],
            false => folders(&dir)
                .into_iter()
                .filter(|(_, inner)| is_checkout(inner))
                .map(|(inner, _)| format!("{name}/{inner}"))
                .collect(),
        };
        for path in below {
            if found.len() == BELOW_CAP {
                return (found, true);
            }
            found.push(path);
        }
    }
    (found, false)
}

/// \[ADR 0186\] What a command started where no git repository is at or above says (C-177): as
/// before, unless checkouts lie one or two levels below, when it names them and how to run this
/// same command in one, such as a hosted workspace whose repositories are cloned below `$HOME`.
/// It never goes into one by itself.
fn no_repository(global: &GlobalOpts, start: PathBuf) -> Failure {
    let (below, more) = checkouts_below(&start);
    let Some(first) = below.first() else {
        return Failure::usage(hushrun_vcs::Error::NoVcs { start });
    };
    // As the person would name them from where they are: below `-C`'s folder when given.
    let shown = |path: &str| match &global.repo {
        Some(dir) => dir.join(path).display().to_string(),
        None => path.to_string(),
    };
    let mut names = below
        .iter()
        .map(|p| shown(p))
        .collect::<Vec<_>>()
        .join(", ");
    if more {
        names.push_str(" and more");
    }
    let hushrun = crate::cmd::ready::hushrun();
    let words = this_command();
    let first = crate::output::shell_quote(&shown(first));
    Failure::usage(anyhow!(
        "no git repository at or above {}. Repositories below: {names}. Run it in one: cd {first} && {hushrun}{words}, or {hushrun} -C {first}{words}",
        start.display()
    ))
}

/// This command's words after the program's, quoted for a shell, with a space before each, less
/// `-C`/`--repo` and its folder.
fn this_command() -> String {
    let mut words = String::new();
    let mut args = std::env::args().skip(1);
    let mut after_dashes = false;
    while let Some(arg) = args.next() {
        if !after_dashes {
            if arg == "--" {
                after_dashes = true;
            } else if arg == "-C" || arg == "--repo" {
                args.next();
                continue;
            } else if arg.starts_with("--repo=") || (arg.starts_with("-C") && arg.len() > 2) {
                continue;
            }
        }
        words.push(' ');
        words.push_str(&crate::output::shell_quote(&arg));
    }
    words
}

/// Where a command reads content from.
pub enum Source<'a> {
    /// The repository at or above the start directory, at a snapshot.
    Repo(Snapshot),
    /// A plain directory.
    Dir(&'a Path),
}

/// The content a command works on.
pub struct Content {
    pub vcs: Box<dyn Vcs>,
    pub listing: Listing,
    /// `hushrun.yaml`, if the content has one (or `--config` names one).
    pub policy: Option<Policy>,
    /// The policy's scopes, or the single scope `default`.
    pub scopes: Scopes,
    options: hushrun_vcs::Options,
}

/// One scope of the content, with its digest.
#[derive(Debug, Clone)]
pub struct Subject {
    pub scope: ScopeName,
    pub digest: Digest,
    pub source: SourceInfo,
}

/// \[ADR 0062\] Names, once per command, what hushrun.yaml says that this release reads past, so
/// that it can be fixed: a file from before 0.9 keeps skipping all the same.
fn say_retired(global: &GlobalOpts, policy: &Policy) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if policy.retired.is_empty()
        || global.quiet > 0
        || SAID.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        return;
    }
    for retired in &policy.retired {
        eprintln!("warning: {}", retired.notice(&policy.file));
    }
}

impl Content {
    /// Opens the VCS, lists the snapshot, and loads `hushrun.yaml` (T-5): `--config` if given,
    /// \[M8\] else as it is at `--config-ref`, else as it is in the content being evaluated.
    pub fn open(global: &GlobalOpts, source: Source<'_>) -> Result<Content, Failure> {
        let options = hushrun_vcs::Options {
            cache_dir: cache_dir(),
            jobs: global.jobs.unwrap_or(0),
            git_reader: global.git_reader,
        };
        let start = start_dir(global)?;
        let (vcs, snapshot): (Box<dyn Vcs>, Snapshot) = match source {
            Source::Dir(dir) => {
                let dir = start.join(dir);
                (
                    Box::new(hushrun_vcs::dir::Dir::open(&dir, options.clone())?),
                    Snapshot::default(),
                )
            }
            Source::Repo(snapshot) => match hushrun_vcs::detect(&start)? {
                Detected::Git { root } => (
                    Box::new(hushrun_vcs::git::Git::open(&root, options.clone())?),
                    snapshot,
                ),
                Detected::None => return Err(no_repository(global, start)),
            },
        };
        let listing = vcs.list(&snapshot)?;
        let policy = match (&global.config, &global.config_ref) {
            (None, Some(reference)) => Some(policy_at(vcs.as_ref(), reference)?),
            (Some(path), _) => {
                let path = start.join(path);
                let bytes = std::fs::read(&path)
                    .with_context(|| format!("reading {}", path.display()))
                    .map_err(Failure::usage)?;
                Some(parse_policy(
                    &path.display().to_string(),
                    &bytes,
                    vcs.root(),
                )?)
            }
            (None, None) => match listing.find(POLICY_FILE) {
                Some(entry) => {
                    let bytes = vcs.read_entry(entry)?;
                    Some(parse_policy(POLICY_FILE, &bytes, vcs.root())?)
                }
                None => {
                    tracing::debug!("no {POLICY_FILE}: one scope, `default`, covering everything");
                    None
                }
            },
        };
        if let Some(policy) = &policy {
            say_retired(global, policy);
        }
        let scopes = policy
            .as_ref()
            .map_or_else(|| Scopes::default_scope(Vec::new()), |p| p.scopes.clone());
        Ok(Content {
            vcs,
            listing,
            policy,
            scopes,
            options,
        })
    }

    /// The policy; commands other than `digest` need one.
    pub fn policy(&self) -> Result<&Policy, Failure> {
        self.policy.as_ref().ok_or_else(|| {
            Failure::usage(anyhow!(
                "no {POLICY_FILE} in this revision; `hushrun init --pipeline` writes a starter one"
            ))
        })
    }

    /// The scopes selected by `--scope` and `--all-scopes`. Without either, every scope when
    /// `all_by_default`, else the only scope, or a usage error when there are several.
    pub fn select(&self, opts: &ScopeOpts, all_by_default: bool) -> Result<Vec<&Scope>, Failure> {
        let scopes = &self.scopes;
        if opts.all_scopes || (opts.scopes.is_empty() && (all_by_default || scopes.len() == 1)) {
            return Ok(scopes.iter().collect());
        }
        let names = || {
            scopes
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        if opts.scopes.is_empty() {
            return Err(Failure::usage(anyhow!(
                "this policy has several scopes ({}); pass --scope NAME or --all-scopes",
                names()
            )));
        }
        let mut selected = Vec::new();
        for name in &opts.scopes {
            let scope = scopes.get(name.as_str()).ok_or_else(|| {
                Failure::usage(anyhow!(
                    "unknown scope `{name}`; the policy has {}",
                    names()
                ))
            })?;
            if !selected.contains(&scope) {
                selected.push(scope);
            }
        }
        Ok(selected)
    }

    /// \[ADR 0037\] What `scope` declares outside the repository, each digested as it is now, by
    /// path (C-9). Whatever keeps one from being read is an error: a key without it would say
    /// more than hushrun knows, so the command runs without skipping (C-14).
    pub fn external(&self, scope: &ScopeName) -> anyhow::Result<Vec<ExternalInput>> {
        let Some(scope) = self.scopes.get(scope.as_str()) else {
            return Ok(Vec::new());
        };
        scope
            .external
            .iter()
            .map(|external| self.digest_external(external))
            .collect()
    }

    fn digest_external(&self, external: &External) -> anyhow::Result<ExternalInput> {
        let path = &external.path;
        let dir = self.vcs.root().join(path);
        let dir = std::fs::canonicalize(&dir)
            .with_context(|| format!("the external input {path}: reading {}", dir.display()))?;
        let top = match hushrun_vcs::detect(&dir) {
            Ok(Detected::Git { root }) => Some(root),
            _ => None,
        };
        if top.as_deref() != Some(dir.as_path()) {
            anyhow::bail!(
                "the external input {path}: {} isn't the top of a git checkout",
                dir.display()
            );
        }
        let vcs = hushrun_vcs::git::Git::open(&dir, self.options.clone())
            .with_context(|| format!("the external input {path}"))?;
        let listing = vcs
            .list(&Snapshot::Worktree)
            .with_context(|| format!("the external input {path}"))?;
        let scopes = Scopes::new(
            vec![Scope {
                name: ScopeName::default_scope(),
                include: external.include.clone(),
                exclude: external.exclude.clone(),
                external: Vec::new(),
            }],
            self.scopes.global_exclude().to_vec(),
        );
        let selected: Vec<&Scope> = scopes.iter().collect();
        let run = digest_scopes(&vcs, &listing, &scopes, &selected, false)
            .with_context(|| format!("the external input {path}"))?;
        Ok(ExternalInput {
            path: path.clone(),
            digest: run.scopes[0].digest,
        })
    }

    /// The source information events record (E-4).
    pub fn source_info(&self) -> SourceInfo {
        let r = &self.listing.revision;
        SourceInfo {
            vcs: r.vcs.clone(),
            revision: r.revision.clone(),
            reference: r.reference.clone(),
            tree: r.tree.clone(),
            object_format: r.object_format.clone(),
        }
    }

    /// \[ADR 0174\] The commit whose files of `scope` (D-7) these are, when they are a commit's:
    /// at a revision, that commit; in the worktree, HEAD, when every file of the scope is as HEAD
    /// holds it, whatever changed outside it. `None` outside git, before the first commit, and
    /// when HEAD's files can't be read.
    pub fn committed(&self, scope: &ScopeName) -> Option<String> {
        let revision = &self.listing.revision;
        let commit = revision.revision.clone()?;
        let Some(head_tree) = &revision.head_tree else {
            // At a revision the listing is the commit's.
            return Some(commit);
        };
        if revision.tree.as_ref() == Some(head_tree) {
            return Some(commit);
        }
        let selected = self.scopes.get(scope.as_str())?;
        let head = self.vcs.list(&Snapshot::Rev(commit.clone())).ok()?;
        // Both listings are sorted by path (D-4): the same entries in scope, in the same order.
        let in_scope = |entry: &&hushrun_digest::Entry| self.scopes.contains(selected, &entry.path);
        let same = self
            .listing
            .entries
            .iter()
            .filter(in_scope)
            .eq(head.entries.iter().filter(in_scope));
        same.then_some(commit)
    }

    /// The one selected scope and its digest: `--digest` if given (no recomputation), else
    /// computed.
    pub fn subject(&self, opts: &ScopeOpts, digest: Option<Digest>) -> Result<Subject, Failure> {
        let selected = self.select(opts, false)?;
        let [scope] = selected.as_slice() else {
            return Err(Failure::usage(anyhow!(
                "this command records events for one scope: pass --scope NAME"
            )));
        };
        let digest = match digest {
            Some(digest) => digest,
            None => {
                let run = digest_scopes(
                    self.vcs.as_ref(),
                    &self.listing,
                    &self.scopes,
                    &[scope],
                    false,
                )?;
                run.scopes[0].digest
            }
        };
        Ok(Subject {
            scope: scope.name.clone(),
            digest,
            source: self.source_info(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: C-177
    #[test]
    fn checkouts_one_and_two_levels_below_are_named_in_order_and_capped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mkdir = |path: &str| std::fs::create_dir_all(root.join(path)).unwrap();
        mkdir("Owner/repo-b/.git");
        mkdir("Owner/repo-a/.git");
        mkdir("solo/.git");
        // A checkout isn't looked into, nor a hidden folder; three levels down is too deep.
        mkdir("solo/vendor/inner/.git");
        mkdir(".cache/tool/.git");
        mkdir("deep/er/still/.git");
        std::fs::create_dir_all(root.join("worktree")).unwrap();
        std::fs::write(
            root.join("worktree/.git"),
            "gitdir: /elsewhere
",
        )
        .unwrap();
        std::fs::write(
            root.join("notes.txt"),
            "a file
",
        )
        .unwrap();
        assert_eq!(
            checkouts_below(root),
            (
                vec![
                    "Owner/repo-a".to_string(),
                    "Owner/repo-b".to_string(),
                    "solo".to_string(),
                    "worktree".to_string()
                ],
                false
            )
        );
        for i in 0..25 {
            mkdir(&format!("many/r{i:02}/.git"));
        }
        let (found, more) = checkouts_below(root);
        assert_eq!(found.len(), BELOW_CAP);
        assert!(more);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(checkouts_below(empty.path()), (Vec::new(), false));
    }
}
