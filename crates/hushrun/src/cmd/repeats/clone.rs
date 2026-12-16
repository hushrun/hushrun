//! The blobless clone `hushrun repeats` (C-211) keeps of a repository, in its cache folder:
//! every commit and tree, and a file's contents only once read. From it come a workflow file as
//! it was at a run's commit, a tree's entries for scope keys (no contents needed: git's ids are
//! content hashes), the commits between two pushed versions for the agent evidence, and a
//! checkout of the default branch's head for init's detection.
//!
//! It is a bare clone (`git clone --bare --filter=blob:none`): nothing reads a work tree of it,
//! and a non-bare clone without a checkout would look, to git, like one whose files were all
//! deleted. Its branches are fetched straight into `refs/heads/*`, so `HEAD` stays the default
//! branch and its head. A later run fetches again, unless offline. Reading a file fetches its
//! blob then (git's partial clone, <https://git-scm.com/docs/partial-clone>); offline, no
//! transport is allowed, so a blob not fetched before is simply not there.
//!
//! A run's commit may not be in the clone: a pull request from a fork has its head only under
//! `refs/pull/N/head`, which a clone doesn't fetch. Such a commit is fetched by its id once
//! (GitHub serves any commit of the repository by id), else the pull requests' heads are
//! fetched, once a run; a commit still missing is no answer, never a failure.
//!
//! Every git command runs as `git -C <clone>` with `GIT_TERMINAL_PROMPT=0`; nothing changes any
//! configuration outside the clone.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::model::{CommitInfo, TreeEntry};
use super::scopes::entries_of_ls_tree;

/// Why the clone can't be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneError {
    /// `--offline`, and the cache has no clone yet.
    NotCached,
    /// git's own words.
    Git(String),
}

impl fmt::Display for CloneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CloneError::NotCached => {
                f.write_str("--offline, and the cache has no clone of the repository yet")
            }
            CloneError::Git(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for CloneError {}

/// The default branch's head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub sha: String,
    pub tree: String,
}

/// The blobless clone of one repository.
#[derive(Debug)]
pub struct Blobless {
    /// `<folder>/clone.git`.
    dir: PathBuf,
    /// `<folder>/heads`: the checkout of the default branch's head.
    heads: PathBuf,
    offline: bool,
    /// Files' texts by blob id: many runs read the same workflow file.
    blobs: Mutex<HashMap<String, Option<String>>>,
    /// Commits known to be there, and those that couldn't be fetched, so each is looked for
    /// once.
    present: Mutex<HashSet<String>>,
    missing: Mutex<HashSet<String>>,
    pulls_fetched: AtomicBool,
}

/// The most commits asked for in one fetch.
pub const FETCH_MANY: usize = 200;

/// `https://github.com/OWNER/NAME.git`.
pub fn url(repo: &str) -> String {
    format!("https://github.com/{repo}.git")
}

impl Blobless {
    /// The clone below `folder` (see [`super::cache::folder`]): made from `url` the first time,
    /// fetched again after, unless `offline`.
    pub fn open(folder: &Path, url: &str, offline: bool) -> Result<Blobless, CloneError> {
        let clone = Blobless {
            dir: folder.join("clone.git"),
            heads: folder.join("heads"),
            offline,
            blobs: Mutex::new(HashMap::new()),
            present: Mutex::new(HashSet::new()),
            missing: Mutex::new(HashSet::new()),
            pulls_fetched: AtomicBool::new(false),
        };
        if clone.dir.join("HEAD").is_file() {
            if !offline {
                clone
                    .run(&[
                        "fetch",
                        "--quiet",
                        "--prune",
                        "origin",
                        "+refs/heads/*:refs/heads/*",
                    ])
                    .map_err(CloneError::Git)?;
            }
            return Ok(clone);
        }
        if offline {
            return Err(CloneError::NotCached);
        }
        // Into a folder of its own, renamed once whole: an interrupted clone leaves no clone.
        std::fs::create_dir_all(folder).map_err(|e| CloneError::Git(e.to_string()))?;
        let partial = folder.join(format!("clone.git.partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&partial);
        let output = Command::new("git")
            .args(["clone", "--bare", "--filter=blob:none", "--quiet", "--"])
            .arg(url)
            .arg(&partial)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| CloneError::Git(format!("couldn't start git: {e}")))?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(CloneError::Git(format!(
                "git clone {url}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        std::fs::rename(&partial, &clone.dir).map_err(|e| CloneError::Git(e.to_string()))?;
        Ok(clone)
    }

    /// The checkout at `dir` read as the clone is, offline: init's own checkout, which has the
    /// commits pushed from it and fetched into it, and nothing is fetched for the rest.
    pub fn local(dir: &Path) -> Blobless {
        Blobless {
            dir: dir.to_path_buf(),
            heads: dir.join(".git").join("hushrun-heads"),
            offline: true,
            blobs: Mutex::new(HashMap::new()),
            present: Mutex::new(HashSet::new()),
            missing: Mutex::new(HashSet::new()),
            pulls_fetched: AtomicBool::new(false),
        }
    }

    /// Makes `branch` (the repository's default, as GitHub says) the clone's `HEAD`, when the
    /// clone has it: a repository can rename its default branch after it was cloned.
    pub fn set_default_branch(&self, branch: &str) -> bool {
        let reference = format!("refs/heads/{branch}");
        self.run(&["rev-parse", "--verify", "--quiet", &reference])
            .is_ok()
            && self.run(&["symbolic-ref", "HEAD", &reference]).is_ok()
    }

    /// The default branch's head commit and tree.
    pub fn head(&self) -> Option<Head> {
        let sha = self.line(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
        let tree = self.line(&["rev-parse", "--verify", "--quiet", "HEAD^{tree}"])?;
        Some(Head { sha, tree })
    }

    /// Whether the clone has commit `sha`, fetching it when it hasn't (not offline): by its id
    /// once, then with the pull requests' heads.
    pub fn has_commit(&self, sha: &str) -> bool {
        if !is_id(sha) {
            return false;
        }
        if self.present.lock().expect("not poisoned").contains(sha) {
            return true;
        }
        let present = || {
            let found = self.exists(&format!("{sha}^{{commit}}"));
            if found {
                self.present
                    .lock()
                    .expect("not poisoned")
                    .insert(sha.to_string());
            }
            found
        };
        if present() {
            return true;
        }
        if self.offline || self.missing.lock().expect("not poisoned").contains(sha) {
            return false;
        }
        // An explicit fetch brings the commit with its trees, in one go; the partial clone's
        // own lazy fetch would bring one object at a time.
        if self.run(&["fetch", "--quiet", "origin", sha]).is_ok() && present() {
            return true;
        }
        if self.fetch_pull_heads() && present() {
            return true;
        }
        self.missing
            .lock()
            .expect("not poisoned")
            .insert(sha.to_string());
        false
    }

    /// Brings the commits of `shas` the clone hasn't, in as few fetches as it can: the pull
    /// requests' heads first, then the rest by id, [`FETCH_MANY`] to a fetch. After it,
    /// [`Blobless::has_commit`] answers each of them from what it knows. One fetch per commit
    /// took seconds each, and a month of an active repository's runs has hundreds of commits
    /// whose branches were deleted once merged.
    pub fn prefetch(&self, shas: &[&str]) {
        let mut wanted: Vec<&str> = shas.iter().copied().filter(|sha| is_id(sha)).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut absent = self.absent(&wanted);
        if !absent.is_empty() && !self.offline {
            if self.fetch_pull_heads() {
                absent = self.absent(&absent);
            }
            for chunk in absent.chunks(FETCH_MANY) {
                self.fetch_ids(chunk);
            }
            absent = self.absent(&absent);
        }
        let mut present = self.present.lock().expect("not poisoned");
        for sha in &wanted {
            if !absent.contains(sha) {
                present.insert(sha.to_string());
            }
        }
        drop(present);
        if !self.offline {
            self.missing
                .lock()
                .expect("not poisoned")
                .extend(absent.iter().map(|sha| sha.to_string()));
        }
    }

    /// Of `shas`, those that aren't commits of the clone: one `git cat-file --batch-check`,
    /// which fetches nothing.
    fn absent<'s>(&self, shas: &[&'s str]) -> Vec<&'s str> {
        if shas.is_empty() {
            return Vec::new();
        }
        let input: String = shas.iter().map(|sha| format!("{sha}\n")).collect();
        let Ok(out) = self.run_with(
            &[
                "-c",
                "protocol.allow=never",
                "cat-file",
                "--batch-check=%(objectname) %(objecttype)",
            ],
            input.as_bytes(),
        ) else {
            return shas.to_vec();
        };
        let found: HashSet<String> = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| line.strip_suffix(" commit"))
            .map(str::to_string)
            .collect();
        shas.iter()
            .copied()
            .filter(|sha| !found.contains(*sha))
            .collect()
    }

    /// Fetches commits by id, all at once; when GitHub refuses one of them, which fails the whole
    /// fetch, each half again.
    fn fetch_ids(&self, shas: &[&str]) {
        let mut args = vec!["fetch", "--quiet", "origin"];
        args.extend_from_slice(shas);
        if self.run(&args).is_ok() || shas.len() < 2 {
            return;
        }
        let (first, second) = shas.split_at(shas.len() / 2);
        self.fetch_ids(first);
        self.fetch_ids(second);
    }

    /// Fetches every pull request's head (`refs/pull/*/head`), once a run, so commits of pull
    /// requests from forks are there. Whether they were fetched.
    pub fn fetch_pull_heads(&self) -> bool {
        if self.offline || self.pulls_fetched.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.run(&[
            "fetch",
            "--quiet",
            "origin",
            "+refs/pull/*/head:refs/pull/*/head",
        ])
        .is_ok()
    }

    /// The text of `path` at commit `sha`: `git show SHA:PATH`. Nothing when the commit can't be
    /// had, the path isn't a file there, or (offline) its contents were never fetched.
    pub fn show(&self, sha: &str, path: &str) -> Option<String> {
        if !self.has_commit(sha) {
            return None;
        }
        let spec = format!("{sha}:{}", path.trim_start_matches("./"));
        let blob = self.line(&["rev-parse", "--verify", "--quiet", &spec])?;
        if let Some(text) = self.blobs.lock().expect("not poisoned").get(&blob) {
            return text.clone();
        }
        let text = self
            .run(&["cat-file", "blob", &blob])
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        self.blobs
            .lock()
            .expect("not poisoned")
            .insert(blob, text.clone());
        text
    }

    /// Every file of tree `tree` (of commit `commit`, fetched when missing), recursively, without
    /// reading a file's contents.
    pub fn tree(&self, tree: &str, commit: &str) -> Option<Vec<TreeEntry>> {
        if !is_id(tree) {
            return None;
        }
        let spec = format!("{tree}^{{tree}}");
        let there = self.exists(&spec) || (self.has_commit(commit) && self.exists(&spec));
        if !there {
            return None;
        }
        let bytes = self
            .run(&["ls-tree", "-r", "-z", "--full-tree", tree])
            .ok()?;
        Some(entries_of_ls_tree(&bytes))
    }

    /// The commits of `to` that aren't in `from`, newest first, at most `limit`: what was
    /// written between two pushed versions. Without `from` (or when it can't be had), `to` and
    /// its ancestors, up to `limit`. Nothing when `to` can't be had.
    pub fn commits(&self, from: Option<&str>, to: &str, limit: usize) -> Option<Vec<CommitInfo>> {
        if !self.has_commit(to) {
            return None;
        }
        let from = from.filter(|from| self.has_commit(from));
        let max = format!("--max-count={limit}");
        let mut args = vec![
            "-c",
            "log.showSignature=false",
            "log",
            "-z",
            "--format=%H%x00%an%x00%ae%x00%cn%x00%ce%x00%B",
            &max,
            to,
        ];
        let not = from.map(|from| format!("^{from}"));
        if let Some(not) = &not {
            args.push(not);
        }
        args.push("--");
        let bytes = self.run(&args).ok()?;
        Some(parse_log(&bytes))
    }

    /// A checkout of the default branch's head, in the cache, for what reads files from disk
    /// (init's detection). It is made again only when the head moved; the caller must not write
    /// to it. It is a git worktree of the clone, so it is a git checkout like any other.
    pub fn checkout_head(&self) -> Result<PathBuf, CloneError> {
        let head = self
            .head()
            .ok_or_else(|| CloneError::Git("the clone has no default branch".into()))?;
        let path = self.heads.join(&head.sha);
        let done = self.heads.join(format!("{}.done", head.sha));
        if done.is_file() && path.is_dir() {
            return Ok(path);
        }
        // Older heads, and a checkout interrupted halfway, go.
        if let Ok(entries) = std::fs::read_dir(&self.heads) {
            for entry in entries.flatten() {
                let _ = if entry.path().is_dir() {
                    std::fs::remove_dir_all(entry.path())
                } else {
                    std::fs::remove_file(entry.path())
                };
            }
        }
        let _ = self.run(&["worktree", "prune"]);
        std::fs::create_dir_all(&self.heads).map_err(|e| CloneError::Git(e.to_string()))?;
        let target = path.to_string_lossy().into_owned();
        self.run(&["worktree", "add", "--detach", "--quiet", &target, &head.sha])
            .map_err(CloneError::Git)?;
        std::fs::write(&done, "").map_err(|e| CloneError::Git(e.to_string()))?;
        Ok(path)
    }

    /// Whether the clone has the object, without fetching it: in a partial clone, asking for a
    /// missing object fetches it, which here no transport allows.
    fn exists(&self, spec: &str) -> bool {
        self.run(&["-c", "protocol.allow=never", "cat-file", "-e", spec])
            .is_ok()
    }

    /// A command's first line of output, when it succeeds.
    fn line(&self, args: &[&str]) -> Option<String> {
        let bytes = self.run(args).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let line = text.lines().next()?.trim().to_string();
        (!line.is_empty()).then_some(line)
    }

    /// `git -C <clone> ARGS`: its output, or git's words.
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        self.run_with(args, &[])
    }

    /// [`Blobless::run`], with `input` on git's stdin.
    fn run_with(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.dir);
        if self.offline {
            // No transport at all: reading a blob never fetched fails instead of fetching it.
            command.args(["-c", "protocol.allow=never"]);
        }
        command.args(args).env("GIT_TERMINAL_PROMPT", "0");
        let output = if input.is_empty() {
            command.stdin(Stdio::null()).output()
        } else {
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            command.spawn().and_then(|mut child| {
                let mut stdin = child.stdin.take().expect("piped");
                // Written from a thread: git answers while it reads, and a full pipe both ways
                // would wait forever.
                let input = input.to_vec();
                let writer = std::thread::spawn(move || stdin.write_all(&input));
                let output = child.wait_with_output();
                let _ = writer.join();
                output
            })
        }
        .map_err(|e| format!("couldn't start git: {e}"))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

/// A git object id: 40 (SHA-1) or 64 (SHA-256) hex digits. Checked before an id is passed to
/// git, so that nothing GitHub says is read as an option.
fn is_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `git log -z --format=%H%x00%an%x00%ae%x00%cn%x00%ce%x00%B`'s output: six fields a commit,
/// each commit ended by a NUL.
fn parse_log(bytes: &[u8]) -> Vec<CommitInfo> {
    let text = String::from_utf8_lossy(bytes);
    let fields: Vec<&str> = text.split('\0').collect();
    fields
        .chunks_exact(6)
        .map(|f| CommitInfo {
            sha: f[0].trim_start_matches('\n').to_string(),
            author_name: f[1].to_string(),
            author_email: f[2].to_string(),
            committer_name: f[3].to_string(),
            committer_email: f[4].to_string(),
            message: f[5].trim_end_matches('\n').to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// git in `dir`, as a test person, with no configuration of the machine's.
    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Someone")
            .env("GIT_AUTHOR_EMAIL", "someone@example.com")
            .env("GIT_COMMITTER_NAME", "Someone")
            .env("GIT_COMMITTER_EMAIL", "someone@example.com")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    /// A repository to clone, serving partial clones, with two commits on `main`.
    struct Source {
        dir: tempfile::TempDir,
        first: String,
        second: String,
    }

    impl Source {
        fn new() -> Source {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            git(root, &["init", "-q", "-b", "main"]);
            git(root, &["config", "uploadpack.allowFilter", "true"]);
            git(root, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
            std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
            std::fs::write(root.join(".github/workflows/ci.yml"), "name: CI v1\n").unwrap();
            std::fs::write(root.join("README.md"), "hello\n").unwrap();
            git(root, &["add", "-A"]);
            git(root, &["commit", "-q", "-m", "first"]);
            let first = git(root, &["rev-parse", "HEAD"]);
            std::fs::write(root.join(".github/workflows/ci.yml"), "name: CI v2\n").unwrap();
            std::fs::write(root.join("run.sh"), "#!/bin/sh\n").unwrap();
            git(root, &["add", "-A"]);
            git(root, &["update-index", "--chmod=+x", "run.sh"]);
            // A link and a submodule, as the tree records them.
            git(
                root,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "120000",
                    &blob(root, "README.md"),
                    "link",
                ],
            );
            git(
                root,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "160000",
                    &first,
                    "vendor/sub",
                ],
            );
            git(
                root,
                &[
                    "commit",
                    "-q",
                    "-m",
                    "second\n\nCo-authored-by: Claude <noreply@anthropic.com>",
                ],
            );
            let second = git(root, &["rev-parse", "HEAD"]);
            Source { dir, first, second }
        }

        fn url(&self) -> String {
            format!("file://{}", self.dir.path().display())
        }

        fn commit(&self, message: &str) -> String {
            let root = self.dir.path();
            git(root, &["commit", "-q", "--allow-empty", "-m", message]);
            git(root, &["rev-parse", "HEAD"])
        }
    }

    fn blob(root: &Path, path: &str) -> String {
        git(root, &["hash-object", "-w", path])
    }

    fn objects(clone: &Blobless) -> usize {
        let out = clone
            .run(&[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objecttype)",
            ])
            .unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| *l == "blob")
            .count()
    }

    // covers: C-211
    #[test]
    fn a_blobless_clone_reads_a_workflow_at_a_commit() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        // No file's contents until read.
        assert_eq!(objects(&clone), 0);
        assert_eq!(
            clone
                .show(&source.first, ".github/workflows/ci.yml")
                .as_deref(),
            Some("name: CI v1\n")
        );
        assert_eq!(
            clone
                .show(&source.second, "./.github/workflows/ci.yml")
                .as_deref(),
            Some("name: CI v2\n")
        );
        assert_eq!(objects(&clone), 2);
        // A path that isn't a file there, a dynamic workflow's: nothing.
        assert_eq!(
            clone.show(&source.second, "dynamic/dependabot/dependabot-updates"),
            None
        );
        assert_eq!(clone.show(&source.second, ".github"), None);
        assert_eq!(clone.show("--upload-pack=x", "a"), None);

        let head = clone.head().unwrap();
        assert_eq!(head.sha, source.second);
        assert_eq!(
            head.tree,
            git(source.dir.path(), &["rev-parse", "HEAD^{tree}"])
        );
    }

    // covers: C-211
    #[test]
    fn a_tree_is_listed_without_its_contents() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        let tree = git(source.dir.path(), &["rev-parse", "HEAD^{tree}"]);
        let entries = clone.tree(&tree, &source.second).unwrap();
        let kinds: Vec<(&str, char)> = entries.iter().map(|e| (e.path.as_str(), e.kind)).collect();
        assert_eq!(
            kinds,
            [
                (".github/workflows/ci.yml", 'f'),
                ("README.md", 'f'),
                ("link", 'l'),
                ("run.sh", 'x'),
                ("vendor/sub", 'g'),
            ]
        );
        assert_eq!(entries[1].oid, blob(source.dir.path(), "README.md"));
        assert_eq!(entries[4].oid, source.first);
        assert_eq!(objects(&clone), 0);
    }

    #[test]
    fn modes_map_to_kinds() {
        let raw = [
            "100644 blob a\ta.txt",
            "100664 blob b\tb.txt",
            "100755 blob c\tc.sh",
            "100744 blob d\td.sh",
            "120000 blob e\te",
            "160000 commit f\tf",
            "040000 tree g\tg",
            "",
        ]
        .join("\0");
        let kinds: Vec<(String, char)> = entries_of_ls_tree(raw.as_bytes())
            .into_iter()
            .map(|e| (e.path, e.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("a.txt".into(), 'f'),
                ("b.txt".into(), 'f'),
                ("c.sh".into(), 'x'),
                ("d.sh".into(), 'x'),
                ("e".into(), 'l'),
                ("f".into(), 'g'),
            ]
        );
        // A path with a tab or a newline is kept whole.
        let odd = entries_of_ls_tree(b"100644 blob a\tdir/a\tb\nc\0");
        assert_eq!(odd[0].path, "dir/a\tb\nc");
    }

    // covers: C-211
    #[test]
    fn commits_between_two_versions_with_their_whole_messages() {
        let source = Source::new();
        let third = source.commit("third\n\nGenerated with Claude Code");
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        let between = clone.commits(Some(&source.first), &third, 50).unwrap();
        let shas: Vec<&str> = between.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(shas, [third.as_str(), source.second.as_str()]);
        assert_eq!(
            between[1].message,
            "second\n\nCo-authored-by: Claude <noreply@anthropic.com>"
        );
        assert_eq!(between[0].author_name, "Someone");
        assert_eq!(between[0].committer_email, "someone@example.com");
        // Without a previous version: the head's own ancestors, up to the limit.
        assert_eq!(clone.commits(None, &third, 2).unwrap().len(), 2);
        assert_eq!(clone.commits(None, &third, 10).unwrap().len(), 3);
        assert_eq!(clone.commits(None, &"0".repeat(40), 10), None);
    }

    // covers: C-211
    #[test]
    fn a_pull_request_head_the_clone_lacks_is_fetched() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        // A fork's pull request: its commit is only under refs/pull/1/head.
        let root = source.dir.path();
        git(root, &["checkout", "-q", "-b", "fork"]);
        std::fs::write(root.join(".github/workflows/ci.yml"), "name: CI fork\n").unwrap();
        git(root, &["commit", "-q", "-am", "from a fork"]);
        let fork = git(root, &["rev-parse", "HEAD"]);
        git(root, &["update-ref", "refs/pull/1/head", &fork]);
        git(root, &["checkout", "-q", "main"]);
        git(root, &["branch", "-q", "-D", "fork"]);

        assert_eq!(
            clone.show(&fork, ".github/workflows/ci.yml").as_deref(),
            Some("name: CI fork\n")
        );
        // A commit that is nowhere: nothing, and asked for once.
        let nowhere = "1".repeat(40);
        assert_eq!(clone.show(&nowhere, "a"), None);
        assert!(!clone.has_commit(&nowhere));
        assert!(clone.missing.lock().unwrap().contains(&nowhere));
    }

    // covers: C-211
    #[test]
    fn pull_request_heads_are_fetched_once_a_run() {
        let source = Source::new();
        let root = source.dir.path();
        git(root, &["checkout", "-q", "-b", "fork"]);
        let older = source.commit("older commit of the pull request");
        let newer = source.commit("its head");
        git(root, &["update-ref", "refs/pull/7/head", &newer]);
        git(root, &["checkout", "-q", "main"]);
        git(root, &["branch", "-q", "-D", "fork"]);
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        // A clone doesn't fetch them.
        assert!(!clone.exists(&format!("{older}^{{commit}}")));
        assert!(clone.fetch_pull_heads());
        assert!(clone.exists(&format!("{older}^{{commit}}")));
        assert!(clone.exists("refs/pull/7/head"));
        // Once a run.
        assert!(!clone.fetch_pull_heads());
        assert!(clone.has_commit(&newer));
    }

    // covers: C-211
    #[test]
    fn commits_the_clone_lacks_are_fetched_together() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        let root = source.dir.path();
        // A branch merged and deleted after the clone: its commits are under no branch, and
        // GitHub serves them by id.
        git(root, &["checkout", "-q", "-b", "gone"]);
        let a = source.commit("a");
        let b = source.commit("b");
        git(root, &["checkout", "-q", "main"]);
        git(root, &["branch", "-q", "-D", "gone"]);
        let nowhere = "2".repeat(40);
        assert_eq!(clone.absent(&[&a, &b, &source.first]), [&a, &b]);

        clone.prefetch(&[&a, &b, &source.first, &nowhere, "not an id"]);
        assert!(clone.absent(&[&a, &b]).is_empty());
        let present = clone.present.lock().unwrap().clone();
        assert!(present.contains(&a) && present.contains(&b) && present.contains(&source.first));
        // The one GitHub can't serve didn't keep the others from coming, and isn't asked again.
        assert!(clone.missing.lock().unwrap().contains(&nowhere));
        assert!(!clone.has_commit(&nowhere));
    }

    // covers: C-211
    #[test]
    fn a_later_run_fetches_and_offline_reads_only_the_cache() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        // Offline with nothing cached: its own error.
        assert_eq!(
            Blobless::open(cache.path(), &source.url(), true).unwrap_err(),
            CloneError::NotCached
        );
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        assert_eq!(
            clone
                .show(&source.first, ".github/workflows/ci.yml")
                .as_deref(),
            Some("name: CI v1\n")
        );
        drop(clone);
        let third = source.commit("third");
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        assert_eq!(clone.head().unwrap().sha, third);

        // Offline: what was read before is there; a blob never fetched isn't, and nothing is
        // asked of the source (here, gone).
        let gone = source.dir.path().with_extension("gone");
        std::fs::rename(source.dir.path(), &gone).unwrap();
        let offline = Blobless::open(cache.path(), &source.url(), true).unwrap();
        assert_eq!(
            offline
                .show(&source.first, ".github/workflows/ci.yml")
                .as_deref(),
            Some("name: CI v1\n")
        );
        assert_eq!(
            offline.show(&source.second, ".github/workflows/ci.yml"),
            None
        );
        assert!(!offline.has_commit(&"2".repeat(40)));
        std::fs::rename(&gone, source.dir.path()).unwrap();
    }

    // covers: C-211
    #[test]
    fn the_head_is_checked_out_once_while_it_stays() {
        let source = Source::new();
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        let checkout = clone.checkout_head().unwrap();
        assert_eq!(
            std::fs::read_to_string(checkout.join(".github/workflows/ci.yml")).unwrap(),
            "name: CI v2\n"
        );
        assert!(checkout.join(".git").exists());
        // The same head: the same checkout, not made again.
        std::fs::write(checkout.join("marker"), "").unwrap();
        assert_eq!(clone.checkout_head().unwrap(), checkout);
        assert!(checkout.join("marker").exists());

        // A new head: a new checkout, and the old one goes.
        let third = source.commit("third");
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        let newer = clone.checkout_head().unwrap();
        assert!(newer.ends_with(&third));
        assert!(!checkout.exists());
        let listed = clone.run(&["worktree", "list", "--porcelain"]).unwrap();
        let listed = String::from_utf8(listed).unwrap();
        assert_eq!(listed.matches("worktree ").count(), 2, "{listed}");
    }

    #[test]
    fn the_default_branch_follows_github() {
        let source = Source::new();
        git(source.dir.path(), &["branch", "trunk", &source.first]);
        let cache = tempfile::tempdir().unwrap();
        let clone = Blobless::open(cache.path(), &source.url(), false).unwrap();
        assert!(clone.set_default_branch("trunk"));
        assert_eq!(clone.head().unwrap().sha, source.first);
        assert!(!clone.set_default_branch("nowhere"));
        assert_eq!(url("acme/shop"), "https://github.com/acme/shop.git");
    }
}
