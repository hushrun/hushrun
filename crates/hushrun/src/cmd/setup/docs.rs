//! \[ADR 0171\] The documentation a repository of one scope could leave out of it, for a person to
//! decide (C-15). init keeps a repository in one scope when it can't split it, and then a change
//! to the README runs every check. Leaving the root's prose out, as a project's scope does, would
//! skip a check that should run wherever one reads it: rustdoc and doctests through
//! `include_str!("../README.md")`, a build script that reads `docs/`, a formatter, spell checker
//! or link checker that reads every Markdown file, a package's check of its readme, or a test
//! that walks the repository. init can see the first kinds by what the repository's files name
//! and run, and never the last. So it writes nothing: it lists what nothing it can read names,
//! with the lines of `hushrun.yaml` that would leave it out, and a person decides.

use std::collections::BTreeSet;
use std::path::Path;

use super::projects;

/// The directory of documentation a repository often has.
const DOCS: &str = "docs";

/// The words that run a tool that reads Markdown files, or every file, without naming them: a
/// formatter, a linter, a spell checker, a link checker, a site's or a book's build, a readme's
/// generator, or what runs hooks of any kind. A word counts on its own, not inside another.
const READERS: &[&str] = &[
    "dprint",
    "prettier",
    "markdownlint",
    "markdownlint-cli2",
    "mdformat",
    "rumdl",
    "remark",
    "textlint",
    "vale",
    "alex",
    "proselint",
    "write-good",
    "typos",
    "codespell",
    "cspell",
    "misspell",
    "spellcheck",
    "hunspell",
    "aspell",
    "lychee",
    "markdown-link-check",
    "linkinator",
    "mlc",
    "mdbook",
    "mkdocs",
    "sphinx",
    "sphinx-build",
    "docusaurus",
    "vitepress",
    "vuepress",
    "zola",
    "hugo",
    "jekyll",
    "doctoc",
    "embedme",
    "markdown-toc",
    "cargo-readme",
    "cargo-rdme",
    "cargo-sync-readme",
    "pre-commit",
    "prek",
    "lefthook",
    "editorconfig-checker",
    "eclint",
    "super-linter",
    "megalinter",
    "mega-linter",
];

/// Commands of more than one word that read the files a package holds, or Markdown.
const READER_COMMANDS: &[&str] = &[
    "cargo package",
    "cargo readme",
    "cargo rdme",
    "cargo sync-readme",
    "cargo spellcheck",
    "deno fmt",
    "trunk check",
];

/// The files at the root that say a repository runs such a tool: its configuration. A name that
/// ends in `*` is the start of one.
const READER_FILES: &[&str] = &[
    ".dprint.json",
    ".dprint.jsonc",
    "dprint.json",
    "dprint.jsonc",
    ".prettierrc*",
    "prettier.config.*",
    ".markdownlint*",
    ".mdformat.toml",
    ".rumdl.toml",
    "rumdl.toml",
    ".remarkrc*",
    ".textlintrc*",
    ".vale.ini",
    "typos.toml",
    "_typos.toml",
    ".typos.toml",
    ".codespellrc",
    "cspell.*",
    ".cspell.*",
    "cspell-dict*",
    ".spellcheck.*",
    "spellcheck.toml",
    "lychee.toml",
    ".lycheeignore",
    "book.toml",
    "mkdocs.yml",
    "mkdocs.yaml",
    ".pre-commit-config.yaml",
    ".pre-commit-config.yml",
    "lefthook.yml",
    "lefthook.yaml",
    ".editorconfig-checker.json",
    ".ecrc",
    ".mega-linter.yml",
];

/// A repository past either of these says nothing: hushrun can't read all it would have to.
const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 256 << 20;

/// The patterns of `hushrun.yaml`'s `exclude` that would leave out the documentation at `root`
/// that nothing init can read names or runs: each of the root's Markdown files, by name, and
/// `docs/**`. Empty when there is none, or the repository runs a tool that reads such files, or
/// it is too big to read.
pub fn left_out(root: &Path) -> Vec<String> {
    let Ok(tracked) = projects::tracked(root) else {
        return Vec::new();
    };
    if tracked.len() > MAX_FILES {
        return Vec::new();
    }
    let mut prose: BTreeSet<String> = tracked
        .iter()
        .filter(|path| !path.contains('/') && path.ends_with(".md") && plain(path))
        .cloned()
        .collect();
    let under_docs = |path: &str| path.starts_with(&format!("{DOCS}/"));
    let mut docs = tracked.iter().any(|path| under_docs(path));
    if prose.is_empty() && !docs {
        return Vec::new();
    }
    if runs_a_reader(root, &tracked) {
        return Vec::new();
    }
    // What the repository's files name, the docs' own files only once they stay in.
    let mut budget = 0u64;
    let outside: Vec<&String> = tracked.iter().filter(|path| !under_docs(path)).collect();
    if names(root, &outside, &mut prose, &mut docs, &mut budget).is_err() {
        return Vec::new();
    }
    if !docs {
        let inside: Vec<&String> = tracked.iter().filter(|path| under_docs(path)).collect();
        if names(root, &inside, &mut prose, &mut docs, &mut budget).is_err() {
            return Vec::new();
        }
    }
    let mut patterns: Vec<String> = prose.into_iter().collect();
    if docs {
        patterns.push(format!("{DOCS}/**"));
    }
    patterns
}

/// Whether the repository runs a tool that reads Markdown files without naming them: its
/// configuration at the root, or its name in what says what runs, CI's files, task runners',
/// hooks', package manifests and scripts.
fn runs_a_reader(root: &Path, tracked: &BTreeSet<String>) -> bool {
    let configured = tracked
        .iter()
        .filter(|path| !path.contains('/'))
        .any(|path| {
            READER_FILES
                .iter()
                .any(|name| match name.strip_suffix('*') {
                    Some(start) => path.starts_with(start),
                    None => path == name,
                })
        });
    if configured {
        return true;
    }
    tracked
        .iter()
        .filter(|path| says_what_runs(path))
        .any(|path| {
            let Ok(bytes) = std::fs::read(root.join(path)) else {
                return false;
            };
            let text = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            READERS.iter().any(|word| has_word(&text, word))
                || READER_COMMANDS.iter().any(|command| text.contains(command))
                || (text.contains("cargo publish") && text.contains("--dry-run"))
        })
}

/// Whether `path` says what a repository runs: a CI file, a task runner's file, a hook's, a
/// package manifest, or a script of its own.
fn says_what_runs(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    let under =
        |dir: &str| path.starts_with(&format!("{dir}/")) || path.contains(&format!("/{dir}/"));
    under(".github")
        || under(".gitlab")
        || under(".circleci")
        || under(".buildkite")
        || under(".azure-pipelines")
        || under(".husky")
        || under(".cargo")
        || under("xtask")
        || under("scripts")
        || under("script")
        || under("ci")
        || matches!(
            lower.as_str(),
            ".gitlab-ci.yml"
                | "azure-pipelines.yml"
                | "jenkinsfile"
                | "appveyor.yml"
                | ".appveyor.yml"
                | ".travis.yml"
                | "package.json"
                | "makefile"
                | "gnumakefile"
                | "justfile"
                | ".justfile"
                | "taskfile.yml"
                | "taskfile.yaml"
                | "tox.ini"
                | "noxfile.py"
                | "pyproject.toml"
                | "rakefile"
                | "cargo.toml"
        )
        || lower.ends_with(".mk")
        || lower.ends_with(".just")
        || lower.ends_with(".sh")
        || lower.ends_with(".ps1")
}

/// Whether `text`, in lower case, holds `word` on its own: not inside a longer name.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        !before.is_some_and(|c| part(c) || c == '-') && !after.is_some_and(part)
    })
}

/// Takes out of `prose` each file that one of `files` names, and clears `docs` when one names
/// the docs' directory: by its name, in any case, as a path holds it or a link leads to it, a
/// link of any name. A Markdown file's text is read for nothing. A
/// Cargo manifest's `readme` names its file for `cargo package` alone, which [`READER_COMMANDS`]
/// counts, unless a file reads it through `CARGO_PKG_README`. An error when the files are too
/// many bytes to read.
fn names(
    root: &Path,
    files: &[&String],
    prose: &mut BTreeSet<String>,
    docs: &mut bool,
    budget: &mut u64,
) -> Result<(), ()> {
    let mut texts = Vec::new();
    for file in files {
        let path = root.join(file);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // A link reads what it leads to, under any name.
            let Some(target) = std::fs::read_link(&path)
                .ok()
                .and_then(|link| link.to_str().map(str::to_string))
                .and_then(|link| {
                    let base = file.rsplit_once('/').map_or("", |(dir, _)| dir);
                    projects::normal(&projects::joined(base, &link))
                })
            else {
                continue;
            };
            prose.remove(&target);
            if target == DOCS || target.starts_with(&format!("{DOCS}/")) {
                *docs = false;
            }
            continue;
        }
        // A `.md` file's text is prose, and names nothing a check reads.
        if !meta.is_file() || file.ends_with(".md") {
            continue;
        }
        *budget += meta.len();
        if *budget > MAX_BYTES {
            return Err(());
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let manifest = file.rsplit('/').next() == Some("Cargo.toml");
        texts.push((
            manifest,
            String::from_utf8_lossy(&bytes).to_ascii_lowercase(),
        ));
    }
    let through_cargo = texts
        .iter()
        .any(|(_, text)| text.contains("cargo_pkg_readme"));
    for (manifest, text) in &texts {
        let text: String = match manifest & !through_cargo {
            true => text
                .lines()
                .filter(|line| !line.trim_start().starts_with("readme"))
                .collect::<Vec<_>>()
                .join("\n"),
            false => text.clone(),
        };
        prose.retain(|file| !text.contains(&file.to_ascii_lowercase()));
        if *docs && names_docs(&text) {
            *docs = false;
        }
    }
    Ok(())
}

/// Whether `text`, in lower case, names the docs' directory: `docs` as a part of a path, after
/// nothing that makes it part of a longer name and before a `/`, a `\`, a quote, a space, a
/// bracket or a comma, or at the end. `docs.rs` is a host; `https://…/docs/` counts, which only
/// costs a run.
fn names_docs(text: &str) -> bool {
    text.match_indices(DOCS).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + DOCS.len()..].chars().next();
        let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
        !before.is_some_and(part)
            && after.is_none_or(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '/' | '\\' | '"' | '\'' | '`' | ')' | ']' | ',' | ';' | ':'
                    )
            })
    })
}

/// Whether a pattern can hold `path` as it is.
fn plain(path: &str) -> bool {
    !path.contains(['*', '?', '[', ']', '{', '}', '"', '\\'])
}

/// \[ADR 0171\] The lines that would leave `patterns` out of the one scope: a scope of its own,
/// which every `hushrun run` without `--scope` takes, in a `hushrun.yaml` there is, or in a new one
/// that names `repository`.
pub fn lines(patterns: &[String], repository: Option<&str>) -> Vec<String> {
    let quoted: Vec<String> = patterns.iter().map(|p| format!("\"{p}\"")).collect();
    let mut lines = Vec::new();
    if let Some(repository) = repository {
        lines.push("version: 1".to_string());
        lines.push(format!("repository: {repository}"));
    }
    lines.push("scopes:".to_string());
    lines.push("  code:".to_string());
    lines.push("    include: [\"**\"]".to_string());
    lines.push(format!("    exclude: [{}]", quoted.join(", ")));
    lines
}

/// \[ADR 0171\] What the plan says of `patterns`, then the lines to use, each indented.
pub fn text(patterns: &[String], repository: Option<&str>) -> String {
    let shown: Vec<String> = patterns
        .iter()
        .map(|p| p.strip_suffix("**").unwrap_or(p).to_string())
        .collect();
    let file = match repository {
        Some(_) => "a new hushrun.yaml",
        None => "hushrun.yaml",
    };
    let mut text = format!(
        "Nothing init can read names or runs {}, but a change to only those runs every check. init doesn't leave them out itself: it can't see a check that reads files it doesn't name, such as a test that reads every file of the repository. If none does, leave them out with this in {file}:",
        listed(&shown)
    );
    for line in lines(patterns, repository) {
        text.push_str("\n  ");
        text.push_str(&line);
    }
    text
}

/// `items` as a sentence lists them: `a`, `a and b`, `a, b and c`.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository of `files`, all committed.
    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        hushrun_testkit::git::init(dir.path(), "sha1");
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        hushrun_testkit::git::commit_all(dir.path(), "init");
        dir
    }

    const CRATE: [(&str, &str); 3] = [
        (
            "Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nreadme = \"README.md\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn add(a: u32, b: u32) -> u32 { a + b }\n",
        ),
        (
            ".github/workflows/ci.yml",
            "on: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v5\n      - run: cargo test\n",
        ),
    ];

    fn with(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
        CRATE.iter().copied().chain(extra.iter().copied()).collect()
    }

    // covers: C-15
    #[test]
    fn the_roots_prose_and_docs_that_nothing_names_could_be_left_out() {
        let dir = repo(&with(&[
            ("README.md", "# shop\n"),
            ("CHANGELOG.md", "# 0.1.0\n"),
            ("docs/guide.md", "# Guide\n"),
            ("docs/logo.svg", "<svg/>\n"),
            ("crates/a/README.md", "# a\n"),
        ]));
        // The manifest's `readme` is `cargo package`'s, which nothing runs; a crate's own README
        // isn't the root's.
        assert_eq!(
            left_out(dir.path()),
            ["CHANGELOG.md", "README.md", "docs/**"]
        );
        // Nothing to leave out says nothing.
        assert!(left_out(repo(&CRATE).path()).is_empty());
    }

    /// What a check may read stays in: whatever a file names, a link leads to, or a tool reads
    /// without naming it.
    // covers: C-15
    #[test]
    fn what_a_check_may_read_stays_in() {
        let docs = [("README.md", "# shop\n"), ("docs/guide.md", "# Guide\n")];
        // rustdoc and doctests read the README.
        let dir = repo(&with(&[
            docs[0],
            docs[1],
            (
                "src/main.rs",
                "#![doc = include_str!(\"../README.md\")]\nfn main() {}\n",
            ),
        ]));
        assert_eq!(left_out(dir.path()), ["docs/**"]);
        // A build script reads the docs, as starship's reads its presets there; then what the
        // docs' own files name counts too.
        let dir = repo(&with(&[
            docs[0],
            docs[1],
            (
                "build.rs",
                "fn main() { std::fs::read_dir(\"docs/presets\").unwrap(); }\n",
            ),
            ("docs/presets/a.toml", "# see README.md\n"),
        ]));
        assert!(
            left_out(dir.path()).is_empty(),
            "{:?}",
            left_out(dir.path())
        );
        // `CARGO_PKG_README` reads what the manifest's `readme` names.
        let dir = repo(&with(&[
            docs[0],
            (
                "src/lib.rs",
                "#![doc = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", env!(\"CARGO_PKG_README\")))]\n",
            ),
        ]));
        assert!(left_out(dir.path()).is_empty());
        // A link reads what it leads to, under another name.
        #[cfg(unix)]
        {
            let dir = repo(&with(&[docs[0]]));
            std::fs::create_dir_all(dir.path().join("crates/a")).unwrap();
            std::os::unix::fs::symlink("../../README.md", dir.path().join("crates/a/INTRO.md"))
                .unwrap();
            hushrun_testkit::git::commit_all(dir.path(), "a link");
            assert!(left_out(dir.path()).is_empty());
        }
        // A tool that reads every Markdown file, configured at the root or run by CI or a task.
        for extra in [
            (".dprint.json", "{}\n"),
            ("typos.toml", "\n"),
            (".pre-commit-config.yaml", "repos: []\n"),
            ("justfile", "lint:\n    markdownlint-cli2 '**/*.md'\n"),
            (
                ".github/workflows/docs.yml",
                "on: push\njobs:\n  links:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: lycheeverse/lychee-action@v2\n",
            ),
            (
                ".github/workflows/package.yml",
                "on: push\njobs:\n  package:\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo   package --locked\n",
            ),
        ] {
            let dir = repo(&with(&[docs[0], docs[1], extra]));
            assert!(left_out(dir.path()).is_empty(), "{extra:?}");
        }
        // A word inside another, or a host, is no reader and no name.
        let dir = repo(&with(&[
            docs[0],
            docs[1],
            ("scripts/x.sh", "# nodprintable; see https://docs.rs/shop\n"),
        ]));
        assert_eq!(left_out(dir.path()), ["README.md", "docs/**"]);
    }

    // covers: C-15
    #[test]
    fn the_plan_gives_the_lines_to_use() {
        let patterns = vec!["README.md".to_string(), "docs/**".to_string()];
        assert_eq!(
            text(&patterns, None),
            "Nothing init can read names or runs README.md and docs/, but a change to only those runs every check. init doesn't leave them out itself: it can't see a check that reads files it doesn't name, such as a test that reads every file of the repository. If none does, leave them out with this in hushrun.yaml:\n  scopes:\n    code:\n      include: [\"**\"]\n      exclude: [\"README.md\", \"docs/**\"]"
        );
        assert_eq!(
            lines(&patterns, Some("github.com/acme/shop"))[..2],
            ["version: 1", "repository: github.com/acme/shop"]
        );
    }
}
