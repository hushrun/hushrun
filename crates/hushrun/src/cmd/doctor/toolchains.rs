//! \[ADR 0167\] `hushrun doctor`'s `toolchain` lines, in a sandbox or with `--hosts` (C-140): what
//! the repository's files ask of Rust, Node and Go, against what this machine has, a line each,
//! with what fixes a mismatch. A hosted sandbox ships one of each, often older than a repository
//! needs, and a person otherwise sees only the build's error.
//!
//! Whether a version meets what is asked is `measure`'s, the code and the words `counts_from`
//! uses (C-25). Nothing here installs a toolchain: go is asked with `GOTOOLCHAIN=local`, and rustc
//! is asked in the repository only when rustup wouldn't install the toolchain the repository pins
//! to answer. A missing tool or a file that doesn't read is a line, never a failure.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::json;

use super::{Level, Report};
use crate::measure::{self, Measured, Wants};

/// One requirement a repository's file writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Declared {
    /// The tool, as `measure` names it: `rust`, `node`, `go`.
    pub tool: &'static str,
    /// What asks it: `Cargo.toml's rust-version`, `.nvmrc`.
    pub from: String,
    /// The value as the file writes it.
    pub written: String,
    pub wants: Wants,
}

/// What `rust-toolchain.toml` or `rust-toolchain` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pinned {
    /// `rust-toolchain.toml` or `rust-toolchain`.
    pub file: &'static str,
    pub channel: String,
}

/// A line for a file whose requirement doctor doesn't compare.
type Uncompared = String;

pub(super) fn check(report: &mut Report, root: Option<&Path>) {
    let Some(root) = root else {
        return;
    };
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let (declared, uncompared) = declared(&read);
    let pinned = pinned(&read);
    let rustup = on_path("rustup");
    for line in uncompared {
        report.add("toolchain", Level::Skipped, line);
    }
    // A toolchain the repository pins, which rustup would install to answer, isn't asked.
    let mut ask_rust = true;
    if let Some(pin) = &pinned
        && rustup
        && let Some(installed) = rustup_toolchains()
        && !installed
            .iter()
            .any(|name| is_toolchain(name, &pin.channel))
    {
        ask_rust = false;
        report.add_with(
            "toolchain",
            Level::Warning,
            format!(
                "{} pins rust {}, which rustup hasn't installed here: cargo installs it on first use, from static.rust-lang.org, which the network must allow; or run `rustup toolchain install {}` in the environment's setup script",
                pin.file, pin.channel, pin.channel
            ),
            "toolchain",
            json!({"tool": "rust", "from": pin.file, "needs": pin.channel, "state": "not-installed"}),
        );
    }
    if let Some(pin) = &pinned
        && ask_rust
        && !rustup
    {
        let wants = channel_wants(&pin.channel);
        let declared = Declared {
            tool: "rust",
            from: pin.file.to_string(),
            written: pin.channel.clone(),
            wants: wants
                .clone()
                .unwrap_or(Wants::Prefixes(vec![pin.channel.clone()])),
        };
        match wants {
            Some(_) => compare(report, root, &declared, false),
            // A channel by name, which only rustup picks.
            None => report.add(
                "toolchain",
                Level::Skipped,
                format!(
                    "{} names rust's {} channel, and this machine has no rustup to pick it: cargo uses the rustc on PATH",
                    pin.file, pin.channel
                ),
            ),
        }
    }
    for declared in &declared {
        if declared.tool == "rust" && !ask_rust {
            continue;
        }
        compare(report, root, declared, rustup);
    }
}

/// The `toolchain` line for `declared`, against the tool here.
fn compare(report: &mut Report, root: &Path, declared: &Declared, rustup: bool) {
    let measured = match declared.tool {
        // \[ADR 0167\] Never a download: go.mod's `go` makes go fetch a newer toolchain otherwise.
        // In the module go then refuses to start, so it is asked outside it too.
        "go" => {
            let local = [("GOTOOLCHAIN", "local")];
            match measure::measure("go", &declared.wants, &declared.from, root, &local) {
                Some(Measured::Unknown(_)) => measure::measure(
                    "go",
                    &declared.wants,
                    &declared.from,
                    &std::env::temp_dir(),
                    &local,
                ),
                measured => measured,
            }
        }
        tool => measure::measure(tool, &declared.wants, &declared.from, root, &[]),
    };
    let Some(measured) = measured else {
        return;
    };
    let (level, line, state, found) = match &measured {
        Measured::Met { shown, version } => (
            Level::Ok,
            format!("{shown} meets {} ({})", declared.from, declared.written),
            "met",
            Some(version.clone()),
        ),
        Measured::NotMet { line, version } => (
            Level::Warning,
            format!("{line}: {}", fix(declared, rustup)),
            "unmet",
            Some(version.clone()),
        ),
        Measured::Absent(line) => (
            Level::Warning,
            format!("{line}: {}", fix(declared, rustup)),
            "absent",
            None,
        ),
        Measured::Unknown(line) => (Level::Warning, line.clone(), "unknown", None),
    };
    let mut value = json!({
        "tool": declared.tool,
        "from": declared.from,
        "needs": declared.written,
        "state": state,
    });
    if let Some(found) = found {
        value["found"] = json!(found);
    }
    report.add_with("toolchain", level, line, "toolchain", value);
}

/// What fixes a mismatch with `declared`, in the environment's setup script.
fn fix(declared: &Declared, rustup: bool) -> String {
    let version = match &declared.wants {
        Wants::AtLeast(least) => least.clone(),
        Wants::Prefixes(prefixes) => prefixes.first().cloned().unwrap_or_default(),
    };
    match declared.tool {
        "rust" if rustup => format!(
            "run `rustup toolchain install stable && rustup default stable` in the environment's setup script, for rust {version} or newer"
        ),
        "rust" => "install rustup in the environment's setup script (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y`), and put ~/.cargo/bin first on PATH".to_string(),
        "go" => format!(
            "go downloads go{version} itself where GOTOOLCHAIN allows it (the default), from proxy.golang.org, which the network must allow; or install it in the environment's setup script"
        ),
        "node" => format!(
            "install node {version} in the environment's setup script (`nvm install {version}`, or the platform's Node version setting)"
        ),
        _ => "install it in the environment's setup script".to_string(),
    }
}

/// What the repository's files ask, in a fixed order, with a line for each one doctor reads and
/// doesn't compare. `read` gives a file at the root, when it is there.
pub(super) fn declared(read: &dyn Fn(&str) -> Option<String>) -> (Vec<Declared>, Vec<Uncompared>) {
    let mut found = Vec::new();
    let mut uncompared = Vec::new();
    if let Some(version) = read("Cargo.toml").as_deref().and_then(rust_version) {
        found.push(Declared {
            tool: "rust",
            from: "Cargo.toml's rust-version".to_string(),
            written: version.clone(),
            wants: Wants::AtLeast(version),
        });
    }
    if let Some(text) = read("package.json")
        && let Ok(package) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(engines) = package["engines"]["node"].as_str()
    {
        let from = "package.json's engines.node";
        match engines_wants(engines) {
            Some(wants) => found.push(Declared {
                tool: "node",
                from: from.to_string(),
                written: engines.trim().to_string(),
                wants,
            }),
            None => uncompared.push(format!(
                "{from} is `{}`, which doctor doesn't compare: it compares one version, a `>=` or an `x`",
                plain(engines)
            )),
        }
    }
    for file in [".nvmrc", ".node-version"] {
        let Some(text) = read(file) else {
            continue;
        };
        let written = text.lines().next().unwrap_or_default().trim().to_string();
        match version_file_wants(&written) {
            Some(wants) => found.push(Declared {
                tool: "node",
                from: file.to_string(),
                written,
                wants,
            }),
            None => uncompared.push(format!(
                "{file} names `{}`, which doctor doesn't compare: it compares a version",
                plain(&written)
            )),
        }
    }
    if let Some(version) = read("go.mod").as_deref().and_then(go_directive) {
        found.push(Declared {
            tool: "go",
            from: "go.mod".to_string(),
            written: version.clone(),
            wants: Wants::AtLeast(version),
        });
    }
    (found, uncompared)
}

/// `text` as a line may show it: no control characters, at most 80 of them.
fn plain(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

/// A version as a requirement writes it: dotted numbers, at most 64 characters.
fn is_number(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// The `key = "value"` of the tables `tables` names, as a TOML file writes it on one line. Enough
/// for the keys doctor reads, which are written so; a value written another way isn't found.
fn toml_value(text: &str, tables: &[&str], key: &str) -> Option<String> {
    let mut table = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table = name.trim().to_string();
            continue;
        }
        if !tables.contains(&table.as_str()) {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.split('#').next().unwrap_or_default().trim();
        if let Some(value) = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        {
            return Some(value.to_string());
        }
    }
    None
}

/// `rust-version` of Cargo.toml's `[package]`, else of `[workspace.package]`.
fn rust_version(text: &str) -> Option<String> {
    toml_value(text, &["package"], "rust-version")
        .or_else(|| toml_value(text, &["workspace.package"], "rust-version"))
        .filter(|version| is_number(version))
}

/// The channel `rust-toolchain` (a TOML file, or a channel alone on its first line, as older
/// files have it) or else `rust-toolchain.toml` names: rustup reads `rust-toolchain` first.
pub(super) fn pinned(read: &dyn Fn(&str) -> Option<String>) -> Option<Pinned> {
    for file in ["rust-toolchain", "rust-toolchain.toml"] {
        let Some(text) = read(file) else {
            continue;
        };
        let channel = if text.contains("[toolchain]") {
            toml_value(&text, &["toolchain"], "channel")
        } else {
            text.lines()
                .next()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
        };
        let channel = channel.filter(|channel| {
            channel.len() <= 64
                && channel
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })?;
        return Some(Pinned { file, channel });
    }
    None
}

/// What a channel asks of rustc when it is a version (`1.95`, `1.95.0`): that version. A channel
/// by name (`stable`, `nightly-2026-01-01`) asks nothing doctor can compare.
fn channel_wants(channel: &str) -> Option<Wants> {
    is_number(channel).then(|| Wants::Prefixes(vec![channel.to_string()]))
}

/// Whether rustup's toolchain `name` (`1.95.0-x86_64-unknown-linux-gnu`) is `channel`: the
/// channel, then its host, never a dated toolchain of a channel by name.
fn is_toolchain(name: &str, channel: &str) -> bool {
    let name = name.split_whitespace().next().unwrap_or_default();
    name == channel
        || name
            .strip_prefix(channel)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|host| host.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// The toolchains rustup has installed: `rustup toolchain list`, which installs nothing.
fn rustup_toolchains() -> Option<Vec<String>> {
    let output = Command::new("rustup")
        .args(["toolchain", "list"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect(),
    )
}

/// Whether `program` is on this process's PATH.
fn on_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| {
        [program.to_string(), format!("{program}.exe")]
            .iter()
            .any(|name| dir.join(name).is_file())
    })
}

/// What `engines.node` asks, in the forms that are one version: `>=18`, `20`, `20.11.1`, `20.x`,
/// `^20`, `~20`, with or without a `v`. A range of several parts, a `<`, a caret or a tilde
/// with a minor version, isn't compared.
fn engines_wants(text: &str) -> Option<Wants> {
    let text = text.trim();
    if let Some(least) = text.strip_prefix(">=") {
        let least = least.trim().trim_start_matches('v');
        return is_number(least).then(|| Wants::AtLeast(least.to_string()));
    }
    let (version, major_only) = match text.strip_prefix('^').or_else(|| text.strip_prefix('~')) {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let version = version.trim_start_matches('v');
    let version = version
        .strip_suffix(".x")
        .or_else(|| version.strip_suffix(".*"))
        .unwrap_or(version);
    if !is_number(version) || (major_only && version.contains('.')) {
        return None;
    }
    Some(Wants::Prefixes(vec![version.to_string()]))
}

/// What `.nvmrc` or `.node-version` asks: a version, with or without a `v`. `lts/*`, `node` and
/// the like aren't compared.
fn version_file_wants(text: &str) -> Option<Wants> {
    let version = text.trim().trim_start_matches('v');
    is_number(version).then(|| Wants::Prefixes(vec![version.to_string()]))
}

/// go.mod's `go` directive: `go 1.25`, `go 1.25.0`.
fn go_directive(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut words = line.split("//").next()?.split_whitespace();
        (words.next()? == "go")
            .then(|| words.next())
            .flatten()
            .filter(|version| is_number(version))
            .map(str::to_string)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let list: Vec<(String, String)> = list
            .iter()
            .map(|(name, text)| ((*name).to_string(), (*text).to_string()))
            .collect();
        move |name: &str| {
            list.iter()
                .find(|(n, _)| n == name)
                .map(|(_, text)| text.clone())
        }
    }

    // covers: C-140
    #[test]
    fn rusts_version_is_read_from_the_package_or_the_workspace() {
        assert_eq!(
            rust_version("[package]\nname = \"a\"\nrust-version = \"1.95\" # MSRV\n").as_deref(),
            Some("1.95")
        );
        assert_eq!(
            rust_version(
                "[workspace]\nmembers = []\n\n[workspace.package]\nrust-version = '1.96.0'\n"
            )
            .as_deref(),
            Some("1.96.0")
        );
        // A member's key that points at the workspace's, under [package], reads the workspace's.
        assert_eq!(
            rust_version(
                "[package]\nrust-version.workspace = true\n[workspace.package]\nrust-version = \"1.97\"\n"
            )
            .as_deref(),
            Some("1.97")
        );
        // Another table's key, or a value that isn't a version, isn't one.
        assert_eq!(
            rust_version("[dependencies]\nrust-version = \"1.95\"\n"),
            None
        );
        assert_eq!(rust_version("[package]\nrust-version = \"latest\"\n"), None);
        assert_eq!(rust_version("not toml at all ["), None);
    }

    // covers: C-140
    #[test]
    fn the_pinned_channel_is_read_as_rustup_reads_it() {
        let toml = "[toolchain]\nchannel = \"1.95.0\"\ncomponents = [\"clippy\"]\n";
        assert_eq!(
            pinned(&files(&[("rust-toolchain.toml", toml)])),
            Some(Pinned {
                file: "rust-toolchain.toml",
                channel: "1.95.0".into()
            })
        );
        // The older file wins, and may hold the channel alone.
        assert_eq!(
            pinned(&files(&[
                ("rust-toolchain.toml", toml),
                ("rust-toolchain", "nightly-2026-01-01\n")
            ])),
            Some(Pinned {
                file: "rust-toolchain",
                channel: "nightly-2026-01-01".into()
            })
        );
        // A custom toolchain by path names no channel.
        assert_eq!(
            pinned(&files(&[(
                "rust-toolchain.toml",
                "[toolchain]\npath = \"/opt/rust\"\n"
            )])),
            None
        );
        assert_eq!(
            channel_wants("1.95"),
            Some(Wants::Prefixes(vec!["1.95".into()]))
        );
        assert_eq!(channel_wants("stable"), None);
        assert!(is_toolchain("1.95.0-x86_64-unknown-linux-gnu", "1.95.0"));
        assert!(is_toolchain(
            "stable-aarch64-apple-darwin (default)",
            "stable"
        ));
        assert!(!is_toolchain(
            "nightly-2026-01-01-x86_64-unknown-linux-gnu",
            "nightly"
        ));
        assert!(!is_toolchain("1.95.0-x86_64-unknown-linux-gnu", "1.95"));
        assert!(!is_toolchain("1.96.0-x86_64-unknown-linux-gnu", "1.9"));
    }

    // covers: C-140
    #[test]
    fn only_nodes_requirements_of_one_version_are_compared() {
        for (text, wants) in [
            (">=18", Wants::AtLeast("18".into())),
            (">= v20.11.0", Wants::AtLeast("20.11.0".into())),
            ("20", Wants::Prefixes(vec!["20".into()])),
            ("v22.1.0", Wants::Prefixes(vec!["22.1.0".into()])),
            ("20.x", Wants::Prefixes(vec!["20".into()])),
            ("^22", Wants::Prefixes(vec!["22".into()])),
            ("~20", Wants::Prefixes(vec!["20".into()])),
        ] {
            assert_eq!(engines_wants(text), Some(wants), "{text}");
        }
        for text in [
            "^18.18.0 || >=20",
            ">=18 <21",
            "<22",
            "^20.1",
            "~20.11.0",
            "*",
            "lts",
            "",
        ] {
            assert_eq!(engines_wants(text), None, "{text}");
        }
        assert_eq!(
            version_file_wants("v20.11.0"),
            Some(Wants::Prefixes(vec!["20.11.0".into()]))
        );
        assert_eq!(version_file_wants("lts/*"), None);
        assert_eq!(version_file_wants("node"), None);
    }

    // covers: C-140
    #[test]
    fn gos_directive_is_its_go_line() {
        assert_eq!(
            go_directive("module example.com/a\n\ngo 1.25 // the least\n\ntoolchain go1.25.3\n")
                .as_deref(),
            Some("1.25")
        );
        assert_eq!(
            go_directive("module a\ngo 1.22.0\n").as_deref(),
            Some("1.22.0")
        );
        assert_eq!(go_directive("module a\n// go 1.25\n"), None);
        assert_eq!(go_directive("module a\ngo1.25\n"), None);
    }

    // covers: C-140
    #[test]
    fn every_file_a_repository_declares_by_is_read_in_order() {
        let read = files(&[
            ("Cargo.toml", "[package]\nrust-version = \"1.95\"\n"),
            (
                "package.json",
                r#"{"engines": {"node": "^18.18.0 || >=20"}}"#,
            ),
            (".nvmrc", "22\n"),
            (".node-version", "lts/iron\n"),
            ("go.mod", "module a\n\ngo 1.25\n"),
        ]);
        let (found, uncompared) = declared(&read);
        let said: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|d| (d.tool, d.from.as_str(), d.written.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("rust", "Cargo.toml's rust-version", "1.95"),
                ("node", ".nvmrc", "22"),
                ("go", "go.mod", "1.25"),
            ]
        );
        assert_eq!(uncompared.len(), 2, "{uncompared:?}");
        assert!(
            uncompared[0].contains("`^18.18.0 || >=20`"),
            "{uncompared:?}"
        );
        assert!(
            uncompared[1].starts_with(".node-version names `lts/iron`"),
            "{uncompared:?}"
        );
        // A package.json that doesn't read, or a repository that declares nothing, says nothing.
        let (found, uncompared) = declared(&files(&[("package.json", "{")]));
        assert!(found.is_empty() && uncompared.is_empty());
    }

    // covers: C-140
    #[test]
    fn a_mismatch_says_what_fixes_it() {
        let rust = Declared {
            tool: "rust",
            from: "Cargo.toml's rust-version".into(),
            written: "1.95".into(),
            wants: Wants::AtLeast("1.95".into()),
        };
        assert!(fix(&rust, true).contains("rustup default stable"));
        assert!(fix(&rust, false).contains("sh.rustup.rs"));
        let go = Declared {
            tool: "go",
            from: "go.mod".into(),
            written: "1.25".into(),
            wants: Wants::AtLeast("1.25".into()),
        };
        assert!(
            fix(&go, false).contains("GOTOOLCHAIN"),
            "{}",
            fix(&go, false)
        );
        let node = Declared {
            tool: "node",
            from: ".nvmrc".into(),
            written: "22".into(),
            wants: Wants::Prefixes(vec!["22".into()]),
        };
        assert!(fix(&node, false).contains("nvm install 22"));
        // The words a mismatch starts with are counts_from's (C-25).
        assert_eq!(
            Wants::AtLeast("1.95".into()).needs("rust", Some("Cargo.toml's rust-version")),
            "needs rust 1.95 or newer (Cargo.toml's rust-version)"
        );
        assert_eq!(
            Wants::Prefixes(vec!["1.24".into(), "1.25".into()]).needs("go", None),
            "needs go 1.24 or 1.25"
        );
    }
}
