//! \[ADR 0170\] \[ADR 0181\] The documentation a repository of one scope leaves out of it (C-15).
//! init keeps a repository in one scope when it can't split it, and then a change to the README
//! runs every check. Leaving the root's prose out, as a project's scope does, would skip a check
//! that should run wherever one reads it: rustdoc and doctests through
//! `include_str!("../README.md")`, a build script that reads `docs/`, a formatter, spell checker
//! or link checker that reads every Markdown file, a package's check of its readme, or a test
//! that walks the repository. init sees the first kinds by what the repository's files name and
//! what each wrapped check runs, and never the last.
//!
//! \[ADR 0181\] So init writes it: a file stays in when anything names it, and a wrapped check
//! that runs a tool that reads such files without naming them runs under a scope of every file,
//! `all`, while the others run under `code`, which leaves the documentation out. Whoever wants a
//! file back takes it out of `exclude`, or runs init with `--keep-docs`. Manifests, lockfiles,
//! tool configs and other data files are never documentation here: hushrun can't show that
//! nothing reads one, and a file left out wrongly makes a check skip that should have run.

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
    "spotless",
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

/// \[ADR 0181\] Whether `path`, a file at the root, is documentation: prose a check reads only
/// when something names it. Markdown, text, reStructuredText and AsciiDoc files, and the
/// licence and notice files and their kind whatever their extension, but not a text file a build
/// reads by its place, such as CMake's `CMakeLists.txt` or pip's `requirements.txt`.
fn is_prose(path: &str) -> bool {
    if path.contains('/') || !plain(path) {
        return false;
    }
    // What init writes for coding agents stays in, so that a second init finds what the first
    // left: a file the first wrote would otherwise be new documentation to the second.
    if WRITTEN_BY_INIT.contains(&path) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    if PROSE_NAMES
        .iter()
        .any(|name| stem == *name || stem.starts_with(&format!("{name}-")))
    {
        return true;
    }
    let read_by_place = lower == "cmakelists.txt"
        || lower == "runtime.txt"
        || lower.contains("requirements")
        || lower.contains("constraints");
    PROSE_EXTENSIONS
        .iter()
        .any(|extension| lower.ends_with(extension))
        && !read_by_place
}

/// \[ADR 0181\] Whether `path`, from the root, is documentation: prose at the root, as
/// [`is_prose`] says, or a file below `docs/`. The one answer init's exclusion, the run's guard
/// ([`unread`]), and `hushrun why` and `hushrun ready`'s sentence of what changed take (C-15,
/// C-176).
pub fn documentation(path: &str) -> bool {
    path.starts_with(&format!("{DOCS}/")) || is_prose(path)
}

/// The files at the root init writes for coding agents (C-24).
const WRITTEN_BY_INIT: &[&str] = &["AGENTS.md"];

/// The extensions of prose.
const PROSE_EXTENSIONS: &[&str] = &[".md", ".txt", ".rst", ".adoc"];

/// The names, in lower case and before any extension, of the documentation a repository keeps at
/// its root besides its Markdown: its licence, its notices and who wrote it.
const PROSE_NAMES: &[&str] = &[
    "license",
    "licence",
    "notice",
    "copying",
    "authors",
    "contributors",
    "patents",
];

/// \[ADR 0181\] The patterns of `hushrun.yaml`'s `exclude` that leave out the documentation at
/// `root` that nothing names: each prose file at the root, by name, and `docs/**`. Empty when
/// there is none, or the repository is too big to read.
pub fn left_out(root: &Path) -> Vec<String> {
    let Ok(tracked) = projects::tracked(root) else {
        return Vec::new();
    };
    if tracked.len() > MAX_FILES {
        return Vec::new();
    }
    let mut prose: BTreeSet<String> = tracked
        .iter()
        .filter(|path| is_prose(path))
        .cloned()
        .collect();
    let under_docs = |path: &str| path.starts_with(&format!("{DOCS}/"));
    let mut docs = tracked.iter().any(|path| under_docs(path));
    if prose.is_empty() && !docs {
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

/// \[ADR 0181\] What the repository's files say of the tools that read documentation without
/// naming it, which decides which wrapped checks read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readers {
    /// A tool's configuration at the root, or what says what runs names one: then a check that
    /// starts a task runner or a script hushrun can't see into may run it.
    pub named: bool,
    /// ESLint's Markdown plugin is named, so ESLint reads Markdown.
    pub markdown_plugin: bool,
}

impl Readers {
    /// As if the repository named every such tool: the most commands read the documentation.
    const ANY: Readers = Readers {
        named: true,
        markdown_plugin: true,
    };

    /// What the files git tracks at `root` say.
    pub fn of(root: &Path) -> Readers {
        let Ok(tracked) = projects::tracked(root) else {
            // Nothing read: as if every tool were there.
            return Readers {
                named: true,
                markdown_plugin: true,
            };
        };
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
        let mut readers = Readers {
            named: configured,
            markdown_plugin: false,
        };
        for path in tracked
            .iter()
            .filter(|path| says_what_runs(path) || eslint_config(path))
        {
            let Ok(bytes) = std::fs::read(root.join(path)) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            readers.markdown_plugin |= MARKDOWN_PLUGINS.iter().any(|name| text.contains(name));
            readers.named |= READERS.iter().any(|word| has_word(&text, word))
                || READER_COMMANDS.iter().any(|command| text.contains(command))
                || (text.contains("cargo publish") && text.contains("--dry-run"));
        }
        readers
    }
}

/// ESLint's plugins that lint Markdown.
const MARKDOWN_PLUGINS: &[&str] = &[
    "eslint-plugin-markdown",
    "@eslint/markdown",
    "eslint-plugin-mdx",
    "eslint-mdx",
];

/// Whether `path` is ESLint's configuration, which names its plugins.
fn eslint_config(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with(".eslintrc") || name.starts_with("eslint.config.")
}

/// \[ADR 0181\] What a check's command does with the documentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prose {
    /// It may read it without naming it: through this tool, or what it starts.
    Reads(String),
    No,
}

/// Programs that start what a repository's own files say: a task runner, a package manager's
/// script, a shell or a script of the repository's, whose commands hushrun doesn't follow.
const RUNNERS: &[&str] = &[
    "make",
    "gmake",
    "just",
    "task",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "sh",
    "bash",
    "zsh",
    "dash",
    "pwsh",
    "powershell",
    "python",
    "python3",
    "node",
    "deno",
    "nox",
    "tox",
    "rake",
    "invoke",
    "mage",
    "earthly",
    "nx",
    "turbo",
    "lerna",
    "gradle",
    "gradlew",
    "mvn",
    "mvnw",
    "xtask",
    "poetry",
    "uv",
    "pipenv",
    "hatch",
    "pdm",
    "composer",
    "lefthook",
];

/// Cargo's subcommands that build and test, and start nothing a repository names: any other,
/// such as an alias for `xtask`, may.
const CARGO_OWN: &[&str] = &[
    "test", "check", "clippy", "fmt", "build", "nextest", "doc", "bench", "llvm-cov", "hack",
    "deny", "audit", "machete", "udeps", "miri",
];

/// \[ADR 0181\] Whether `command`, a check's, may read the documentation without naming it: it
/// runs a tool that reads every Markdown file, or every file (`dprint`, `prettier`, `markdownlint`,
/// `typos`, `lychee`, `mdbook`, …), ESLint where its Markdown plugin is named, or, where
/// `readers` says the repository names such a tool, a task runner, a package manager's script or
/// a script of its own that may run it. The one answer init's scopes and the run take.
pub fn reads_prose(command: &str, readers: &Readers) -> Prose {
    let text = command.to_ascii_lowercase();
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(word) = READERS.iter().find(|word| has_word(&text, word)) {
        return Prose::Reads((*word).to_string());
    }
    if let Some(command) = READER_COMMANDS
        .iter()
        .find(|command| text.contains(*command))
    {
        return Prose::Reads((*command).to_string());
    }
    if readers.markdown_plugin && has_word(&text, "eslint") {
        return Prose::Reads("eslint".to_string());
    }
    if !readers.named {
        return Prose::No;
    }
    for segment in text.split(['&', '|', ';']) {
        let words: Vec<&str> = segment
            .split_whitespace()
            .skip_while(|word| word.contains('=') && !word.starts_with('-'))
            .collect();
        let Some(first) = words.first() else {
            continue;
        };
        let program = first.rsplit(['/', '\\']).next().unwrap_or(first);
        let program = program.strip_suffix(".cmd").unwrap_or(program);
        let script = first.contains('/')
            || [
                ".sh", ".ps1", ".py", ".js", ".mjs", ".cjs", ".ts", ".rb", ".pl",
            ]
            .iter()
            .any(|extension| program.ends_with(extension));
        let cargo = program == "cargo"
            && words
                .iter()
                .skip(1)
                .find(|word| !word.starts_with('-') && !word.starts_with('+'))
                .is_some_and(|sub| !CARGO_OWN.contains(sub));
        if script || cargo || RUNNERS.contains(&program) {
            return Prose::Reads(words.join(" "));
        }
    }
    Prose::No
}

/// \[ADR 0181\] [`reads_prose`] of `command`, a check's, in the repository at `root`, with what
/// the repository's files say ([`Readers::of`]), which are read only when they could change the
/// answer: when the command names no such tool itself and would read the documentation were
/// every tool named. What a check run since init, `hushrun why` and `hushrun ready` take.
pub fn reads_documentation(command: &str, root: &Path) -> Prose {
    if let Prose::Reads(tool) = reads_prose(command, &Readers::default()) {
        return Prose::Reads(tool);
    }
    if reads_prose(command, &Readers::ANY) == Prose::No {
        return Prose::No;
    }
    reads_prose(command, &Readers::of(root))
}

/// \[ADR 0181\] Why a check that reads the documentation can't skip, nor be recorded, under its
/// scope: the scope leaves the documentation out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// The tool, or what starts it, that may read the documentation.
    pub tool: String,
    /// The scope that leaves it out.
    pub scope: String,
    /// Whether a file it leaves out is Markdown.
    pub markdown: bool,
    /// Another scope that holds every file of the documentation this one leaves out: `all` when
    /// it does, else the first by name.
    pub instead: Option<String>,
}

impl Unread {
    /// What the run says after `<NAME> running: `, and `ready` and `why` after theirs.
    pub fn says(&self) -> String {
        let what = if self.markdown {
            "Markdown"
        } else {
            "documentation"
        };
        let then = match &self.instead {
            Some(scope) => format!("run it with --scope {scope}"),
            None => "run it under a scope that holds it".to_string(),
        };
        format!(
            "{} reads {what}, which scope {} leaves out; {then}",
            self.tool, self.scope
        )
    }
}

/// \[ADR 0181\] The run's guard (C-14, C-15), the one function that decides it: a check whose
/// command is `command`, under `scope` of `scopes`, in the repository at `root` whose files are
/// `paths`, may read documentation the scope leaves out. Then a pass under the scope's key would
/// skip it after a change to only that documentation, so it never skips there, and records
/// nothing there. That is when the scope's own `exclude` takes out a file of the documentation
/// ([`documentation`]) its `include` holds and `digest.exclude` doesn't take out, and the command
/// reads the documentation ([`reads_documentation`]). `None` otherwise, as for every scope with
/// no `exclude`.
pub fn unread<'a>(
    command: &str,
    scopes: &hushrun_core::scope::Scopes,
    scope: &str,
    paths: impl IntoIterator<Item = &'a str>,
    root: &Path,
) -> Option<Unread> {
    let selected = scopes.get(scope)?;
    // Cheap first: a scope that leaves nothing out, or a command that reads nothing whatever the
    // repository names.
    if selected.exclude.is_empty() || reads_prose(command, &Readers::ANY) == Prose::No {
        return None;
    }
    let left: Vec<&str> = paths
        .into_iter()
        .filter(|path| documentation(path))
        .filter(|path| {
            let membership = scopes.membership(selected, path);
            membership.included_by.is_some()
                && membership.excluded_by.is_some()
                && membership.globally_excluded_by.is_none()
        })
        .collect();
    if left.is_empty() {
        return None;
    }
    let Prose::Reads(tool) = reads_documentation(command, root) else {
        return None;
    };
    let instead = scopes
        .iter()
        .filter(|other| other.name != selected.name)
        .filter(|other| left.iter().all(|path| scopes.contains(other, path)))
        .min_by_key(|other| (other.name.as_str() != ALL, other.name.as_str()))
        .map(|other| other.name.to_string());
    Some(Unread {
        tool,
        scope: selected.name.to_string(),
        markdown: left
            .iter()
            .any(|path| path.to_ascii_lowercase().ends_with(".md")),
        instead,
    })
}

/// \[ADR 0181\] The documentation init leaves out, and the scopes it writes for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The `exclude` patterns of scope `code`.
    pub left_out: Vec<String>,
    /// The wrapped checks' commands that read it, and the tool each runs: they run under scope
    /// `all`, of every file. Empty when none does, and then there is no such scope.
    pub readers: Vec<(String, String)>,
}

/// The scope of every file, for the checks that read the documentation.
pub const ALL: &str = "all";
/// The scope that leaves the documentation out.
pub const CODE: &str = "code";

impl Written {
    /// The scope a wrapped check whose command is `command` runs under.
    pub fn scope_for(&self, command: &str) -> &'static str {
        match self.readers.iter().any(|(reader, _)| reader == command) {
            true => ALL,
            false => CODE,
        }
    }
}

/// \[ADR 0181\] What init does with the documentation of a repository of one scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OneScope {
    /// Nothing: there is none to leave out, or `--keep-docs`.
    Nothing,
    /// It leaves it out.
    Write(Written),
    /// It leaves `left_out` in, though nothing names it: why.
    Kept { left_out: Vec<String>, why: String },
}

/// \[ADR 0181\] What init does with `left_out`, the documentation nothing names: `wrapping` are
/// the commands init wraps now, `running` those that run through hushrun already, each without
/// `--scope`, which init leaves as they are. A check that reads the documentation needs a scope
/// of every file, and then each line must say its scope: a line already there can't. So it is
/// written unless a line already there reads it, or one that reads it is new and lines are there
/// already; and not at all where no check runs through hushrun.
pub fn decide(
    left_out: Vec<String>,
    wrapping: &[String],
    running: &[String],
    readers: &Readers,
    keep: bool,
) -> OneScope {
    // With no check through hushrun, nothing skips: a scope changes nothing.
    if left_out.is_empty() || keep || (wrapping.is_empty() && running.is_empty()) {
        return OneScope::Nothing;
    }
    let reading = |commands: &[String]| -> Vec<(String, String)> {
        commands
            .iter()
            .filter_map(|command| match reads_prose(command, readers) {
                Prose::Reads(tool) => Some((command.clone(), tool)),
                Prose::No => None,
            })
            .collect()
    };
    if let Some((command, tool)) = reading(running).into_iter().next() {
        return OneScope::Kept {
            left_out,
            why: format!("`{command}` runs through hushrun already, and {tool} may read them"),
        };
    }
    let readers = reading(wrapping);
    if let (false, Some(command)) = (readers.is_empty(), running.first()) {
        return OneScope::Kept {
            why: format!(
                "{} may read them, so its check needs a scope of every file, and `{command}` runs through hushrun already without one",
                readers[0].1
            ),
            left_out,
        };
    }
    OneScope::Write(Written { left_out, readers })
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
                | "build.gradle"
                | "build.gradle.kts"
                | "pom.xml"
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
        // A `.md` file's text is prose, and names nothing a check reads; \[ADR 0181\] nor does the
        // other prose at the root, such as a licence that names another.
        if !meta.is_file() || file.ends_with(".md") || is_prose(file) {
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

/// The files `patterns` name, as the plan says them: `docs/` for `docs/**`.
pub fn shown(patterns: &[String]) -> String {
    let shown: Vec<String> = patterns
        .iter()
        .map(|p| p.strip_suffix("**").unwrap_or(p).to_string())
        .collect();
    listed(&shown)
}

/// The tools the checks that read the documentation run, as a sentence lists them.
pub fn tools(written: &Written) -> String {
    let mut tools: Vec<String> = Vec::new();
    for (_, tool) in &written.readers {
        if !tools.contains(tool) {
            tools.push(tool.clone());
        }
    }
    listed(&tools)
}

/// \[ADR 0181\] What the plan says of the documentation init leaves out: exactly which files,
/// which checks keep reading every file, and how to put a file back.
pub fn text(written: &Written) -> String {
    let mut text = format!(
        "init leaves {} out of scope {CODE}, which the wrapped checks run under: nothing in the repository names them, so a change to only those skips the checks.",
        shown(&written.left_out)
    );
    if !written.readers.is_empty() {
        text.push_str(&format!(
            " A check that runs {} runs under scope {ALL}, of every file, since it may read them.",
            tools(written)
        ));
    }
    text.push_str(" To put a file back, take it out of exclude in hushrun.yaml; hushrun init --keep-docs leaves them in.");
    text
}

/// \[ADR 0181\] What the plan says when init leaves the documentation in, though nothing names
/// it: `patterns`, and why.
pub fn kept_text(patterns: &[String], why: &str) -> String {
    format!(
        "init leaves {} in the one scope, though nothing names them: {why}, so a change to only those runs every check.",
        shown(patterns)
    )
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
        // \[ADR 0181\] A tool that reads every Markdown file, configured at the root or run by
        // CI or a task, leaves them in only for the checks that may run it: the readers.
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
            assert_eq!(left_out(dir.path()), ["README.md", "docs/**"], "{extra:?}");
            assert!(Readers::of(dir.path()).named, "{extra:?}");
        }
        // A word inside another, or a host, is no reader and no name.
        let dir = repo(&with(&[
            docs[0],
            docs[1],
            ("scripts/x.sh", "# nodprintable; see https://docs.rs/shop\n"),
        ]));
        assert_eq!(left_out(dir.path()), ["README.md", "docs/**"]);
    }

    /// \[ADR 0181\] The licence and the other prose at the root is documentation too, but a text
    /// file a build reads by its place, and a data file, never is.
    // covers: C-15
    #[test]
    fn licences_and_text_are_documentation_and_manifests_never() {
        let dir = repo(&with(&[
            ("LICENSE", "MIT\n"),
            ("LICENSE-APACHE", "Apache\n"),
            ("NOTICE.txt", "notice\n"),
            ("COPYING", "GPL\n"),
            ("AUTHORS", "ana\n"),
            ("notes.txt", "notes\n"),
            ("guide.rst", "guide\n"),
            ("CMakeLists.txt", "project(shop)\n"),
            ("requirements.txt", "pytest\n"),
            ("tsconfig.json", "{}\n"),
            ("data.xml", "<a/>\n"),
            ("Cargo.lock", "version = 4\n"),
        ]));
        assert_eq!(
            left_out(dir.path()),
            [
                "AUTHORS",
                "COPYING",
                "LICENSE",
                "LICENSE-APACHE",
                "NOTICE.txt",
                "guide.rst",
                "notes.txt"
            ]
        );
        // A manifest that names its licence file keeps it in, as `cargo package` reads it.
        let dir = repo(&[
            (
                "Cargo.toml",
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nlicense-file = \"LICENSE\"\n",
            ),
            ("src/lib.rs", "\n"),
            ("LICENSE", "MIT\n"),
            ("README.md", "# shop\n"),
        ]);
        assert_eq!(left_out(dir.path()), ["README.md"]);
    }

    /// \[ADR 0181\] Which checks may read the documentation: a tool that reads every Markdown
    /// file, ESLint with its Markdown plugin, and, where the repository names such a tool, what
    /// starts something hushrun can't see into.
    // covers: C-15
    #[test]
    fn a_check_reads_the_documentation_by_what_it_runs() {
        let none = Readers::default();
        let named = Readers {
            named: true,
            markdown_plugin: false,
        };
        let reads = |command: &str, readers: &Readers| match reads_prose(command, readers) {
            Prose::Reads(tool) => Some(tool),
            Prose::No => None,
        };
        assert_eq!(reads("dprint check", &none).as_deref(), Some("dprint"));
        assert_eq!(
            reads("npx prettier --check .", &none).as_deref(),
            Some("prettier")
        );
        assert_eq!(
            reads("eslint . && markdownlint-cli2 '**/*.md'", &none).as_deref(),
            Some("markdownlint")
        );
        for plain in [
            "vitest run",
            "cargo test --workspace",
            "tsc --noEmit",
            "go test ./...",
        ] {
            assert_eq!(reads(plain, &named), None, "{plain}");
        }
        // What starts what the repository names, only where it names a reader.
        assert_eq!(reads("make lint", &none), None);
        for hidden in [
            "make lint",
            "npm run lint:md",
            "cargo xtask lint",
            "sh scripts/check.sh",
        ] {
            assert!(reads(hidden, &named).is_some(), "{hidden}");
        }
        assert_eq!(reads("eslint .", &named), None);
        let plugin = Readers {
            named: false,
            markdown_plugin: true,
        };
        assert_eq!(reads("eslint .", &plugin).as_deref(), Some("eslint"));
    }

    /// \[ADR 0181\] init writes the scopes unless a line it leaves as it is would need one.
    // covers: C-15
    #[test]
    fn init_writes_the_scopes_unless_a_line_it_leaves_would_need_one() {
        let readers = Readers::default();
        let docs = || vec!["README.md".to_string()];
        let lines = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            decide(docs(), &lines(&["vitest run"]), &[], &readers, false),
            OneScope::Write(Written {
                left_out: docs(),
                readers: Vec::new()
            })
        );
        let OneScope::Write(written) = decide(
            docs(),
            &lines(&["vitest run", "dprint check"]),
            &[],
            &readers,
            false,
        ) else {
            panic!()
        };
        assert_eq!(written.scope_for("dprint check"), ALL);
        assert_eq!(written.scope_for("vitest run"), CODE);
        // One scope serves lines already there that read nothing.
        assert!(matches!(
            decide(docs(), &[], &lines(&["vitest run"]), &readers, false),
            OneScope::Write(_)
        ));
        // A line already there reads it, or a new one does beside lines already there.
        assert!(matches!(
            decide(docs(), &[], &lines(&["dprint check"]), &readers, false),
            OneScope::Kept { .. }
        ));
        assert!(matches!(
            decide(
                docs(),
                &lines(&["dprint check"]),
                &lines(&["vitest run"]),
                &readers,
                false
            ),
            OneScope::Kept { .. }
        ));
        // --keep-docs, nothing to leave out, or no check through hushrun.
        let checks = lines(&["vitest run"]);
        assert_eq!(
            decide(docs(), &checks, &[], &readers, true),
            OneScope::Nothing
        );
        assert_eq!(
            decide(Vec::new(), &checks, &[], &readers, false),
            OneScope::Nothing
        );
        assert_eq!(decide(docs(), &[], &[], &readers, false), OneScope::Nothing);
    }

    /// The scopes init writes: `code`, which leaves `left_out` out, and `all`.
    fn inits_scopes(left_out: &[&str]) -> hushrun_core::scope::Scopes {
        use hushrun_core::glob::Pattern;
        use hushrun_core::names::ScopeName;
        use hushrun_core::scope::{Scope, Scopes};
        let patterns = |list: &[&str]| -> Vec<Pattern> {
            list.iter().map(|p| Pattern::new(p).unwrap()).collect()
        };
        let scope = |name: &str, exclude: &[&str]| Scope {
            name: ScopeName::new(name).unwrap(),
            include: patterns(&["**"]),
            exclude: patterns(exclude),
            external: Vec::new(),
        };
        Scopes::new(vec![scope(CODE, left_out), scope(ALL, &[])], Vec::new())
    }

    /// \[ADR 0181\] item 6: a check that reads the documentation never skips, nor is recorded,
    /// under a scope that leaves it out; any other check, and any other scope, is as before.
    // covers: C-14, C-15
    #[test]
    fn the_run_guards_a_reader_under_a_scope_that_leaves_the_documentation_out() {
        // Not a repository: what its files say of readers is unknown, so every reader counts.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let scopes = inits_scopes(&["README.md", "LICENSE", "docs/**"]);
        let files = ["README.md", "LICENSE", "docs/guide.md", "src/lib.rs"];
        let guard = |command: &str, scope: &str| unread(command, &scopes, scope, files, root);
        assert_eq!(
            guard("dprint check", CODE),
            Some(Unread {
                tool: "dprint".to_string(),
                scope: CODE.to_string(),
                markdown: true,
                instead: Some(ALL.to_string()),
            })
        );
        assert_eq!(
            guard("dprint check", CODE).unwrap().says(),
            "dprint reads Markdown, which scope code leaves out; run it with --scope all"
        );
        // What starts a tool, where the repository may name one.
        assert!(guard("make lint", CODE).is_some());
        // A check that reads nothing, and a scope of every file, are as before.
        for plain in ["cargo test --workspace", "vitest run", "go test ./..."] {
            assert_eq!(guard(plain, CODE), None, "{plain}");
        }
        assert_eq!(guard("dprint check", ALL), None);
        // A scope that leaves out only documentation the repository doesn't have, or only code,
        // leaves none of it out.
        let none = unread("dprint check", &scopes, CODE, ["src/lib.rs"], root);
        assert_eq!(none, None);
        let code_only = inits_scopes(&["src/generated/**"]);
        let files = ["README.md", "src/generated/a.rs"];
        assert_eq!(unread("dprint check", &code_only, CODE, files, root), None);
        // The licence alone is documentation, not Markdown; and with no scope that holds it,
        // nothing names one.
        let licence = {
            use hushrun_core::glob::Pattern;
            use hushrun_core::names::ScopeName;
            use hushrun_core::scope::{Scope, Scopes};
            Scopes::new(
                vec![Scope {
                    name: ScopeName::new(CODE).unwrap(),
                    include: vec![Pattern::new("**").unwrap()],
                    exclude: vec![Pattern::new("LICENSE").unwrap()],
                    external: Vec::new(),
                }],
                Vec::new(),
            )
        };
        assert_eq!(
            unread("typos", &licence, CODE, ["LICENSE", "src/lib.rs"], root)
                .unwrap()
                .says(),
            "typos reads documentation, which scope code leaves out; run it under a scope that holds it"
        );
    }

    /// \[ADR 0181\] What a repository's files say decides what a task runner's check reads, and
    /// they are read only when that could change the answer.
    // covers: C-15
    #[test]
    fn what_a_runner_reads_is_what_the_repository_names() {
        let quiet = repo(&with(&[("README.md", "# shop\n")]));
        assert_eq!(reads_documentation("make lint", quiet.path()), Prose::No);
        assert_eq!(
            reads_documentation("dprint check", quiet.path()),
            Prose::Reads("dprint".to_string())
        );
        let named = repo(&with(&[("README.md", "# shop\n"), ("typos.toml", "\n")]));
        assert_eq!(
            reads_documentation("make lint", named.path()),
            Prose::Reads("make lint".to_string())
        );
        assert_eq!(reads_documentation("cargo test", named.path()), Prose::No);
    }

    // covers: C-15
    #[test]
    fn the_plan_says_which_files_and_how_to_put_one_back() {
        let written = Written {
            left_out: vec!["README.md".to_string(), "docs/**".to_string()],
            readers: Vec::new(),
        };
        assert_eq!(
            text(&written),
            "init leaves README.md and docs/ out of scope code, which the wrapped checks run under: nothing in the repository names them, so a change to only those skips the checks. To put a file back, take it out of exclude in hushrun.yaml; hushrun init --keep-docs leaves them in."
        );
        let written = Written {
            readers: vec![("dprint check".to_string(), "dprint".to_string())],
            ..written
        };
        assert!(
            text(&written).contains(
                "A check that runs dprint runs under scope all, of every file, since it may read them."
            ),
            "{}",
            text(&written)
        );
    }
}
