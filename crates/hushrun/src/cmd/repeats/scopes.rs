//! Part of `hushrun repeats` (C-211): a check's scope, and the scope's key at a tree.
//!
//! Two executions of a check are the same when its scope's files are the same: the scope digest
//! (D-5) skips on exactly that. D-5 hashes file contents, which in the blobless clone would fetch
//! every blob of every tree. A git blob id is already a hash of the content, so the key here is
//! made of the tree's entries alone (path, kind, blob id), filtered by the scope as `hushrun run`
//! filters it ([`Scopes::contains`], D-7): two trees have the same key exactly when the scope's
//! files are the same, which is when their D-5 digests are equal. A test checks this on a real
//! repository.
//!
//! Which scope a check has, from the default branch's head ([`Scoper`]):
//!
//! - the repository has `hushrun.yaml`: its scopes, as `hushrun run` takes them, the one the
//!   step's `hushrun run --scope` names, else the only one; applied to every older tree too;
//! - it has none: the scopes `hushrun init` would propose for a checkout of its head;
//! - neither gives the check a scope: the whole tree minus the files that never change a check's
//!   result ([`FALLBACK_LEAVES_OUT`]).
//!
//! A scope's `external` inputs, outside the repository, aren't in any tree: the key leaves them
//! out, so it can only say a check repeats more often than hushrun would skip it when one changed.

// Until mod.rs's run calls it.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use hushrun_core::Digest;
use hushrun_core::glob::Pattern;
use hushrun_core::names::ScopeName;
use hushrun_core::policy::{NamedRepository, POLICY_FILE, Policy, RepositoryFrom};
use hushrun_core::scope::{Scope, Scopes};

use super::model::TreeEntry;
use crate::cmd::setup::{self, ProposedCheck};

/// What the fallback scope leaves out of the whole tree: files that never change a check's
/// result. One list, the same for every repository.
pub const FALLBACK_LEAVES_OUT: &[&str] = &[
    "**/*.md",
    "docs/**",
    "LICENSE*",
    ".github/ISSUE_TEMPLATE/**",
    "**/*.png",
    "**/*.jpg",
    "**/*.jpeg",
    "**/*.gif",
    "**/*.svg",
    "**/*.ico",
    "**/*.webp",
];

/// The fallback scope's name, as the mapping shows it.
pub const FALLBACK_SCOPE: &str = "whole tree minus docs";

/// Where the scopes came from ([`Scoper::source`], [`super::model::Report::scopes_from`]).
pub const FROM_POLICY: &str = "hushrun.yaml at HEAD";
pub const FROM_INIT: &str = "init's proposal at HEAD";
pub const FROM_FALLBACK: &str = "whole tree minus documentation";

/// The first line of what a key hashes: a key of another make never equals one of this.
const KEY_HEADER: &[u8] = b"hushrun-repeats-scope-v1\n";

/// D-3's kind of a git tree entry's mode: only the owner execute bit makes a file `x`, as git
/// does when it checks the file out; `None` for a tree, which `ls-tree -r` doesn't list.
pub fn kind_of_mode(mode: u32) -> Option<char> {
    match mode & 0o170000 {
        0o100000 if mode & 0o100 != 0 => Some('x'),
        0o100000 => Some('f'),
        0o120000 => Some('l'),
        0o160000 => Some('g'),
        _ => None,
    }
}

/// The entries of `git ls-tree -r -z --full-tree TREE`'s output, in its order; records that
/// aren't `<mode> <type> <id>\t<path>` are left out.
pub fn entries_of_ls_tree(out: &[u8]) -> Vec<TreeEntry> {
    out.split(|b| *b == 0)
        .filter_map(|record| {
            let record = std::str::from_utf8(record).ok()?;
            let (meta, path) = record.split_once('\t')?;
            let mut fields = meta.split(' ');
            let mode = u32::from_str_radix(fields.next()?, 8).ok()?;
            let _type = fields.next()?;
            let oid = fields.next()?;
            Some(TreeEntry {
                path: path.to_string(),
                kind: kind_of_mode(mode)?,
                oid: oid.to_string(),
            })
        })
        .collect()
}

/// The key of `scope`'s files among `entries`: the SHA-256, hex, of [`KEY_HEADER`] and, for each
/// entry the scope holds, sorted by path, `kind SP oid SP path NUL`. Paths are normalized as D-2
/// normalizes them, VCS metadata left out, before the scope is asked, as for a digest.
pub fn scope_key(scopes: &Scopes, scope: &Scope, entries: &[TreeEntry]) -> String {
    let mut members: Vec<(String, &TreeEntry)> = entries
        .iter()
        .filter_map(|entry| {
            let path = match hushrun_digest::normalize_path(entry.path.as_bytes()) {
                Ok(Some(path)) => path,
                Ok(None) => return None,
                // A digest fails on such a path; the key keeps it as it is.
                Err(_) => entry.path.clone(),
            };
            scopes.contains(scope, &path).then_some((path, entry))
        })
        .collect();
    members.sort_unstable_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut bytes = KEY_HEADER.to_vec();
    for (path, entry) in members {
        bytes.extend_from_slice(format!("{} {} {path}\0", entry.kind, entry.oid).as_bytes());
    }
    Digest::of(&bytes).hex()
}

/// The fallback's patterns, compiled.
fn fallback_scopes() -> Scopes {
    let name = ScopeName::new("whole-tree-minus-docs").expect("a valid scope name");
    let pattern = |p: &str| Pattern::new(p).expect("the fallback's patterns are valid");
    Scopes::new(
        vec![Scope {
            name,
            include: vec![pattern("**")],
            exclude: FALLBACK_LEAVES_OUT.iter().map(|p| pattern(p)).collect(),
            external: Vec::new(),
        }],
        Vec::new(),
    )
}

/// The scope of one check.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CheckScope {
    /// The scope's name in the scopes it came from; for the fallback, [`FALLBACK_SCOPE`].
    name: String,
    fallback: bool,
}

impl CheckScope {
    /// Its name, as the mapping shows it ([`super::model::MappingRow::scope`]).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether neither hushrun.yaml nor init gave the check a scope.
    pub fn is_fallback(&self) -> bool {
        self.fallback
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Policy,
    Init,
    Nothing,
}

/// Each check's scope, from the default branch's head, and its key at any tree, kept by (tree,
/// scope) for the report.
#[derive(Debug)]
pub struct Scoper {
    from: Origin,
    /// hushrun.yaml's scopes, or those init would write.
    scopes: Scopes,
    /// The checks init's lines run, with the scope each names.
    proposed: Vec<ProposedCheck>,
    fallback: Scopes,
    /// Why the scopes aren't hushrun.yaml's or init's, when they should have been.
    notes: Vec<String>,
    scoped: AtomicU64,
    fell_back: AtomicU64,
    keys: Mutex<HashMap<(String, String), String>>,
}

impl Scoper {
    fn new(from: Origin, scopes: Scopes, proposed: Vec<ProposedCheck>) -> Scoper {
        Scoper {
            from,
            scopes,
            proposed,
            fallback: fallback_scopes(),
            notes: Vec::new(),
            scoped: AtomicU64::new(0),
            fell_back: AtomicU64::new(0),
            keys: Mutex::new(HashMap::new()),
        }
    }

    /// From the head of the default branch of `repository` (`OWNER/NAME`): `policy`, its
    /// hushrun.yaml, when it has one; else init's proposal for the checkout `checkout` makes,
    /// asked for only then; else the fallback for every check.
    pub fn at_head(
        repository: &str,
        policy: Option<&[u8]>,
        checkout: impl FnOnce() -> Option<PathBuf>,
    ) -> Scoper {
        let (scoper, failed) = match policy {
            Some(bytes) => match Scoper::from_policy(repository, bytes) {
                Ok(scoper) => (scoper, None),
                Err(why) => (Scoper::whole_tree(), Some(why)),
            },
            None => match checkout() {
                Some(dir) => match Scoper::from_init(&dir) {
                    Ok(scoper) => (scoper, None),
                    Err(why) => (Scoper::whole_tree(), Some(why)),
                },
                None => (
                    Scoper::whole_tree(),
                    Some("there was no checkout of the head to ask init about".to_string()),
                ),
            },
        };
        let mut scoper = scoper;
        scoper.notes.extend(failed);
        scoper
    }

    /// From `bytes`, hushrun.yaml at the head of `repository`'s default branch, read as `hushrun
    /// run` reads it; a file that names no repository is taken to name this one.
    pub fn from_policy(repository: &str, bytes: &[u8]) -> Result<Scoper, String> {
        let id = match repository.matches('/').count() {
            1 => format!("github.com/{}", repository.to_ascii_lowercase()),
            _ => repository.to_string(),
        };
        let policy = Policy::parse_with(POLICY_FILE, bytes, || {
            Some(NamedRepository {
                id,
                from: RepositoryFrom::Origin,
            })
        })
        .map_err(|e| format!("{POLICY_FILE} at HEAD doesn't parse: {e}"))?;
        Ok(Scoper::new(Origin::Policy, policy.scopes, Vec::new()))
    }

    /// From what `hushrun init` would propose for `checkout`, a git checkout of the head whose
    /// `origin` names the repository. Nothing is written, asked or signed in to.
    pub fn from_init(checkout: &Path) -> Result<Scoper, String> {
        let proposed =
            setup::proposed(checkout).map_err(|e| format!("init's plan: {:#}", e.error))?;
        let scopes = match &proposed.policy {
            Some(text) => {
                Policy::parse(POLICY_FILE, text.as_bytes())
                    .map_err(|e| format!("the {POLICY_FILE} init would write doesn't parse: {e}"))?
                    .scopes
            }
            // No hushrun.yaml: `hushrun run`'s one scope of every file.
            None => Scopes::default_scope(Vec::new()),
        };
        Ok(Scoper::new(Origin::Init, scopes, proposed.checks))
    }

    /// The fallback for every check.
    pub fn whole_tree() -> Scoper {
        Scoper::new(
            Origin::Nothing,
            Scopes::default_scope(Vec::new()),
            Vec::new(),
        )
    }

    /// Where the scopes came from, for the report: [`FROM_POLICY`], [`FROM_INIT`], or
    /// [`FROM_FALLBACK`] when every check asked so far fell back.
    pub fn source(&self) -> &'static str {
        let fell_back = self.fell_back.load(Ordering::Relaxed);
        let scoped = self.scoped.load(Ordering::Relaxed);
        match self.from {
            _ if scoped == 0 && fell_back > 0 => FROM_FALLBACK,
            Origin::Policy => FROM_POLICY,
            Origin::Init => FROM_INIT,
            Origin::Nothing => FROM_FALLBACK,
        }
    }

    /// Why hushrun.yaml or init gave no scopes, when one of them should have.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The scope of check `check`, which a step runs with `command`.
    pub fn scope_of(&self, check: &str, command: &str) -> CheckScope {
        let found = match self.from {
            Origin::Policy => self.named_or_only(run_scope(command).as_deref()),
            Origin::Init => self
                .proposed_check(check, command)
                .and_then(|proposed| self.named_or_only(proposed.scope.as_deref())),
            Origin::Nothing => None,
        };
        match found {
            Some(name) => {
                self.scoped.fetch_add(1, Ordering::Relaxed);
                CheckScope {
                    name,
                    fallback: false,
                }
            }
            None => {
                self.fell_back.fetch_add(1, Ordering::Relaxed);
                CheckScope {
                    name: FALLBACK_SCOPE.to_string(),
                    fallback: true,
                }
            }
        }
    }

    /// As `hushrun run` picks a scope: the one named, when the scopes have it, else the only one.
    fn named_or_only(&self, named: Option<&str>) -> Option<String> {
        match named {
            Some(name) => self.scopes.get(name).map(|s| s.name.to_string()),
            None if self.scopes.len() == 1 => self.scopes.iter().next().map(|s| s.name.to_string()),
            None => None,
        }
    }

    /// The check of init's lines that is `check`: the one of that name with the same command,
    /// else the first of that name, else the first with the same command.
    fn proposed_check(&self, check: &str, command: &str) -> Option<&ProposedCheck> {
        let command = words(run_command(command).unwrap_or(command));
        let same = |p: &&ProposedCheck| words(&p.command) == command;
        let named = || self.proposed.iter().filter(|p| p.name == check);
        named()
            .find(same)
            .or_else(|| named().next())
            .or_else(|| self.proposed.iter().find(same))
    }

    /// The key of `scope` at tree `tree_id`, whose entries are `entries`.
    pub fn key_at(&self, scope: &CheckScope, tree_id: &str, entries: &[TreeEntry]) -> String {
        let id = (tree_id.to_string(), scope.name.clone());
        if let Some(key) = self.keys.lock().expect("not poisoned").get(&id) {
            return key.clone();
        }
        let (scopes, found) = match scope.fallback {
            true => (&self.fallback, self.fallback.iter().next()),
            false => (&self.scopes, self.scopes.get(&scope.name)),
        };
        let key = match found {
            Some(found) => scope_key(scopes, found, entries),
            // Not a scope of these: no tree's key can match another's.
            None => format!("unknown scope {}", scope.name),
        };
        self.keys
            .lock()
            .expect("not poisoned")
            .insert(id, key.clone());
        key
    }
}

/// A command's words, joined by one space: so spacing doesn't decide a match.
fn words(command: &str) -> String {
    command.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of the first `hushrun run` of `command`, from `run`, up to its `--` (or the line's
/// end), and the rest of its line after `--`.
fn hushrun_run(command: &str) -> Option<(Vec<&str>, Option<&str>)> {
    for line in command.lines() {
        let all: Vec<&str> = line.split_whitespace().collect();
        let Some(at) = all.windows(2).position(|pair| {
            (pair[0] == "hushrun" || pair[0].ends_with("/hushrun")) && pair[1] == "run"
        }) else {
            continue;
        };
        let options: Vec<&str> = all[at + 2..]
            .iter()
            .copied()
            .take_while(|word| *word != "--")
            .collect();
        let rest = line
            .split_once(" -- ")
            .map(|(_, rest)| rest.trim())
            .filter(|_| options.len() < all.len() - at - 2);
        return Some((options, rest));
    }
    None
}

/// The scope the first `hushrun run` of `command` names with `--scope`, when it names one.
fn run_scope(command: &str) -> Option<String> {
    let (options, _) = hushrun_run(command)?;
    let unquoted = |w: &str| w.trim_matches(|c| c == '"' || c == '\'').to_string();
    options.iter().enumerate().find_map(|(i, word)| {
        if *word == "--scope" {
            options.get(i + 1).map(|w| unquoted(w))
        } else {
            word.strip_prefix("--scope=").map(unquoted)
        }
    })
}

/// The command the first `hushrun run` of `command` runs, after its `--`.
fn run_command(command: &str) -> Option<&str> {
    hushrun_run(command)?.1
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: C-211
    #[test]
    fn the_fallback_leaves_out_what_never_changes_a_result() {
        let scopes = fallback_scopes();
        let scope = scopes.iter().next().unwrap();
        for out in [
            "README.md",
            "crates/a/README.md",
            "docs/guide.txt",
            "docs/a/b/c.rs",
            "LICENSE",
            "LICENSE-MIT",
            ".github/ISSUE_TEMPLATE/bug.yml",
            "logo.png",
            "web/public/a.jpg",
            "a.jpeg",
            "b.gif",
            "assets/icon.svg",
            "favicon.ico",
            "img/x.webp",
        ] {
            assert!(!scopes.contains(scope, out), "{out} is left out");
        }
        for kept in [
            "src/main.rs",
            "Cargo.toml",
            ".github/workflows/ci.yml",
            "crates/docs/src/lib.rs",
            "licenses/LICENSE.txt",
            "README.txt",
            "a.mdx",
        ] {
            assert!(scopes.contains(scope, kept), "{kept} is kept");
        }
        assert_eq!(FALLBACK_LEAVES_OUT.len(), 11);
    }

    // covers: C-211
    #[test]
    fn modes_map_to_d3_kinds() {
        assert_eq!(kind_of_mode(0o100644), Some('f'));
        // Only the owner execute bit makes a file executable, as git checks it out.
        assert_eq!(kind_of_mode(0o100664), Some('f'));
        assert_eq!(kind_of_mode(0o100654), Some('f'));
        assert_eq!(kind_of_mode(0o100755), Some('x'));
        assert_eq!(kind_of_mode(0o100744), Some('x'));
        assert_eq!(kind_of_mode(0o120000), Some('l'));
        assert_eq!(kind_of_mode(0o160000), Some('g'));
        assert_eq!(kind_of_mode(0o040000), None);
        let out =
            b"100644 blob aa\tsrc/a b.rs\x00100755 blob bb\trun.sh\x00160000 commit cc\tsub\0";
        assert_eq!(
            entries_of_ls_tree(out),
            [
                TreeEntry {
                    path: "src/a b.rs".into(),
                    kind: 'f',
                    oid: "aa".into()
                },
                TreeEntry {
                    path: "run.sh".into(),
                    kind: 'x',
                    oid: "bb".into()
                },
                TreeEntry {
                    path: "sub".into(),
                    kind: 'g',
                    oid: "cc".into()
                },
            ]
        );
    }

    fn entry(path: &str, kind: char, oid: &str) -> TreeEntry {
        TreeEntry {
            path: path.into(),
            kind,
            oid: oid.into(),
        }
    }

    const POLICY: &str = "version: 1\nscopes:\n  api:\n    include: [\"api/**\", \"Cargo.lock\"]\n  web:\n    include: [\"web/**\"]\n    exclude: [\"web/**/*.md\"]\ndigest:\n  exclude: [\"**/*.snap\"]\n";

    // covers: C-211
    #[test]
    fn hushrun_yaml_gives_the_scope_hushrun_run_would() {
        let scoper = Scoper::from_policy("acme/shop", POLICY.as_bytes()).unwrap();
        assert_eq!(scoper.source(), FROM_POLICY);
        let api = scoper.scope_of("test", "hushrun run --scope api test -- cargo test");
        assert_eq!(api.name(), "api");
        assert!(!api.is_fallback());
        let web = scoper.scope_of("lint", "npx hushrun run --scope=web lint -- eslint .");
        assert_eq!(web.name(), "web");
        // Several scopes and none named: `hushrun run` would refuse, so the fallback.
        let none = scoper.scope_of("test", "cargo test");
        assert!(none.is_fallback());
        assert_eq!(none.name(), FALLBACK_SCOPE);
        // A scope hushrun.yaml doesn't have: the same.
        assert!(
            scoper
                .scope_of("t", "hushrun run --scope cli -- x")
                .is_fallback()
        );
        assert_eq!(scoper.source(), FROM_POLICY);

        // The key covers the scope's files only, digest.exclude applied.
        let tree = [
            entry("api/main.rs", 'f', "1"),
            entry("Cargo.lock", 'f', "2"),
            entry("web/index.ts", 'f', "3"),
            entry("api/x.snap", 'f', "4"),
        ];
        let other_web = [
            entry("api/main.rs", 'f', "1"),
            entry("Cargo.lock", 'f', "2"),
            entry("web/index.ts", 'f', "9"),
            entry("api/x.snap", 'f', "8"),
        ];
        assert_eq!(
            scoper.key_at(&api, "t1", &tree),
            scoper.key_at(&api, "t2", &other_web)
        );
        assert_ne!(
            scoper.key_at(&web, "t1", &tree),
            scoper.key_at(&web, "t2", &other_web)
        );
        // Kept by (tree, scope): the same tree id gives the key it gave.
        assert_eq!(
            scoper.key_at(&web, "t1", &other_web),
            scoper.key_at(&web, "t1", &tree)
        );
    }

    // covers: C-211
    #[test]
    fn hushrun_yaml_of_one_scope_scopes_every_check() {
        let scoper = Scoper::from_policy("acme/shop", b"version: 1\n").unwrap();
        let scope = scoper.scope_of("test", "cargo test --workspace");
        assert_eq!(scope.name(), "default");
        let named = scoper.scope_of("test", "hushrun run test -- cargo test");
        assert_eq!(named.name(), "default");
        // Every file, documentation included, as `hushrun run` digests it.
        let a = [entry("src/a.rs", 'f', "1"), entry("README.md", 'f', "2")];
        let b = [entry("src/a.rs", 'f', "1"), entry("README.md", 'f', "3")];
        assert_ne!(
            scoper.key_at(&scope, "a", &a),
            scoper.key_at(&scope, "b", &b)
        );
    }

    // covers: C-211
    #[test]
    fn without_scopes_every_check_falls_back() {
        let scoper = Scoper::at_head("acme/shop", None, || None);
        assert_eq!(scoper.notes().len(), 1);
        let scope = scoper.scope_of("test", "cargo test");
        assert!(scope.is_fallback());
        assert_eq!(scoper.source(), FROM_FALLBACK);
        // The fallback leaves the documentation out.
        let a = [entry("src/a.rs", 'f', "1"), entry("README.md", 'f', "2")];
        let b = [entry("src/a.rs", 'f', "1"), entry("README.md", 'f', "3")];
        let c = [entry("src/a.rs", 'x', "1"), entry("README.md", 'f', "3")];
        assert_eq!(
            scoper.key_at(&scope, "a", &a),
            scoper.key_at(&scope, "b", &b)
        );
        assert_ne!(
            scoper.key_at(&scope, "b", &b),
            scoper.key_at(&scope, "c", &c)
        );

        // A hushrun.yaml that doesn't parse: the same, with why.
        let broken = Scoper::at_head("acme/shop", Some(b"version: 1\nnope: 1\n"), || {
            panic!("no checkout is asked for when hushrun.yaml is there")
        });
        assert!(
            broken.notes()[0].contains("doesn't parse"),
            "{:?}",
            broken.notes()
        );
        assert!(broken.scope_of("test", "x").is_fallback());
        assert_eq!(broken.source(), FROM_FALLBACK);
    }

    // covers: C-211
    #[test]
    fn source_says_whole_tree_only_when_every_check_fell_back() {
        let scoper = Scoper::from_policy("acme/shop", POLICY.as_bytes()).unwrap();
        assert!(scoper.scope_of("test", "cargo test").is_fallback());
        assert_eq!(scoper.source(), FROM_FALLBACK);
        scoper.scope_of("test", "hushrun run --scope api -- cargo test");
        assert_eq!(scoper.source(), FROM_POLICY);
    }

    // covers: C-211
    #[test]
    fn reads_hushrun_run_lines() {
        assert_eq!(
            run_scope("hushrun run --scope web unit -- jest --ci").as_deref(),
            Some("web")
        );
        assert_eq!(
            run_scope("npm ci\n./bin/hushrun run unit --scope=\"api\" -- go test ./...").as_deref(),
            Some("api")
        );
        assert_eq!(run_scope("hushrun run unit -- x --scope y"), None);
        assert_eq!(run_scope("cargo test"), None);
        assert_eq!(
            run_command("hushrun run unit -- go  test ./..."),
            Some("go  test ./...")
        );
        assert_eq!(run_command("hushrun run unit"), None);
        assert_eq!(run_command("go test"), None);
    }

    // covers: C-211
    #[test]
    fn init_scopes_the_checks_its_lines_name() {
        let proposed = |name: &str, scope: Option<&str>, command: &str| ProposedCheck {
            name: name.into(),
            scope: scope.map(str::to_string),
            command: command.into(),
        };
        let policy = Scoper::from_policy("acme/shop", POLICY.as_bytes()).unwrap();
        let scoper = Scoper::new(
            Origin::Init,
            policy.scopes,
            vec![
                proposed("test", Some("api"), "cargo test"),
                proposed("test", Some("web"), "npm test"),
                proposed("lint", None, "eslint ."),
            ],
        );
        assert_eq!(scoper.source(), FROM_INIT);
        assert_eq!(scoper.scope_of("test", "npm  test").name(), "web");
        assert_eq!(scoper.scope_of("test", "cargo test --x").name(), "api");
        assert_eq!(
            scoper
                .scope_of("unit", "hushrun run unit -- cargo test")
                .name(),
            "api"
        );
        // Named, without a scope, among several: the fallback.
        assert!(scoper.scope_of("lint", "eslint .").is_fallback());
        // A check init doesn't run: the fallback.
        assert!(scoper.scope_of("e2e", "playwright test").is_fallback());
        assert_eq!(scoper.source(), FROM_INIT);
    }
}

/// On a real repository: the key against D-5's digest, and init's proposal.
#[cfg(all(test, unix))]
mod real_git {
    use std::path::Path;
    use std::process::Command;

    use hushrun_vcs::{Options, Snapshot, Vcs as _, digest_scopes};

    use super::*;

    fn entry(path: &str, kind: char, oid: &str) -> TreeEntry {
        TreeEntry {
            path: path.into(),
            kind,
            oid: oid.into(),
        }
    }

    /// Runs git in `dir` with no config of this machine's, and its output.
    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "someone")
            .env("GIT_AUTHOR_EMAIL", "someone@example.com")
            .env("GIT_COMMITTER_NAME", "someone")
            .env("GIT_COMMITTER_EMAIL", "someone@example.com")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(root: &Path, message: &str) -> String {
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "--allow-empty", "-m", message]);
        git(root, &["rev-parse", "HEAD"])
    }

    fn new_repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        dir
    }

    const SCOPED: &str = "version: 1\nscopes:\n  src:\n    include: [\"src/**\", \"run.sh\"]\n    exclude: [\"**/*.md\"]\n  rest:\n    include: [\"**\"]\n    exclude: [\"src/**\"]\ndigest:\n  exclude: [\"**/*.lock\"]\n";

    // covers: C-211
    #[test]
    fn keys_are_equal_exactly_when_digests_are() {
        let dir = new_repository();
        let root = dir.path();
        let mut commits = Vec::new();
        write(root, "src/a.rs", "fn a() {}\n");
        write(root, "src/b.rs", "fn b() {}\n");
        write(root, "src/notes.md", "notes\n");
        write(root, "run.sh", "echo hi\n");
        write(root, "README.md", "one\n");
        write(root, "docs/guide.txt", "guide\n");
        write(root, "Cargo.lock", "one\n");
        commits.push(commit(root, "first"));
        // The same files under another commit.
        commits.push(commit(root, "empty"));
        // A change outside src, and to the documentation only.
        write(root, "README.md", "two\n");
        write(root, "docs/guide.txt", "guide two\n");
        commits.push(commit(root, "docs"));
        // A change digest.exclude leaves out of every scope.
        write(root, "Cargo.lock", "two\n");
        commits.push(commit(root, "lock"));
        // A change inside src.
        write(root, "src/a.rs", "fn a() { 1; }\n");
        commits.push(commit(root, "inside"));
        // A mode change, f to x.
        git(root, &["update-index", "--chmod=+x", "run.sh"]);
        commits.push(commit(root, "exec"));
        // A symbolic link, then another target.
        std::os::unix::fs::symlink("a.rs", root.join("src/link")).unwrap();
        commits.push(commit(root, "link"));
        std::fs::remove_file(root.join("src/link")).unwrap();
        std::os::unix::fs::symlink("b.rs", root.join("src/link")).unwrap();
        commits.push(commit(root, "relink"));
        // A file in src goes back as it was: the same scope files as an earlier tree.
        std::fs::remove_file(root.join("src/link")).unwrap();
        std::os::unix::fs::symlink("a.rs", root.join("src/link")).unwrap();
        commits.push(commit(root, "link back"));
        // A submodule, by its commit, then another commit.
        let first = commits[0].clone();
        let gitlink = format!("160000,{first},src/vendor");
        git(root, &["update-index", "--add", "--cacheinfo", &gitlink]);
        git(root, &["commit", "-q", "-m", "gitlink"]);
        commits.push(git(root, &["rev-parse", "HEAD"]));
        let gitlink = format!("160000,{},src/vendor", commits[1]);
        git(root, &["update-index", "--cacheinfo", &gitlink]);
        git(root, &["commit", "-q", "-m", "gitlink two"]);
        commits.push(git(root, &["rev-parse", "HEAD"]));

        let policy = Scoper::from_policy("acme/shop", SCOPED.as_bytes()).unwrap();
        let all = Scopes::default_scope(Vec::new());
        let fallback = fallback_scopes();
        let sets: [&Scopes; 3] = [&policy.scopes, &all, &fallback];
        let vcs = hushrun_vcs::git::Git::open(root, Options::default()).unwrap();

        // At each commit: each scope's D-5 digest, and its key from `git ls-tree -r`.
        let mut at: Vec<Vec<(String, String)>> = Vec::new();
        for sha in &commits {
            let listing = vcs.list(&Snapshot::Rev(sha.clone())).unwrap();
            let out = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["ls-tree", "-r", "-z", "--full-tree", sha])
                .output()
                .unwrap();
            let entries = entries_of_ls_tree(&out.stdout);
            // The kinds are D-3's, as the git adapter gives them.
            let mut kinds: Vec<(String, char)> =
                entries.iter().map(|e| (e.path.clone(), e.kind)).collect();
            kinds.sort();
            let listed: Vec<(String, char)> = listing
                .entries
                .iter()
                .map(|e| (e.path.clone(), e.kind.code()))
                .collect();
            assert_eq!(kinds, listed, "at {sha}");
            let mut row = Vec::new();
            for scopes in sets {
                for scope in scopes.iter() {
                    let digest = digest_scopes(&vcs, &listing, scopes, &[scope], false).unwrap();
                    row.push((
                        digest.scopes[0].digest.to_string(),
                        scope_key(scopes, scope, &entries),
                    ));
                }
            }
            at.push(row);
        }
        let (mut equal, mut different) = (0, 0);
        for i in 0..commits.len() {
            for j in 0..commits.len() {
                for (s, ((digest_i, key_i), (digest_j, key_j))) in
                    at[i].iter().zip(&at[j]).enumerate()
                {
                    assert_eq!(
                        digest_i == digest_j,
                        key_i == key_j,
                        "scope {s}, commits {i} and {j}"
                    );
                    if i < j {
                        match digest_i == digest_j {
                            true => equal += 1,
                            false => different += 1,
                        }
                    }
                }
            }
        }
        // Both answers happen, so the test says something either way.
        assert!(
            equal > 10 && different > 10,
            "{equal} equal, {different} different"
        );
    }

    // covers: C-211
    #[test]
    fn init_proposes_the_scopes_for_a_repository_without_hushrun_yaml() {
        let dir = new_repository();
        let root = dir.path();
        write(
            root,
            "Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        write(root, "src/lib.rs", "pub fn a() {}\n");
        write(root, "README.md", "# shop\n");
        write(root, "docs/guide.md", "guide\n");
        write(
            root,
            ".github/workflows/ci.yml",
            "name: ci\non: [push, pull_request]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: cargo test --workspace\n",
        );
        git(
            root,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/acme/shop.git",
            ],
        );
        commit(root, "first");

        let proposed = setup::proposed(root).unwrap();
        assert_eq!(
            proposed.checks,
            [ProposedCheck {
                name: "test".into(),
                scope: Some("code".into()),
                command: "cargo test --workspace".into(),
            }]
        );
        let scoper = Scoper::at_head("acme/shop", None, || Some(root.to_path_buf()));
        assert!(scoper.notes().is_empty(), "{:?}", scoper.notes());
        let test = scoper.scope_of("test", "cargo test --workspace");
        assert_eq!(test.name(), "code");
        // init's `code` leaves the documentation nothing names out.
        let entries = |readme: &str, lib: &str| {
            [
                entry("README.md", 'f', readme),
                entry("docs/guide.md", 'f', "1"),
                entry("src/lib.rs", 'f', lib),
            ]
        };
        let key =
            |tree: &str, readme: &str, lib: &str| scoper.key_at(&test, tree, &entries(readme, lib));
        assert_eq!(key("a", "1", "1"), key("b", "2", "1"));
        assert_ne!(key("b", "2", "1"), key("c", "2", "2"));
        assert_eq!(scoper.source(), FROM_INIT);
        // A check init doesn't run falls back.
        assert!(scoper.scope_of("e2e", "./ci/e2e.sh").is_fallback());
        assert_eq!(scoper.source(), FROM_INIT);
        // Nothing was written.
        assert!(!root.join(POLICY_FILE).exists());
        assert_eq!(git(root, &["status", "--porcelain"]), "");
    }
}
