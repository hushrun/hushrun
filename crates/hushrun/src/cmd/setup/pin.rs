//! \[ADR 0168\] Which hushrun a repository's package.json pins, and the version its lockfile holds,
//! next to the release the agent clouds' files need (C-145). The hooks init writes start hushrun
//! through `npx --no-install`, so in a sandbox they run the repository's own hushrun, whatever
//! started init. [`Pin::verdict`] is the one place that decides whether it is new enough: init and
//! `hushrun doctor` both ask it.

use std::path::Path;

use semver::Version;

use super::agents::Need;

/// What package.json says of hushrun's package, and what its lockfile resolved it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// `devDependencies` or `dependencies`.
    pub field: &'static str,
    /// The package's name, `hushrun`.
    pub name: String,
    /// The range, as package.json holds it: `^0.15.0`.
    pub range: String,
    /// The lockfile that resolves it, and to which version, when one does.
    pub locked: Option<(&'static str, Version)>,
}

/// What a range installs at least, with no lockfile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Floor {
    /// No release older than this.
    At(Version),
    /// The newest release: `latest`, `*`.
    Newest,
    /// A range this can't read: a tag, a URL, a path, a workspace's, or more than one comparator.
    Unknown,
}

/// Whether a pin has what a need asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Meets,
    Older,
    /// Which version it installs can't be told from the files.
    Unknown,
}

/// The lockfiles, in the order the package manager is told by them (`manager::LOCKFILES`), npm's
/// shrinkwrap before its lockfile. `bun.lockb` is binary, and isn't read.
const LOCKFILES: &[&str] = &[
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
];

impl Pin {
    /// The pin of `name` in `package`, the text of the package.json at `root`, with the version
    /// the first lockfile there that resolves it holds. `None` when package.json doesn't hold it.
    pub fn read(root: &Path, package: &str, name: &str) -> Option<Pin> {
        let value: serde_json::Value = serde_json::from_str(package).ok()?;
        let (field, range) = ["devDependencies", "dependencies"]
            .into_iter()
            .find_map(|field| Some((field, value.get(field)?.get(name)?.as_str()?)))?;
        let locked = LOCKFILES.iter().find_map(|file| {
            let text = std::fs::read_to_string(root.join(file)).ok()?;
            let version = match *file {
                "pnpm-lock.yaml" => pnpm(&text, name),
                "yarn.lock" => yarn(&text, name),
                "bun.lock" => bun(&text, name),
                _ => npm(&text, name),
            }?;
            Some((*file, Version::parse(&version).ok()?))
        });
        Some(Pin {
            field,
            name: name.to_string(),
            range: range.to_string(),
            locked,
        })
    }

    /// Whether what it installs is `need` or later: the lockfile's version, else the range's
    /// floor.
    pub fn verdict(&self, need: &Version) -> Verdict {
        let floor = match &self.locked {
            Some((_, version)) => Floor::At(version.clone()),
            None => floor(&self.range),
        };
        match floor {
            Floor::At(version) if version >= *need => Verdict::Meets,
            Floor::At(_) => Verdict::Older,
            Floor::Newest => Verdict::Meets,
            Floor::Unknown => Verdict::Unknown,
        }
    }

    /// What it is, as a line says it: `package.json's devDependencies "hushrun": "^0.15.0"
    /// (package-lock.json has 0.15.0)`.
    pub fn said(&self) -> String {
        let mut said = format!(
            "package.json's {} \"{}\": \"{}\"",
            self.field, self.name, self.range
        );
        if let Some(has) = self.has() {
            said.push_str(&format!(" ({has})"));
        }
        said
    }

    /// What the lockfile holds, as a line says it: `package-lock.json has 0.15.0`.
    pub fn has(&self) -> Option<String> {
        self.locked
            .as_ref()
            .map(|(file, version)| format!("{file} has {version}"))
    }
}

/// \[ADR 0168\] What a hook needs that the pin doesn't give it, for the plan to say (C-145).
#[derive(Debug, Clone)]
pub struct Short {
    pub pin: Pin,
    /// The file that starts it.
    pub path: String,
    pub need: &'static Need,
    /// [`Verdict::Older`] or [`Verdict::Unknown`].
    pub verdict: Verdict,
    /// The range init raises it to, when that has what the need asks for.
    pub to: Option<String>,
}

impl Short {
    /// `pin`, next to the newest of `needs`, a file and the row it starts: `None` when it has it.
    /// `to` is the range init adds hushrun at.
    pub fn of(pin: Pin, needs: &[(String, &'static Need)], to: &str) -> Option<Short> {
        let (path, need) = super::agents::newest(needs)?;
        let verdict = pin.verdict(&need.version());
        if verdict == Verdict::Meets {
            return None;
        }
        let to = (verdict == Verdict::Older
            && matches!(floor(to), Floor::At(v) if v >= need.version()))
        .then(|| to.to_string());
        Some(Short {
            pin,
            path: path.clone(),
            need,
            verdict,
            to,
        })
    }

    /// Why: what the file starts, the release that has it, and what the repository has.
    pub fn why(&self) -> String {
        let has = match (self.verdict, self.pin.has()) {
            (Verdict::Unknown, _) => format!(
                "which hushrun \"{}\" installs can't be told from here",
                self.pin.range
            ),
            (_, Some(has)) => has,
            (_, None) => format!("\"{}\" allows older releases", self.pin.range),
        };
        format!("{}, and {has}", self.need.started_by(&self.path))
    }

    /// The line the plan says under package.json: the raise, or, when init can't make it, what
    /// to make sure of by hand.
    pub fn line(&self) -> String {
        let Pin {
            field, name, range, ..
        } = &self.pin;
        match &self.to {
            Some(to) if to == range => format!(
                "{field}: \"{name}\": \"{range}\", installed again, since {}",
                self.why()
            ),
            Some(to) => format!(
                "{field}: \"{name}\": \"{range}\" → \"{to}\", since {}",
                self.why()
            ),
            None => format!(
                "{field}: \"{name}\": \"{range}\" should install hushrun {} or later, since {}",
                self.need.since,
                self.why()
            ),
        }
    }
}

/// The lowest version `range`, an npm range, installs with no lockfile. Only one comparator is
/// read: `1.2.3`, `=1.2.3`, `^1.2.3`, `~1.2`, `>=1.2.3`, `1.2.x`.
pub fn floor(range: &str) -> Floor {
    let range = range.trim();
    if matches!(range, "" | "*" | "x" | "X" | "latest") {
        return Floor::Newest;
    }
    let rest = [">=", "^", "~", "="]
        .iter()
        .find_map(|op| range.strip_prefix(op))
        .unwrap_or(range)
        .trim();
    let rest = rest.strip_prefix('v').unwrap_or(rest);
    if rest.is_empty() || rest.contains(|c: char| c.is_whitespace() || "|<>:/".contains(c)) {
        return Floor::Unknown;
    }
    if let Ok(version) = Version::parse(rest) {
        return Floor::At(version);
    }
    // A partial version, or one with a wildcard: what is missing is 0.
    let mut parts = [0u64; 3];
    for (i, part) in rest.split('.').enumerate() {
        if i == 3 {
            return Floor::Unknown;
        }
        if matches!(part, "x" | "X" | "*") {
            break;
        }
        match part.parse() {
            Ok(n) => parts[i] = n,
            Err(_) => return Floor::Unknown,
        }
    }
    Floor::At(Version::new(parts[0], parts[1], parts[2]))
}

/// npm's lockfile or shrinkwrap: `packages["node_modules/<name>"].version`, else (lockfile 1)
/// `dependencies[<name>].version`.
fn npm(text: &str, name: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let version = value
        .get("packages")
        .and_then(|packages| packages.get(format!("node_modules/{name}")))
        .or_else(|| value.get("dependencies")?.get(name))?
        .get("version")?
        .as_str()?;
    Some(version.to_string())
}

/// pnpm's lockfile: the root project's entry for `name`, in `importers` `.` (lockfile 6 and
/// later) or at the top (5), whose `version` is inline or under it. Read as text: a lockfile is
/// often past what a YAML parser is let read.
fn pnpm(text: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let entry = |line: &str| -> Option<(String, String)> {
        let line = line.trim();
        let (key, value) = match line.strip_prefix(['\'', '"']) {
            Some(quoted) => {
                let end = quoted.find(['\'', '"'])?;
                (&quoted[..end], quoted[end + 1..].strip_prefix(':')?)
            }
            None => line.split_once(':')?,
        };
        Some((key.trim().to_string(), value.trim().to_string()))
    };
    let (start, base) = match lines.iter().position(|l| l.trim_end() == "importers:") {
        Some(at) => {
            let root = (at + 1..lines.len()).find(|&i| {
                indent(lines[i]) == 2 && entry(lines[i]).is_some_and(|(k, _)| k == ".")
            })?;
            (root + 1, 4)
        }
        None => (0, 0),
    };
    let mut list = false;
    for (i, line) in lines.iter().enumerate().skip(start) {
        let at = indent(line);
        if at < base {
            break;
        }
        let Some((key, value)) = entry(line) else {
            continue;
        };
        if at == base {
            list = matches!(
                key.as_str(),
                "dependencies" | "devDependencies" | "optionalDependencies"
            );
        } else if list && at == base + 2 && key == name {
            if !value.is_empty() {
                return pnpm_version(&value);
            }
            return lines[i + 1..]
                .iter()
                .take_while(|l| indent(l) > at)
                .filter_map(|l| entry(l))
                .find(|(key, _)| key == "version")
                .and_then(|(_, value)| pnpm_version(&value));
        }
    }
    None
}

/// `0.15.0(peer@1)` or `0.15.0_peer@1` as `0.15.0`; a link or a path is no version.
fn pnpm_version(value: &str) -> Option<String> {
    let value = value.trim_matches(['\'', '"']);
    let version = value.split(['(', '_']).next()?.trim();
    (!version.is_empty() && !version.contains(':')).then(|| version.to_string())
}

/// Yarn's lockfile, 1 (`hushrun@^0.15.0:` then `  version "0.15.0"`) or later (`"hushrun@npm:^0.15.0":`
/// then `  version: 0.15.0`).
fn yarn(text: &str, name: &str) -> Option<String> {
    let prefix = format!("{name}@");
    let mut inside = false;
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            let header = line.trim_end().trim_end_matches(':');
            inside = header
                .split(',')
                .map(|entry| entry.trim().trim_matches('"'))
                .any(|entry| entry.starts_with(&prefix));
            continue;
        }
        if inside && let Some(version) = line.trim().strip_prefix("version") {
            let version = version.trim_start_matches(':').trim().trim_matches('"');
            return (!version.is_empty()).then(|| version.to_string());
        }
    }
    None
}

/// Bun's text lockfile: `"hushrun": ["hushrun@0.15.0", …]` among its packages.
fn bun(text: &str, name: &str) -> Option<String> {
    let key = format!("\"{name}\": [\"{name}@");
    let at = text.find(&key)? + key.len();
    let rest = &text[at..];
    Some(rest[..rest.find('"')?].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    // covers: C-145
    #[test]
    fn a_range_installs_at_least_its_floor() {
        for (range, floor_) in [
            ("^0.15.0", Floor::At(v("0.15.0"))),
            ("~0.20.1", Floor::At(v("0.20.1"))),
            (">=0.20.0", Floor::At(v("0.20.0"))),
            (">= 0.20.0", Floor::At(v("0.20.0"))),
            ("0.22.0", Floor::At(v("0.22.0"))),
            ("=0.22.0", Floor::At(v("0.22.0"))),
            ("v0.22.0", Floor::At(v("0.22.0"))),
            ("^0.22", Floor::At(v("0.22.0"))),
            ("0.21.x", Floor::At(v("0.21.0"))),
            ("^0.22.0-rc.1", Floor::At(v("0.22.0-rc.1"))),
            ("latest", Floor::Newest),
            ("*", Floor::Newest),
            ("", Floor::Newest),
            ("next", Floor::Unknown),
            (">=0.15.0 <0.23.0", Floor::Unknown),
            ("^0.15.0 || ^0.22.0", Floor::Unknown),
            ("<0.22.0", Floor::Unknown),
            ("workspace:*", Floor::Unknown),
            ("file:../hushrun.tgz", Floor::Unknown),
            ("npm:hushrun@^0.22.0", Floor::Unknown),
            ("https://example.com/hushrun.tgz", Floor::Unknown),
            ("1.2.3.4", Floor::Unknown),
        ] {
            assert_eq!(floor(range), floor_, "{range:?}");
        }
    }

    // covers: C-145
    #[test]
    fn each_lockfile_says_which_version_it_resolved() {
        let npm3 = r#"{"lockfileVersion": 3, "packages": {"": {}, "node_modules/hushrun": {"version": "0.15.0"}, "node_modules/x/node_modules/hushrun": {"version": "0.1.0"}}}"#;
        assert_eq!(npm(npm3, "hushrun").as_deref(), Some("0.15.0"));
        let npm1 = r#"{"lockfileVersion": 1, "dependencies": {"hushrun": {"version": "0.14.2"}}}"#;
        assert_eq!(npm(npm1, "hushrun").as_deref(), Some("0.14.2"));
        assert_eq!(npm(r#"{"lockfileVersion": 3}"#, "hushrun"), None);

        let pnpm9 = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      left-pad:\n        specifier: ^1.0.0\n        version: 1.3.0\n    devDependencies:\n      hushrun:\n        specifier: ^0.15.0\n        version: 0.15.0\n\n  packages/web:\n    devDependencies:\n      hushrun:\n        specifier: ^0.22.0\n        version: 0.22.0\n\npackages:\n\n  hushrun@0.15.0:\n    resolution: {integrity: sha512-x}\n";
        assert_eq!(pnpm(pnpm9, "hushrun").as_deref(), Some("0.15.0"));
        let pnpm_peer = "lockfileVersion: '6.0'\n\nimporters:\n  .:\n    devDependencies:\n      '@scope/hushrun':\n        specifier: ^0.20.0\n        version: 0.20.1(typescript@5.4.0)\n";
        assert_eq!(pnpm(pnpm_peer, "@scope/hushrun").as_deref(), Some("0.20.1"));
        let pnpm5 = "lockfileVersion: 5.4\n\nspecifiers:\n  hushrun: ^0.15.0\n\ndevDependencies:\n  hushrun: 0.15.3\n\npackages:\n\n  /hushrun/0.15.3:\n    dev: true\n";
        assert_eq!(pnpm(pnpm5, "hushrun").as_deref(), Some("0.15.3"));
        // Only a member holds it: the root's hooks don't run that one.
        let member = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    devDependencies:\n      typescript:\n        specifier: ^5\n        version: 5.4.0\n\n  web:\n    devDependencies:\n      hushrun:\n        specifier: ^0.22.0\n        version: 0.22.0\n";
        assert_eq!(pnpm(member, "hushrun"), None);
        let linked = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    devDependencies:\n      hushrun:\n        specifier: link:../hushrun\n        version: link:../hushrun\n";
        assert_eq!(pnpm(linked, "hushrun"), None);

        let yarn1 = "# yarn lockfile v1\n\n\nhushrun@^0.15.0:\n  version \"0.15.2\"\n  resolved \"https://registry.yarnpkg.com/hushrun/-/hushrun-0.15.2.tgz\"\n\nleft-pad@^1.0.0, left-pad@^1.3.0:\n  version \"1.3.0\"\n";
        assert_eq!(yarn(yarn1, "hushrun").as_deref(), Some("0.15.2"));
        let berry = "__metadata:\n  version: 8\n\n\"hushrun-helper@npm:^1.0.0\":\n  version: 1.0.0\n\n\"hushrun@npm:^0.20.0, hushrun@npm:^0.20.1\":\n  version: 0.20.1\n  resolution: \"hushrun@npm:0.20.1\"\n";
        assert_eq!(yarn(berry, "hushrun").as_deref(), Some("0.20.1"));
        assert_eq!(yarn("left-pad@^1:\n  version \"1.3.0\"\n", "hushrun"), None);

        let bun_lock = "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n    \"hushrun\": [\"hushrun@0.21.1\", \"\", {}, \"sha512-x\"],\n  },\n}\n";
        assert_eq!(bun(bun_lock, "hushrun").as_deref(), Some("0.21.1"));
    }

    // covers: C-145
    #[test]
    fn the_lockfile_decides_over_the_range_and_an_unread_range_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let package = r#"{"devDependencies": {"hushrun": "^0.15.0"}}"#;
        let pin = Pin::read(root, package, "hushrun").unwrap();
        assert_eq!(pin.field, "devDependencies");
        assert_eq!(pin.locked, None);
        assert_eq!(pin.verdict(&v("0.20.0")), Verdict::Older);
        assert_eq!(pin.verdict(&v("0.15.0")), Verdict::Meets);
        assert_eq!(
            pin.said(),
            "package.json's devDependencies \"hushrun\": \"^0.15.0\""
        );
        // A range that allows 0.22.0, and a lockfile that holds 0.15.0: the lockfile is what
        // `npm ci` installs.
        let package = r#"{"dependencies": {"hushrun": ">=0.15.0"}}"#;
        std::fs::write(
            root.join("package-lock.json"),
            r#"{"lockfileVersion": 3, "packages": {"node_modules/hushrun": {"version": "0.15.0"}}}"#,
        )
        .unwrap();
        let pin = Pin::read(root, package, "hushrun").unwrap();
        assert_eq!(pin.field, "dependencies");
        assert_eq!(pin.verdict(&v("0.22.0")), Verdict::Older);
        assert_eq!(
            pin.said(),
            "package.json's dependencies \"hushrun\": \">=0.15.0\" (package-lock.json has 0.15.0)"
        );
        // pnpm's lockfile comes first, as the package manager does.
        std::fs::write(
            root.join("pnpm-lock.yaml"),
            "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      hushrun:\n        specifier: '>=0.15.0'\n        version: 0.22.1\n",
        )
        .unwrap();
        let pin = Pin::read(root, package, "hushrun").unwrap();
        assert_eq!(pin.locked, Some(("pnpm-lock.yaml", v("0.22.1"))));
        assert_eq!(pin.verdict(&v("0.22.0")), Verdict::Meets);
        // No lockfile entry, and a range this can't read.
        let dir = tempfile::tempdir().unwrap();
        let pin = Pin::read(
            dir.path(),
            r#"{"devDependencies": {"hushrun": "next"}}"#,
            "hushrun",
        )
        .unwrap();
        assert_eq!(pin.verdict(&v("0.20.0")), Verdict::Unknown);
        // Not held: no pin.
        assert_eq!(Pin::read(dir.path(), r#"{"name": "x"}"#, "hushrun"), None);
        assert_eq!(Pin::read(dir.path(), "{not json", "hushrun"), None);
    }
}
