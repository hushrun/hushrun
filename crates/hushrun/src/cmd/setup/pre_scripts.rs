//! \[ADR 0179\] A wrapped script's `pre` and `post` scripts, moved into the check (C-15). npm runs
//! `prelint` before `lint` and `postlint` after it whatever `lint` runs, so a `hushrun run` that
//! skips still pays for them: a `prelint` that generates files cost each skip 1.3 to 1.6 s. init
//! moves them into a script of their own that the check runs, with `&&`, which every shell npm
//! runs a script with reads the same way, Windows' `cmd.exe` included:
//!
//! ```text
//! "lint:checked": "<prelint> && <lint's commands> && <postlint>"
//! "lint": "hushrun run lint -- npm run lint:checked"
//! ```
//!
//! and removes `prelint` and `postlint`. A second init finds nothing to move. A person who wants
//! npm to run them outside the check puts them back, or runs init with `--keep-pre-scripts`.
//!
//! Which package managers run them for a script of the repository's own, as their documentation
//! says: npm always, unless `ignore-scripts` is set, which stops them; Yarn 1; Bun; pnpm when its
//! `enable-pre-post-scripts` is on, its default from pnpm 9, off by default in pnpm 7 and 8. Yarn
//! from 2 on never does. init moves them only where the repository's package manager runs them:
//! elsewhere, moving them would run them where they didn't run before.

use std::path::Path;

use super::json;
use super::manager::{Detected, Manager};
use super::scripts;

/// The suffix of the script a wrapped script's own commands move to.
pub const CHECKED: &str = ":checked";

/// What the plan says once, after the moves.
pub const UNDO: &str = "To have the package manager run a pre or post script outside the check again, move it back in package.json; hushrun init --keep-pre-scripts leaves them as they are.";

/// \[ADR 0179\] The package manager that runs a script's `pre` and `post` scripts in the
/// repository at `root`, by its name, `package_manager` being package.json's `packageManager`;
/// `None` when it doesn't, or init can't tell that it does. The one answer init and doctor take.
pub fn runner(
    root: &Path,
    detected: &Detected,
    package_manager: Option<&str>,
) -> Option<&'static str> {
    let npmrc = std::fs::read_to_string(root.join(".npmrc")).unwrap_or_default();
    let setting = |key: &str| {
        npmrc.lines().rev().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().trim_matches('"').to_string())
        })
    };
    match detected.manager {
        Manager::Npm => (setting("ignore-scripts").as_deref() != Some("true")).then_some("npm"),
        Manager::Yarn => (!detected.own_programs()).then_some("yarn"),
        Manager::Bun => Some("bun"),
        Manager::Pnpm => {
            let workspace =
                std::fs::read_to_string(root.join("pnpm-workspace.yaml")).unwrap_or_default();
            let in_workspace = workspace.lines().find_map(|line| {
                let value = line.strip_prefix("enablePrePostScripts:")?;
                Some(value.trim().to_string())
            });
            let on = match setting("enable-pre-post-scripts")
                .or(in_workspace)
                .as_deref()
            {
                Some("true") => true,
                Some(_) => false,
                // pnpm 9 turned it on by default; pnpm 7 and 8 had it off.
                None => package_manager
                    .and_then(|text| text.trim().strip_prefix("pnpm@"))
                    .and_then(|version| version.split('.').next()?.parse::<u32>().ok())
                    .is_some_and(|major| major >= 9),
            };
            (on && setting("ignore-scripts").as_deref() != Some("true")).then_some("pnpm")
        }
    }
}

/// A wrapped script's `pre` and `post` scripts, and what init does with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The wrapped script.
    pub script: String,
    /// `pre<script>`, when there is one.
    pub pre: Option<String>,
    /// `post<script>`, when there is one.
    pub post: Option<String>,
    /// The package manager that runs them.
    pub manager: &'static str,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// They move into `checked`, whose command is `command`, and the script runs `script`.
    Moved {
        checked: String,
        command: String,
        script: String,
    },
    /// They stay, for this reason.
    Left(String),
}

impl Found {
    /// The scripts that run around the check, as the plan names them.
    fn names(&self) -> String {
        match (&self.pre, &self.post) {
            (Some(pre), Some(post)) => format!("{} and {}", json::quote(pre), json::quote(post)),
            (Some(one), None) | (None, Some(one)) => json::quote(one),
            (None, None) => String::new(),
        }
    }

    /// Why a skip still pays for them.
    fn why(&self) -> String {
        let (manager, script) = (self.manager, &self.script);
        match (&self.pre, &self.post) {
            (Some(_), Some(_)) => {
                format!("{manager} runs them around {script} even when hushrun skips it")
            }
            (Some(pre), None) => {
                format!("{manager} runs {pre} before {script} even when hushrun skips it")
            }
            (None, Some(post)) => {
                format!("{manager} runs {post} after {script} even when hushrun skips it")
            }
            (None, None) => String::new(),
        }
    }

    /// The plan's line for it: under package.json when they move, else among what stays.
    pub fn line(&self) -> String {
        match &self.what {
            What::Moved {
                checked, command, ..
            } => format!(
                "{} → {}: {}, since {}",
                self.names(),
                json::quote(checked),
                json::quote(command),
                self.why()
            ),
            What::Left(why) => format!(
                "{}: {}, and init leaves it: {why}",
                self.names(),
                self.why()
            ),
        }
    }
}

/// \[ADR 0179\] What init does with the `pre` and `post` scripts of `script`, whose command is
/// `command` once init is done with it, in `scripts`, package.json's: `None` when it has neither
/// or `manager` is `None`, since no package manager here runs them. `keep` is
/// `--keep-pre-scripts`.
pub fn find(
    scripts: &json::Node,
    script: &str,
    command: &str,
    manager: Option<&'static str>,
    keep: bool,
) -> Option<Found> {
    let manager = manager?;
    let text = |key: &str| {
        scripts
            .get(key)
            .map(|node| node.as_str().map(str::to_string))
    };
    let (pre_key, post_key) = (format!("pre{script}"), format!("post{script}"));
    let pre = text(&pre_key);
    let post = text(&post_key);
    if pre.is_none() && post.is_none() {
        return None;
    }
    let mut found = Found {
        script: script.to_string(),
        pre: pre.as_ref().map(|_| pre_key.clone()),
        post: post.as_ref().map(|_| post_key.clone()),
        manager,
        what: What::Left(String::new()),
    };
    found.what = match moved(scripts, script, command, manager, pre, post) {
        _ if keep => What::Left("--keep-pre-scripts".into()),
        Ok(what) => what,
        Err(why) => What::Left(why),
    };
    Some(found)
}

/// The scripts `pre` and `post`, read, moved into `script`'s check, or why they can't be.
fn moved(
    scripts: &json::Node,
    script: &str,
    command: &str,
    manager: &str,
    pre: Option<Option<String>>,
    post: Option<Option<String>>,
) -> Result<What, String> {
    let mut commands = Vec::new();
    let read = |key: &str, text: Option<Option<String>>| -> Result<Option<Vec<String>>, String> {
        match text {
            None => Ok(None),
            Some(None) => Err(format!("{key} isn't text")),
            Some(Some(text)) => match scripts::chain(&text) {
                Ok(chain) if chain.name.is_none() && chain.scope.is_none() => {
                    Ok(Some(chain.commands))
                }
                Ok(_) => Err(format!("{key} runs hushrun itself")),
                Err(why) => Err(format!("{key}: {why}")),
            },
        }
    };
    let pre = read(&format!("pre{script}"), pre)?;
    let post = read(&format!("post{script}"), post)?;
    let own = scripts::chain(command).map_err(|why| format!("{script}: {why}"))?;
    let name = match own.name.clone() {
        Some(name) => name,
        None => crate::cmd::wrap::made_name(script)
            .ok_or_else(|| format!("{script} makes no check's name"))?
            .to_string(),
    };
    commands.extend(pre.into_iter().flatten());
    commands.extend(own.commands);
    commands.extend(post.into_iter().flatten());
    let checked = format!("{script}{CHECKED}");
    if scripts.get(&checked).is_some() {
        return Err(format!("package.json has a script {checked} already"));
    }
    let scope = own
        .scope
        .map_or_else(String::new, |scope| format!("--scope {scope} "));
    Ok(What::Moved {
        command: commands.join(" && "),
        script: format!("hushrun run {scope}{name} -- {manager} run {checked}"),
        checked,
    })
}

/// \[ADR 0179\] Makes `found`'s move in package.json's `scripts`, through `editor`, and in
/// `expected`, the value the edit should leave. The wrapped script's own value is the caller's to
/// set, to the `script` of [`What::Moved`].
pub fn edit<'d>(
    scripts: &'d json::Node,
    found: &Found,
    editor: &mut json::Editor<'d>,
    expected: &mut serde_json::Value,
) {
    let What::Moved {
        checked, command, ..
    } = &found.what
    else {
        return;
    };
    let Some(members) = scripts.members() else {
        return;
    };
    let index = |key: &str| members.iter().rposition(|member| member.key == key);
    // The first of them becomes the new script, where it is; the other goes.
    let (first, other) = match (&found.pre, &found.post) {
        (Some(pre), post) => (pre, post.as_ref()),
        (None, Some(post)) => (post, None),
        (None, None) => return,
    };
    let Some(at) = index(first) else {
        return;
    };
    editor.rename(&members[at], checked);
    editor.set_string(&members[at].value, command);
    if let Some(at) = other.and_then(|other| index(other)) {
        editor.remove(scripts, at);
    }
    if let Some(object) = expected["scripts"].as_object_mut() {
        object.remove(first);
        if let Some(other) = other {
            object.remove(other);
        }
        object.insert(checked.clone(), serde_json::json!(command));
    }
}

/// \[ADR 0179\] For doctor: each script of the root's package.json at `root` that runs through
/// hushrun and has a `pre` or `post` script that the repository's package manager runs, with the
/// line to say. Empty without such a script, or a package.json that reads.
pub fn waiting(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(doc) = json::Doc::parse(&text) else {
        return Vec::new();
    };
    let top = doc.root();
    let detected = super::manager::detect(
        root,
        top.get("packageManager").and_then(json::Node::as_str),
        top.get("workspaces").is_some(),
    );
    let Some(manager) = runner(
        root,
        &detected,
        top.get("packageManager").and_then(json::Node::as_str),
    ) else {
        return Vec::new();
    };
    let Some(scripts) = top.get("scripts") else {
        return Vec::new();
    };
    let Some(members) = scripts.members() else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for member in members {
        let Some(command) = member.value.as_str() else {
            continue;
        };
        if !command.contains("hushrun run") {
            continue;
        }
        let script = &member.key;
        if scripts.get(&format!("pre{script}")).is_some() {
            lines.push(format!(
                "{script}: {manager} runs pre{script} before hushrun can skip it; hushrun init folds it into the check"
            ));
        }
        if scripts.get(&format!("post{script}")).is_some() {
            lines.push(format!(
                "{script}: {manager} runs post{script} after it, even when hushrun skips it; hushrun init folds it into the check"
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scripts(text: &str) -> json::Doc {
        json::Doc::parse(text).unwrap()
    }

    // covers: C-15
    #[test]
    fn a_pre_and_a_post_script_move_into_the_check() {
        let doc = scripts(
            r#"{"scripts": {"prelint": "node gen.js", "lint": "eslint .", "postlint": "echo done"}}"#,
        );
        let s = doc.root().get("scripts").unwrap();
        let found = find(s, "lint", "hushrun run -- eslint .", Some("npm"), false).unwrap();
        assert_eq!(
            found.what,
            What::Moved {
                checked: "lint:checked".into(),
                command: "node gen.js && eslint . && echo done".into(),
                script: "hushrun run lint -- npm run lint:checked".into(),
            }
        );
        // A scope and a name the run gives stay.
        let found = find(
            s,
            "lint",
            "hushrun run --scope code -- eslint .",
            Some("pnpm"),
            false,
        )
        .unwrap();
        let What::Moved { script, .. } = &found.what else {
            panic!("{found:?}")
        };
        assert_eq!(
            script,
            "hushrun run --scope code lint -- pnpm run lint:checked"
        );
        // The edit: the pre script becomes the new one where it was, the post script goes.
        let mut editor = doc.editor();
        let mut expected = json::value(doc.text()).unwrap();
        let found = find(s, "lint", "hushrun run -- eslint .", Some("npm"), false).unwrap();
        edit(s, &found, &mut editor, &mut expected);
        let lint = s.get("lint").unwrap();
        editor.set_string(lint, "hushrun run lint -- npm run lint:checked");
        expected["scripts"]["lint"] = serde_json::json!("hushrun run lint -- npm run lint:checked");
        let text = editor.finish();
        assert_eq!(
            text,
            r#"{"scripts": {"lint:checked": "node gen.js && eslint . && echo done", "lint": "hushrun run lint -- npm run lint:checked"}}"#
        );
        assert_eq!(json::value(&text).unwrap(), expected);
    }

    // covers: C-15
    #[test]
    fn what_init_cant_join_or_no_manager_runs_stays() {
        let doc = scripts(
            r#"{"scripts": {"prelint": "gen || true", "lint": "eslint .", "pretest": "gen # types", "test": "jest", "fmt:checked": "x", "prefmt": "a", "fmt": "b"}}"#,
        );
        let s = doc.root().get("scripts").unwrap();
        let left = |script: &str, command: &str| match find(s, script, command, Some("npm"), false)
            .map(|found| found.what)
        {
            Some(What::Left(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            left("lint", "hushrun run -- eslint ."),
            "prelint: it uses ||"
        );
        assert_eq!(
            left("test", "hushrun run -- jest"),
            "pretest: it holds a #, which may start a comment"
        );
        assert_eq!(
            left("fmt", "hushrun run -- b"),
            "package.json has a script fmt:checked already"
        );
        // No package manager here runs them: nothing to say. --keep-pre-scripts keeps them.
        assert_eq!(find(s, "test", "hushrun run -- jest", None, false), None);
        assert_eq!(
            find(s, "fmt", "hushrun run -- b", Some("npm"), true).map(|f| f.what),
            Some(What::Left("--keep-pre-scripts".into()))
        );
    }

    // covers: C-15
    #[test]
    fn only_a_package_manager_that_runs_them_moves_them() {
        let runner_in = |files: &[(&str, &str)], package_manager: Option<&str>| {
            let dir = tempfile::tempdir().unwrap();
            for (path, text) in files {
                std::fs::write(dir.path().join(path), text).unwrap();
            }
            let detected = super::super::manager::detect(dir.path(), package_manager, false);
            runner(dir.path(), &detected, package_manager)
        };
        assert_eq!(runner_in(&[], None), Some("npm"));
        // npm's ignore-scripts stops them.
        assert_eq!(
            runner_in(&[(".npmrc", "ignore-scripts=true\n")], None),
            None
        );
        assert_eq!(
            runner_in(&[("yarn.lock", "# yarn lockfile v1\n")], None),
            Some("yarn")
        );
        // Yarn from 2 on runs none.
        assert_eq!(runner_in(&[], Some("yarn@4.1.0")), None);
        assert_eq!(runner_in(&[("bun.lock", "{}")], None), Some("bun"));
        // pnpm: on by default from 9, off in 7 and 8, else as the repository sets it.
        assert_eq!(runner_in(&[], Some("pnpm@9.15.0")), Some("pnpm"));
        assert_eq!(runner_in(&[], Some("pnpm@8.15.0")), None);
        assert_eq!(runner_in(&[("pnpm-lock.yaml", "")], None), None);
        assert_eq!(
            runner_in(
                &[(".npmrc", "enable-pre-post-scripts=true\n")],
                Some("pnpm@8.15.0")
            ),
            Some("pnpm")
        );
        assert_eq!(
            runner_in(
                &[("pnpm-workspace.yaml", "enablePrePostScripts: false\n")],
                Some("pnpm@10.0.0")
            ),
            None
        );
    }
}
