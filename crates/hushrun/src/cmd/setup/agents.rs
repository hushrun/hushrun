//! What `hushrun init` writes for coding agents (C-24): a skill, and a block in AGENTS.md.
//!
//! Claude Code reads `.claude/skills`, and Codex `.agents/skills`; OpenCode and Cursor read both,
//! so these two copies reach all four. They are in the repository, so every clone and sandbox has
//! them, and `recipes/agents/` is the one place their text lives. \[ADR 0065\] What each copy is,
//! next to this hushrun's, is [`skill::state_of`]'s to say.

use std::path::Path;

use hushrun_ci::platforms::{Kind, Platform};

use crate::skill::{self, State};

/// The skill.
pub const SKILL: &str = skill::SKILL;
/// The block for AGENTS.md.
const BLOCK: &str = include_str!("../../../../../recipes/agents/AGENTS.md");

const SKILLS: [&str; 2] = skill::IN_REPOSITORY;
const INSTRUCTIONS: &str = "AGENTS.md";
const BLOCK_START: &str = "<!-- hushrun:start";
const BLOCK_END: &str = "<!-- hushrun:end -->";

/// A file init writes for agents, and what it is for.
pub struct File {
    pub path: String,
    pub text: String,
    pub change: String,
}

/// \[ADR 0142\] An agent cloud a team uses, whose files init writes (C-145).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cloud {
    ClaudeCode,
    Cursor,
    Copilot,
    Codex,
    Jules,
    Devin,
    Devcontainer,
    Antigravity,
}

impl Cloud {
    pub const ALL: [Cloud; 8] = [
        Cloud::ClaudeCode,
        Cloud::Cursor,
        Cloud::Copilot,
        Cloud::Codex,
        Cloud::Jules,
        Cloud::Devin,
        Cloud::Devcontainer,
        Cloud::Antigravity,
    ];

    /// Its word, as `--agent-clouds` takes it.
    pub fn word(self) -> &'static str {
        match self {
            Cloud::ClaudeCode => "claude-code",
            Cloud::Cursor => "cursor",
            Cloud::Copilot => "copilot",
            Cloud::Codex => "codex",
            Cloud::Jules => "jules",
            Cloud::Devin => "devin",
            Cloud::Devcontainer => "devcontainer",
            Cloud::Antigravity => "antigravity",
        }
    }

    fn parse(word: &str) -> Option<Cloud> {
        Cloud::ALL.into_iter().find(|cloud| cloud.word() == word)
    }

    /// \[ADR 0168\] The files init writes for it, from the repository's root: where its hooks
    /// are.
    pub fn paths(self) -> &'static [&'static str] {
        match self {
            Cloud::ClaudeCode => &[".claude/settings.json"],
            Cloud::Cursor => &[
                ".cursor/hooks.json",
                CURSOR_SCRIPT,
                ".cursor/environment.json",
            ],
            Cloud::Copilot => &[
                ".github/hooks/hushrun.json",
                ".github/workflows/copilot-setup-steps.yml",
            ],
            Cloud::Devcontainer => &[".devcontainer/devcontainer.json"],
            Cloud::Antigravity => &[ANTIGRAVITY_HOOKS],
            Cloud::Codex | Cloud::Jules | Cloud::Devin => &[],
        }
    }

    /// \[ADR 0168\] The cloud of a hosted platform of C-140's table, by its id.
    pub fn of_platform(id: &str) -> Option<Cloud> {
        Some(match id {
            "claude-code-web" => Cloud::ClaudeCode,
            "cursor-cloud" => Cloud::Cursor,
            "copilot-cloud" => Cloud::Copilot,
            "codex-cloud" => Cloud::Codex,
            "antigravity-remote" => Cloud::Antigravity,
            _ => return None,
        })
    }
}

/// \[ADR 0168\] A command an agent cloud's files start through npx, so with the repository's own
/// hushrun, and the first release that does what they start it for (C-145). This one table says
/// it: init reads it to check the repository's pin, and so does `hushrun doctor`. A row's command
/// is what follows `npx --no-install hushrun ` in the file; a command can have more than one row,
/// each for something it does.
#[derive(Debug)]
pub struct Need {
    pub starts: &'static str,
    /// The first release that has it.
    pub since: &'static str,
    /// What for, as a line says it after `which needs hushrun <since> or later`.
    pub what: &'static str,
}

impl Need {
    pub fn version(&self) -> semver::Version {
        semver::Version::parse(self.since).expect("NEEDS holds versions")
    }

    /// What a line says of it in the file at `path`.
    pub fn started_by(&self, path: &str) -> String {
        format!(
            "{path} starts `hushrun {}`, which needs hushrun {} or later {}",
            self.starts, self.since, self.what
        )
    }
}

/// \[ADR 0168\] Each row of it: the release where the command, or what it does there, came.
pub const NEEDS: &[Need] = &[
    Need {
        starts: "flush",
        since: "0.20.0",
        what: "to send what a session passed",
    },
    Need {
        starts: "login --session",
        since: "0.20.0",
        what: "to make the agent's session",
    },
    Need {
        starts: "build pull",
        since: "0.20.0",
        what: "to pull the baked store",
    },
    Need {
        starts: "hook session-start",
        since: "0.20.0",
        what: "to warm a cloud session and tell the agent what passed",
    },
    Need {
        starts: "hook session-start",
        since: "0.22.0",
        what: "to pull the package store there too",
    },
    Need {
        starts: "hook session-start --format antigravity",
        since: "0.22.0",
        what: "to answer in Antigravity's format",
    },
    Need {
        starts: "hook stop",
        since: "0.22.0",
        what: "to send what an agent passed when it is idle",
    },
];

/// \[ADR 0168\] The rows of [`NEEDS`] that `text` starts through npx.
fn needs_of(text: &str) -> impl Iterator<Item = &'static Need> + '_ {
    NEEDS
        .iter()
        .filter(move |need| text.contains(&format!("{} {}", runner(true), need.starts)))
}

/// \[ADR 0168\] Each file of `clouds` that starts hushrun through npx, as `planned` leaves it in
/// `root` (the plan's text, else the file's), with the newest row of [`NEEDS`] it starts.
pub fn needs(root: &Path, clouds: &[Cloud], planned: &[File]) -> Vec<(String, &'static Need)> {
    let mut found = Vec::new();
    for path in clouds.iter().flat_map(|cloud| cloud.paths()) {
        let text = match planned.iter().find(|file| file.path == *path) {
            Some(file) => file.text.clone(),
            None => match std::fs::read_to_string(root.join(path)) {
                Ok(text) => text,
                Err(_) => continue,
            },
        };
        let rows: Vec<&'static Need> = needs_of(&text).collect();
        if let Some(need) = newest_of(rows.iter().copied()) {
            found.push(((*path).to_string(), need));
        }
    }
    found
}

/// The newest of `needs`: of rows as new, the one whose command is the most exact, then the first.
pub fn newest<'a>(needs: &'a [(String, &'static Need)]) -> Option<&'a (String, &'static Need)> {
    needs
        .iter()
        .reduce(|a, b| if newer(b.1, a.1) { b } else { a })
}

fn newest_of(needs: impl Iterator<Item = &'static Need>) -> Option<&'static Need> {
    needs.reduce(|a, b| if newer(b, a) { b } else { a })
}

/// Whether `b` goes before `a` as what a file needs.
fn newer(b: &Need, a: &Need) -> bool {
    (b.version(), b.starts.len()) > (a.version(), a.starts.len())
}

/// \[ADR 0168\] The hosted platform of C-140's table this runs in, and its cloud.
pub fn hosted_cloud(env: &hushrun_ci::Env) -> Option<(&'static Platform, Cloud)> {
    let platform = hushrun_ci::sandbox(env).filter(|p| p.kind == Kind::Platform)?;
    Some((platform, Cloud::of_platform(platform.id)?))
}

/// \[ADR 0168\] What init says when it runs in a hosted platform's sandbox (C-145): which, the
/// command that adds that cloud's files unless `--agent-clouds` names it already, and what only a
/// person can do in that platform's settings, for an agent to tell them.
#[derive(Debug, Clone)]
pub struct Sandbox {
    pub platform: &'static Platform,
    pub cloud: Cloud,
    /// `--agent-clouds` names it.
    pub named: bool,
    pub command: Option<String>,
    /// The allowed hosts, the credential and the setup script, a line each.
    pub steps: Vec<String>,
}

impl Sandbox {
    /// For a run with `args`, whose clouds are `clouds`, whose backend is `backend` when its files
    /// name one: `None` outside a hosted platform's sandbox.
    pub fn here(
        env: &hushrun_ci::Env,
        args: &crate::cli::InitArgs,
        clouds: &[Cloud],
        backend: Option<&str>,
    ) -> Option<Sandbox> {
        let (platform, cloud) = hosted_cloud(env)?;
        let named = clouds.contains(&cloud);
        let command = (!named).then(|| {
            let mut all = clouds.to_vec();
            all.push(cloud);
            let words: Vec<&str> = all.iter().map(|c| c.word()).collect();
            let mut command = format!(
                "{} init --agent-clouds {}",
                crate::cmd::ready::hushrun(),
                words.join(",")
            );
            if args.local {
                command.push_str(" --local");
            }
            if let Some(org) = &args.org {
                command.push_str(&format!(" --org {org}"));
            }
            if args.yes {
                command.push_str(" --yes");
            }
            command
        });
        let hosts = crate::cmd::doctor::sandbox::hosts(backend, None);
        let hosts: Vec<&str> = hosts.iter().map(|(host, _, _)| host.as_str()).collect();
        let allowed = format!(
            "Allowed hosts: {}",
            crate::cmd::doctor::sandbox::allowlist_line(Some(platform), &hosts)
        );
        // The platform's credential in the words C-141's lines use where they find none: one phrase,
        // beside the platforms' table.
        let credential =
            hushrun_ci::platforms::credential(platform).unwrap_or("the one its docs name");
        let setup = setup_step(cloud);
        Some(Sandbox {
            platform,
            cloud,
            named,
            command,
            steps: vec![
                allowed,
                format!("Credential: {credential}"),
                format!("Setup script: {setup}"),
            ],
        })
    }

    /// Its lines in init's text.
    pub fn print(&self) {
        let name = self.platform.name;
        match &self.command {
            Some(command) => println!(
                "\nThis runs in {name}, a hosted agent's sandbox. init writes its hooks only when --agent-clouds names it:\n  {command}"
            ),
            None => println!("\nThis runs in {name}, a hosted agent's sandbox."),
        }
        println!(
            "What only a person can do, in {} settings:",
            self.platform.possessive()
        );
        for step in &self.steps {
            println!("  - {step}");
        }
    }

    /// Its field in the plan as JSON, `agentCloud`.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "platform": self.platform.id,
            "name": self.platform.name,
            "cloud": self.cloud.word(),
            "named": self.named,
            "command": self.command,
            "steps": self.steps,
        })
    }
}

/// \[ADR 0168\] What a cloud's setup script does, in that platform's settings, which only a person
/// can change. Its credential is `hushrun_ci::platforms::credential`'s, and its hosts C-140's
/// table's.
fn setup_step(cloud: Cloud) -> String {
    match cloud {
        Cloud::ClaudeCode => format!(
            "paste recipes/agent-clouds/claude-code-setup.sh into the environment's Setup script, with your install command: it installs hushrun, pulls a public repository's stores into the disk sessions start from, installs through them and records what it did; a private repository's stores come with the SessionStart hook, since setup sees no variable and no Network secret, so never put a token in the script: {CLAUDE_SETUP_URL}"
        ),
        Cloud::Cursor => "point the environment's environment.json location at the committed .cursor/environment.json, whose install runs .cursor/hushrun-install.sh, once it is merged to the default branch, which Builds read".into(),
        Cloud::Copilot => "merge .github/workflows/copilot-setup-steps.yml to the default branch, where Copilot reads it".into(),
        Cloud::Codex => "the environment's setup script installs the dependencies, swaps HUSHRUN_BEARER for a session and fetches results while there is a network, as recipes/agent-clouds/codex-setup.sh does".into(),
        Cloud::Antigravity => format!(
            "paste recipes/agent-clouds/antigravity-env-setup.sh into the remote project's Environment setup script, with your install command, and for a private repository's pulls put HUSHRUN_REGISTRY_TOKEN in the project's secret store, never in the script: {ANTIGRAVITY_SETUP_URL}"
        ),
        // No hosted platform of C-140's table is one of these.
        Cloud::Jules | Cloud::Devin | Cloud::Devcontainer => "the one its docs name".into(),
    }
}

/// Where each cloud's own files say a team uses it: files the team wrote, never one init writes.
const SIGNS: [(Cloud, &str); 4] = [
    (Cloud::ClaudeCode, ".claude/settings.json"),
    (Cloud::Cursor, ".cursor"),
    (Cloud::Copilot, ".github/workflows/copilot-setup-steps.yml"),
    (Cloud::Devcontainer, ".devcontainer/devcontainer.json"),
];

/// The clouds the repository at `root` already has files for. \[ADR 0165\] Antigravity's
/// `.agents/hooks.json` counts only with a group other than hushrun's: init writes that one.
pub fn clouds_in(root: &Path) -> Vec<Cloud> {
    let mut clouds: Vec<Cloud> = SIGNS
        .iter()
        .filter(|(_, path)| root.join(path).exists())
        .map(|(cloud, _)| *cloud)
        .collect();
    let groups = std::fs::read_to_string(root.join(ANTIGRAVITY_HOOKS))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if groups
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .is_some_and(|groups| groups.keys().any(|name| name != ANTIGRAVITY_GROUP))
    {
        clouds.push(Cloud::Antigravity);
    }
    clouds
}

/// `words`, read: a word hushrun doesn't know is a usage error; `none` is none.
pub fn parse_clouds(words: &[String]) -> Result<Vec<Cloud>, String> {
    let mut clouds = Vec::new();
    for word in words.iter().map(|w| w.trim().to_ascii_lowercase()) {
        match word.as_str() {
            "" | "none" => {}
            word => match Cloud::parse(word) {
                Some(cloud) if !clouds.contains(&cloud) => clouds.push(cloud),
                Some(_) => {}
                None => {
                    return Err(format!(
                        "--agent-clouds: {word:?} is none of {}, none",
                        Cloud::ALL.map(Cloud::word).join(", ")
                    ));
                }
            },
        }
    }
    clouds.sort();
    Ok(clouds)
}

/// \[ADR 0142\] The clouds init writes files for: `--agent-clouds`, and none without it (a
/// repository's own `.claude/settings.json` is no sign the team wants hooks there). A person at a terminal (no `--yes`, `--dry-run` or JSON) who named none is told how,
/// in one line: init asks nothing more of the terminal, whose answers its other questions read.
/// \[ADR 0168\] In a hosted platform's sandbox, [`Sandbox`] says it instead, in the plan.
pub fn chosen(
    args: &crate::cli::InitArgs,
    root: &Path,
    json: bool,
) -> Result<Vec<Cloud>, crate::exit::Failure> {
    use std::io::IsTerminal as _;
    if let Some(words) = &args.agent_clouds {
        let clouds =
            parse_clouds(words).map_err(|e| crate::exit::Failure::usage(anyhow::anyhow!(e)))?;
        if clouds.contains(&Cloud::Antigravity) && !json {
            eprintln!("{ANTIGRAVITY_SETUP_LINE}");
        }
        if clouds.contains(&Cloud::ClaudeCode) && !json {
            eprintln!("{CLAUDE_SETUP_LINE}");
        }
        return Ok(clouds);
    }
    let found = clouds_in(root);
    let terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let hosted = hosted_cloud(&hushrun_ci::Env::from_process()).is_some();
    if terminal && !args.yes && !args.dry_run && !json && !hosted {
        eprintln!(
            "hushrun: which agent clouds does your team use? hushrun init --agent-clouds {} adds their hooks{}",
            Cloud::ALL.map(Cloud::word).join(","),
            if found.is_empty() {
                String::new()
            } else {
                format!(
                    "; this repository has files for {}",
                    found
                        .iter()
                        .map(|c| c.word())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
    }
    Ok(Vec::new())
}

/// What differs from the repository at `root`. \[ADR 0065\] A copy a newer hushrun wrote stays:
/// this hushrun's skill is the older one, and `ready` says to update hushrun. \[ADR 0142\] And
/// the files of the agent clouds `clouds`, each started through npx where `npm` (a package.json
/// holds hushrun), else from `PATH`.
pub fn plan(root: &Path, clouds: &[Cloud], npm: bool) -> Vec<File> {
    let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
    let mut files = Vec::new();
    for path in SKILLS {
        let found = read(path);
        let change = match skill::state_of(found.as_deref()) {
            State::Current | State::Newer(_) => continue,
            State::Absent => "hushrun's skill for coding agents",
            State::Older(_) | State::Edited => "updates hushrun's skill for coding agents",
        };
        files.push(File {
            path: path.to_string(),
            text: SKILL.to_string(),
            change: change.into(),
        });
    }
    let found = read(INSTRUCTIONS);
    if let Some(text) = with_block(found.as_deref()) {
        files.push(File {
            path: INSTRUCTIONS.to_string(),
            text,
            change: match found {
                Some(found) if found.contains(BLOCK_START) => "updates its hushrun block".into(),
                Some(_) => "adds a hushrun block, and keeps the rest".into(),
                None => "a new file: what agents do before they push".into(),
            },
        });
    }
    files.extend(cloud_files(root, clouds, npm));
    files
}

/// The command that starts hushrun in a hook.
fn runner(npm: bool) -> &'static str {
    if npm {
        "npx --no-install hushrun"
    } else {
        "hushrun"
    }
}

/// \[ADR 0142\] What each cloud gets (C-145): an end-of-session hook that runs `hushrun flush`
/// (Claude Code's `Stop` in `.claude/settings.json`, which also gets a `SessionStart` that runs
/// `hushrun hook session-start` in Claude Code on the web, ADR 0161; Cursor's `stop` in `.cursor/hooks.json`; Copilot's
/// `sessionEnd` in `.github/hooks/hushrun.json`; Antigravity's `hushrun` group in `.agents/hooks.json`,
/// ADR 0165), Cursor's install script and the `install` of its
/// `.cursor/environment.json` (ADR 0164), Copilot's setup steps, and a dev container's
/// feature. A file there keeps everything it has: JSON gets hushrun's hook added where it lacks it;
/// a workflow or a dev container's file that exists is left as it is.
fn cloud_files(root: &Path, clouds: &[Cloud], npm: bool) -> Vec<File> {
    let run = runner(npm);
    let flush = format!("{run} flush -q || true");
    let mut files = Vec::new();
    let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
    let json_hook =
        |path: &str, add: &dyn Fn(&mut serde_json::Value) -> bool, change: &str| -> Option<File> {
            let found = read(path);
            let mut value = match found.as_deref() {
                Some(text) => match serde_json::from_str::<serde_json::Value>(text) {
                    Ok(value) if value.is_object() => value,
                    // A file that doesn't read stays as it is.
                    _ => return None,
                },
                None => serde_json::json!({}),
            };
            add(&mut value).then(|| {
                let mut text = serde_json::to_string_pretty(&value).unwrap_or_default();
                text.push('\n');
                File {
                    path: path.to_string(),
                    text,
                    change: change.to_string(),
                }
            })
        };
    for cloud in clouds {
        match cloud {
            Cloud::ClaudeCode => {
                let start = session_start(run);
                let entry = serde_json::json!({
                    "type": "command",
                    "command": start,
                    "timeout": crate::cmd::session_start::HOOK_TIMEOUT_SECONDS,
                });
                let migrates = read(".claude/settings.json")
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .is_some_and(|mut value| replace_old_pull(&mut value, &entry, &start));
                files.extend(json_hook(
                    ".claude/settings.json",
                    &|value| {
                        let a = add_hook(value, &["hooks", "Stop"], || {
                            serde_json::json!({"hooks": [{"type": "command", "command": flush}]})
                        }, &flush);
                        // \[ADR 0161\] An earlier init's `build pull` gives way to this hook.
                        let b = replace_old_pull(value, &entry, &start);
                        let c = add_hook(value, &["hooks", "SessionStart"], || {
                            serde_json::json!({"hooks": [entry.clone()]})
                        }, &start);
                        a || b || c
                    },
                    if migrates {
                        "Claude Code's hooks: the session-start hook an earlier init wrote becomes `hook session-start`, which warms a cloud session and tells Claude what passed"
                    } else {
                        "Claude Code's hooks: send what a session passed when it stops, and warm a cloud session when it starts and tell Claude what passed"
                    },
                ));
            }
            Cloud::Cursor => {
                files.extend(json_hook(
                    ".cursor/hooks.json",
                    &|value| {
                        if value.get("version").is_none() {
                            value["version"] = serde_json::json!(1);
                        }
                        add_hook(
                            value,
                            &["hooks", "stop"],
                            || serde_json::json!({"command": flush}),
                            &flush,
                        )
                    },
                    "Cursor's stop hook: send what an agent passed when it stops",
                ));
                // \[ADR 0164\] What Cursor's Build runs before it snapshots the disk.
                files.extend(script_file(
                    read(CURSOR_SCRIPT).as_deref(),
                    &OLD_CURSOR_SCRIPTS,
                ));
                files.extend(json_hook(
                    ".cursor/environment.json",
                    &|value| {
                        // \[ADR 0187\] An `install` init can't read leaves the whole file alone.
                        if value.get("install").is_some_and(|v| !v.is_string()) {
                            return false;
                        }
                        let install = with_cursor_install(value);
                        let start = with_cursor_start(value);
                        install || start
                    },
                    "Cursor's environment: run that install script when Cursor builds the environment, after the install command already there, and put the pre-push hook in each agent's clone when it starts",
                ));
            }
            Cloud::Copilot => {
                files.extend(json_hook(
                    ".github/hooks/hushrun.json",
                    &|value| {
                        if value.get("version").is_none() {
                            value["version"] = serde_json::json!(1);
                        }
                        add_hook(value, &["hooks", "sessionEnd"], || {
                            serde_json::json!({"type": "command", "bash": flush, "timeoutSec": 60})
                        }, &flush)
                    },
                    "Copilot's sessionEnd hook: send what the agent passed when its session ends",
                ));
                let steps = ".github/workflows/copilot-setup-steps.yml";
                if read(steps).is_none() {
                    files.push(File {
                        path: steps.to_string(),
                        text: copilot_steps(npm),
                        change:
                            "Copilot's setup steps: a session for the agent, and the baked store"
                                .into(),
                    });
                }
            }
            Cloud::Devcontainer => {
                let path = ".devcontainer/devcontainer.json";
                if read(path).is_none() {
                    files.push(File {
                        path: path.to_string(),
                        text: DEVCONTAINER.to_string(),
                        change: "a dev container with hushrun's feature".into(),
                    });
                }
            }
            // \[ADR 0165\] One group of hushrun's own beside the others; one that is there,
            // edited or not, stays as it is.
            Cloud::Antigravity => {
                files.extend(json_hook(
                    ANTIGRAVITY_HOOKS,
                    &|value| {
                        if value.get(ANTIGRAVITY_GROUP).is_some() {
                            return false;
                        }
                        value[ANTIGRAVITY_GROUP] = antigravity_group(run);
                        true
                    },
                    "Antigravity's hooks: warm a Remote Agent conversation when it starts and tell the agent what passed, and send what it passed when it is idle",
                ));
            }
            // Their setup lives in the platform's settings: the docs say what goes there.
            Cloud::Codex | Cloud::Jules | Cloud::Devin => {}
        }
    }
    files
}

/// \[ADR 0165\] Antigravity's hooks file, and the name of hushrun's group in it.
const ANTIGRAVITY_HOOKS: &str = ".agents/hooks.json";
const ANTIGRAVITY_GROUP: &str = "hushrun";
/// \[ADR 0165\] How long Antigravity gives the stop hook: its default.
const ANTIGRAVITY_STOP_TIMEOUT_SECONDS: u64 = 30;

/// \[ADR 0165\] What init says when `antigravity` is named: the Environment setup recipe lives in
/// the remote project's settings, so init can't write it.
const ANTIGRAVITY_SETUP_LINE: &str = "hushrun: Antigravity's Environment setup is in the remote project's settings, so init can't write it: paste recipes/agent-clouds/antigravity-env-setup.sh there, which installs hushrun and pulls the baked and package stores: https://github.com/hushrun/hushrun/blob/main/recipes/agent-clouds/antigravity-env-setup.sh";
/// \[ADR 0187\] What init says when `claude-code` is named: the environment's Setup script is in
/// Claude Code on the web's settings, so init can't write it (C-178).
const CLAUDE_SETUP_LINE: &str = "hushrun: Claude Code on the web's Setup script is in the environment's settings, so init can't write it: paste recipes/agent-clouds/claude-code-setup.sh there, which installs hushrun and pulls a public repository's stores into the disk its sessions start from (a private one's come with the SessionStart hook; never put a token in the script): https://github.com/hushrun/hushrun/blob/main/recipes/agent-clouds/claude-code-setup.sh";
/// \[ADR 0187\] Claude Code on the web's setup recipe, on GitHub's `main`.
const CLAUDE_SETUP_URL: &str =
    "https://github.com/hushrun/hushrun/blob/main/recipes/agent-clouds/claude-code-setup.sh";
/// \[ADR 0168\] The Environment setup recipe, on GitHub's `main`.
const ANTIGRAVITY_SETUP_URL: &str =
    "https://github.com/hushrun/hushrun/blob/main/recipes/agent-clouds/antigravity-env-setup.sh";

/// \[ADR 0165\] hushrun's group in `.agents/hooks.json` (C-145): `SessionStart` runs `hook
/// session-start` and `Stop` runs `hook stop`, both in Antigravity's format, and each prints `{}`
/// when hushrun can't start. No gate: session start prints `{}` outside a hosted sandbox.
fn antigravity_group(run: &str) -> serde_json::Value {
    serde_json::json!({
        "SessionStart": [{
            "type": "command",
            "command": format!("{run} hook session-start --format antigravity || echo '{{}}'"),
            "timeout": crate::cmd::session_start::HOOK_TIMEOUT_SECONDS,
        }],
        "Stop": [{
            "type": "command",
            "command": format!("{run} hook stop --format antigravity || echo '{{}}'"),
            "timeout": ANTIGRAVITY_STOP_TIMEOUT_SECONDS,
        }],
    })
}

/// \[ADR 0164\] Where Cursor's install script goes, and the command `install` runs it with.
const CURSOR_SCRIPT: &str = ".cursor/hushrun-install.sh";
const CURSOR_INSTALL: &str = "sh .cursor/hushrun-install.sh";

/// \[ADR 0164\] Cursor's install script (C-145): installs hushrun when it is missing, pulls the
/// baked store into `/hushrun` as root, and fetches results as the user; it always exits 0.
/// `recipes/agent-clouds/` is the one place its text lives.
fn cursor_install_script() -> &'static str {
    include_str!("../../../../../recipes/agent-clouds/cursor-hushrun-install.sh")
}

/// \[ADR 0164\] The install scripts an earlier hushrun wrote, which init replaces. A change to the
/// script adds the text it replaces here: \[ADR 0167\] 0.22's, which recorded nothing.
const OLD_CURSOR_SCRIPTS: [&str; 1] = [include_str!("old/cursor-hushrun-install-0.22.sh")];

/// What the install script in a repository is, next to this hushrun's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Absent,
    Current,
    /// One an earlier hushrun wrote, as it wrote it.
    Older,
    /// Anything else: a hand edit, which stays.
    Edited,
}

/// The one place that says what `found` is: missing, this hushrun's script, one of `older`, or
/// edited.
fn script_state(found: Option<&str>, older: &[&str]) -> Script {
    match found {
        None => Script::Absent,
        Some(text) if text == cursor_install_script() => Script::Current,
        Some(text) if older.contains(&text) => Script::Older,
        Some(_) => Script::Edited,
    }
}

/// The install script to write over `found`, or `None` when it stays as it is.
fn script_file(found: Option<&str>, older: &[&str]) -> Option<File> {
    let change = match script_state(found, older) {
        Script::Current | Script::Edited => return None,
        Script::Absent => {
            "Cursor's install script: pull the baked store and fetch results while Cursor builds the environment, and record what it did for hushrun doctor"
        }
        Script::Older => {
            "Cursor's install script: an older copy becomes the one that pulls the baked store, fetches results and records what it did for hushrun doctor"
        }
    };
    Some(File {
        path: CURSOR_SCRIPT.to_string(),
        text: cursor_install_script().to_string(),
        change: change.to_string(),
    })
}

/// \[ADR 0164\] Points `.cursor/environment.json`'s `install` at the script, after the command
/// already there, joined with `&&` so that a failing dependency install still fails the Build.
/// An `install` that already names the script, or isn't a string, stays. Whether it changed.
fn with_cursor_install(value: &mut serde_json::Value) -> bool {
    let install = match value.get("install") {
        None => CURSOR_INSTALL.to_string(),
        Some(serde_json::Value::String(text)) if text.contains(CURSOR_SCRIPT) => return false,
        Some(serde_json::Value::String(text)) => {
            let text = text.trim_end_matches(|c: char| c.is_whitespace() || c == ';');
            if text.trim().is_empty() {
                CURSOR_INSTALL.to_string()
            } else {
                format!("{text} && {CURSOR_INSTALL}")
            }
        }
        Some(_) => return false,
    };
    value["install"] = serde_json::Value::String(install);
    true
}

/// \[ADR 0187\] What `.cursor/environment.json`'s `start` runs when each agent's machine starts:
/// the pre-push hook, into the folder Cursor names in `core.hooksPath` (C-145). The Build's disk
/// has no hook there, since Cursor makes that folder as the agent starts, and without this the
/// hook is there only from the agent's first `hushrun run` or `ready`. `hook install` makes a
/// folder that is missing, and `|| true` leaves a start whose hushrun is missing, or fails, as it
/// would be without it. From `PATH`, as the install script puts hushrun there.
const CURSOR_START: &str = "hushrun hook install -q || true";

/// \[ADR 0187\] Adds [`CURSOR_START`] to `.cursor/environment.json`'s `start`, after a command
/// already there, joined with `;` so that a failing one doesn't keep the hook out. A `start` that
/// already installs hushrun's hook, or isn't a string, stays. Whether it changed.
fn with_cursor_start(value: &mut serde_json::Value) -> bool {
    let start = match value.get("start") {
        None => CURSOR_START.to_string(),
        Some(serde_json::Value::String(text)) if text.contains("hook install") => return false,
        Some(serde_json::Value::String(text)) => {
            let text = text.trim_end_matches(|c: char| c.is_whitespace() || c == ';');
            if text.trim().is_empty() {
                CURSOR_START.to_string()
            } else {
                format!("{text}; {CURSOR_START}")
            }
        }
        Some(_) => return false,
    };
    value["start"] = serde_json::Value::String(start);
    true
}

/// \[ADR 0161\] Claude Code's `SessionStart` command (C-145): gated on Claude Code on the web, so
/// nothing starts elsewhere, and never failing the session.
pub(crate) fn session_start(run: &str) -> String {
    format!("[ \"$CLAUDE_CODE_REMOTE\" != true ] || {run} hook session-start || true")
}

/// \[ADR 0161\] The `SessionStart` commands an earlier init wrote (ADR 0143), for either runner.
fn old_pulls() -> [String; 2] {
    [runner(true), runner(false)]
        .map(|run| format!("[ \"$CLAUDE_CODE_REMOTE\" != true ] || {run} build pull -q || true"))
}

/// \[ADR 0161\] Puts `hook` where `SessionStart` holds an earlier init's `build pull`, and takes out
/// any other copy of it, an entry left with no hook going too; when a hook already runs `command`,
/// the old one only goes. Every other entry and field stays. Whether it changed anything.
fn replace_old_pull(
    value: &mut serde_json::Value,
    hook: &serde_json::Value,
    command: &str,
) -> bool {
    let old = old_pulls();
    let is_old = |item: &serde_json::Value| {
        item.get("command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|text| old.iter().any(|old| text.trim() == old))
    };
    let Some(list) = value
        .pointer_mut("/hooks/SessionStart")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return false;
    };
    let mut placed = list.iter().any(|entry| {
        entry["hooks"].as_array().is_some_and(|hooks| {
            hooks.iter().any(|item| {
                item.get("command").and_then(serde_json::Value::as_str) == Some(command)
            })
        })
    });
    let mut changed = false;
    for entry in list.iter_mut() {
        let Some(hooks) = entry
            .get_mut("hooks")
            .and_then(serde_json::Value::as_array_mut)
        else {
            continue;
        };
        let mut kept = Vec::with_capacity(hooks.len());
        for item in hooks.drain(..) {
            if !is_old(&item) {
                kept.push(item);
                continue;
            }
            changed = true;
            if !placed {
                kept.push(hook.clone());
                placed = true;
            }
        }
        *hooks = kept;
    }
    if changed {
        list.retain(|entry| !entry["hooks"].as_array().is_some_and(Vec::is_empty));
    }
    changed
}

/// Adds `entry` under `path` in `value` unless an entry there already holds `command`; whether it
/// added it.
fn add_hook(
    value: &mut serde_json::Value,
    path: &[&str],
    entry: impl Fn() -> serde_json::Value,
    command: &str,
) -> bool {
    let mut at = &mut *value;
    for key in path {
        if !at.get(*key).is_some_and(|v| v.is_object() || v.is_array()) {
            at[*key] = if *key == path[path.len() - 1] {
                serde_json::json!([])
            } else {
                serde_json::json!({})
            };
        }
        at = &mut at[*key];
    }
    let Some(list) = at.as_array_mut() else {
        return false;
    };
    if list.iter().any(|item| {
        item.to_string()
            .contains(&serde_json::to_string(command).unwrap_or_default()[1..])
    }) {
        return false;
    }
    list.push(entry());
    true
}

/// A dev container that installs hushrun with its feature (ADR 0143).
const DEVCONTAINER: &str = r#"{
  "name": "hushrun",
  "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
  "features": {
    "ghcr.io/hushrun/features/hushrun:1": {}
  }
}
"#;

/// Copilot's setup steps: install, a session for the agent (C-142) and the baked store (B-240).
fn copilot_steps(npm: bool) -> String {
    let (install, run) = if npm {
        ("      - run: npm ci || true\n", "npx --no-install hushrun")
    } else {
        ("      - uses: hushrun/hushrun/action/setup@v0\n", "hushrun")
    };
    format!(
        "name: Copilot setup steps\n\
         on: workflow_dispatch\n\
         jobs:\n\
         \x20 copilot-setup-steps:\n\
         \x20   runs-on: ubuntu-latest\n\
         \x20   permissions:\n\
         \x20     contents: read\n\
         \x20     id-token: write\n\
         \x20   steps:\n\
         \x20     - uses: actions/checkout@v5\n\
         {install}\
         \x20     - run: {run} login --session || true\n\
         \x20     - run: {run} build pull || true\n"
    )
}

/// AGENTS.md with hushrun's block, or `None` when it has it as it should be. An old block is
/// replaced where it is; a new one goes last.
fn with_block(existing: Option<&str>) -> Option<String> {
    let Some(text) = existing else {
        return Some(BLOCK.to_string());
    };
    if text.contains(BLOCK) {
        return None;
    }
    if let Some(start) = text.find(BLOCK_START)
        && let Some(end) = text[start..].find(BLOCK_END)
    {
        let end = start + end + BLOCK_END.len();
        let rest = text[end..].strip_prefix('\n').unwrap_or(&text[end..]);
        return Some(format!("{}{BLOCK}{rest}", &text[..start]));
    }
    let gap = match text {
        "" => "",
        text if text.ends_with("\n\n") => "",
        text if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    Some(format!("{text}{gap}{BLOCK}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: C-24
    #[test]
    fn the_skill_is_one_every_agent_loads() {
        let (front, _) = SKILL
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .expect("the skill starts with its frontmatter");
        let value = |key: &str| {
            front
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .map(str::trim)
                .unwrap_or_else(|| panic!("no {key}"))
        };
        // OpenCode's rules are the strictest: the directory's name, and 1024 characters.
        assert_eq!(value("name:"), "hushrun");
        let description = value("description:");
        assert!((1..=1024).contains(&description.chars().count()));
        for path in SKILLS {
            assert!(path.ends_with("/hushrun/SKILL.md"), "{path}");
        }
        // It says what the commands it names are really called.
        for says in [
            "hushrun ready",
            "exit code 10",
            "--no-verify",
            "hushrun init --yes",
            // [ADR 0065] The rest is the guide's, which the binary prints.
            "hushrun guide",
            "hushrun skill update",
        ] {
            assert!(SKILL.contains(says), "{says}");
        }
        for says in [
            "hushrun init --yes --org <slug>",
            "hushrun hook install --warn",
            "hushrun run --force test -- vitest run",
            "hushrun skill update --global",
            "HUSHRUN_NO_UPDATE_CHECK",
        ] {
            assert!(skill::GUIDE.contains(says), "{says}");
        }
        // The agentskills.io spec's fields only, which every agent takes, and a revision.
        for line in front.lines().filter(|line| !line.starts_with(' ')) {
            let key = line.split(':').next().unwrap();
            assert!(
                ["name", "description", "compatibility", "metadata"].contains(&key),
                "{line}"
            );
        }
        assert!(value("compatibility:").chars().count() <= 500);
        // A copy that comes from a marketplace says nothing untrue, such as who wrote it.
        assert!(!SKILL.contains("written-by"));
        // Nothing that ADR 0031 took away, nor ADR 0062.
        for gone in ["audit", "first try", "hushrun approve", "--stage"] {
            assert!(!SKILL.contains(gone), "{gone}");
            assert!(!skill::GUIDE.contains(gone), "{gone}");
            assert!(!BLOCK.contains(gone), "{gone}");
        }
    }

    // covers: C-24
    #[test]
    fn init_never_takes_a_skill_back_to_an_older_revision() {
        let dir = tempfile::tempdir().unwrap();
        let newer = SKILL.replacen(
            &format!("hushrun-skill: \"{}\"", crate::skill::REVISION),
            "hushrun-skill: \"999\"",
            1,
        );
        assert_ne!(newer, SKILL);
        for path in SKILLS {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &newer).unwrap();
        }
        // [ADR 0065] A teammate's newer hushrun wrote them: this one leaves them, and says so.
        let planned = plan(dir.path(), &[], false);
        assert!(
            planned.iter().all(|file| !file.path.ends_with("SKILL.md")),
            "{:?}",
            planned.iter().map(|f| &f.path).collect::<Vec<_>>()
        );
        // Any other copy that differs, older or edited by hand, is replaced, as before: init
        // shows the change and asks.
        let older =
            "---\nname: hushrun\ndescription: old\nmetadata:\n  written-by: hushrun init\n---\n";
        std::fs::write(dir.path().join(SKILLS[0]), older).unwrap();
        let planned = plan(dir.path(), &[], false);
        assert_eq!(
            planned
                .iter()
                .filter(|f| f.path.ends_with("SKILL.md"))
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            [SKILLS[0]]
        );
    }

    /// The section of `text` under `heading`, up to the next heading of its level.
    fn section<'a>(text: &'a str, heading: &str) -> &'a str {
        let start = text.find(heading).unwrap_or_else(|| panic!("{heading:?}"));
        let rest = &text[start + heading.len()..];
        &rest[..rest.find("\n## ").unwrap_or(rest.len())]
    }

    // covers: C-24 (ADR 0168: an agent asked to set hushrun up learns that init writes an agent
    // cloud's files only when --agent-clouds names it, and that the platform's settings are the
    // person's)
    #[test]
    fn setting_hushrun_up_names_the_agent_clouds_and_leaves_their_settings_to_the_person() {
        for (text, name) in [(SKILL, "SKILL.md"), (skill::GUIDE, "GUIDE.md")] {
            let setup = section(text, "## Setting hushrun up")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            for says in [
                "--agent-clouds",
                "hosted",
                "only a person",
                "allowed hosts",
                "credential",
                "setup script",
            ] {
                assert!(setup.contains(says), "{name}: {says:?} in {setup}");
            }
        }
        // Each word of it, as --agent-clouds takes them, in the guide.
        let guide = section(skill::GUIDE, "## Setting hushrun up");
        for cloud in Cloud::ALL {
            assert!(guide.contains(cloud.word()), "{}", cloud.word());
        }
    }

    // covers: C-24, C-28, C-211 (ADR 0211: an agent asked what hushrun would save runs `hushrun
    // repeats`, leaves `gh`'s sign-in to the person, and reports the two halves apart)
    #[test]
    fn the_skill_and_the_guide_say_when_to_run_repeats() {
        for (text, name) in [(SKILL, "SKILL.md"), (skill::GUIDE, "GUIDE.md")] {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for says in [
                "`hushrun repeats`",
                "`hushrun repeats OWNER/NAME`",
                "would save",
                "how often",
                "through `gh`",
                "signed out, tell the person the command it prints",
                "changes nothing",
                "what it measured in CI and what it estimated apart",
            ] {
                assert!(text.contains(says), "{name}: {says:?}");
            }
        }
        assert!(SKILL.contains("0.28.0 or newer for `hushrun repeats`"));
    }

    // covers: C-24 (ADR 0067: the skill is one text too, and init --local writes it)
    #[test]
    fn the_skill_holds_where_results_stay_on_this_machine() {
        let skill = SKILL.split_whitespace().collect::<Vec<_>>().join(" ");
        for gone in [
            // After init --local, and for a member who isn't signed in, CI skips nothing.
            "hushrun skips CI checks that this exact code already passed",
            "A pass here skips the same check in CI,",
            // In another language, a repository set up with --local names no backend.
            "when it has a `hushrun.yaml` that names a `backend`",
        ] {
            assert!(!skill.contains(gone), "{gone:?}");
        }
        for says in [
            "in CI too once the repository shares its results",
            "## Where results stay on this machine",
            "CI runs every check",
            "setting up with no account",
        ] {
            assert!(skill.contains(says), "{says:?}");
        }
    }

    // covers: C-24 (ADR 0067: init writes one block, with or without --local, so it says
    // nothing that only holds where results are shared)
    #[test]
    fn the_block_holds_where_results_stay_on_this_machine() {
        let block = BLOCK.split_whitespace().collect::<Vec<_>>().join(" ");
        // After init --local, CI skips nothing.
        assert!(!block.contains("skips a check in CI when"), "{block}");
        for says in [
            "skips a check when this exact code already passed it: on this machine, and in CI once the repository shares its results",
            "which `hushrun ready` said CI still runs",
        ] {
            assert!(block.contains(says), "{says:?} in {block}");
        }
    }

    // covers: C-24
    #[test]
    fn agents_md_keeps_what_it_has() {
        assert_eq!(with_block(None).unwrap(), BLOCK);
        assert_eq!(with_block(Some("")).unwrap(), BLOCK);
        assert_eq!(
            with_block(Some("# Rules\n\nBe kind.\n")).unwrap(),
            format!("# Rules\n\nBe kind.\n\n{BLOCK}")
        );
        assert_eq!(
            with_block(Some("# Rules")).unwrap(),
            format!("# Rules\n\n{BLOCK}")
        );
        // Run again, nothing changes.
        let once = with_block(Some("# Rules\n")).unwrap();
        assert_eq!(with_block(Some(&once)), None);
        // An older block is replaced where it is.
        let old = format!("# Rules\n\n{BLOCK_START} -->\nold\n{BLOCK_END}\n\n## After\n");
        assert_eq!(
            with_block(Some(&old)).unwrap(),
            format!("# Rules\n\n{BLOCK}\n## After\n")
        );
    }

    // covers: C-145
    #[test]
    fn each_cloud_gets_its_hooks_once_and_keeps_what_its_files_have() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(clouds_in(root).is_empty());
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(
            root.join(".claude/settings.json"),
            r#"{"permissions": {"allow": ["Bash(npm test)"]}}"#,
        )
        .unwrap();
        assert_eq!(clouds_in(root), [Cloud::ClaudeCode]);
        let clouds = parse_clouds(&[
            "copilot".into(),
            "claude-code".into(),
            "cursor".into(),
            "devcontainer".into(),
            "codex".into(),
        ])
        .unwrap();
        let files = cloud_files(root, &clouds, true);
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                ".claude/settings.json",
                ".cursor/hooks.json",
                ".cursor/hushrun-install.sh",
                ".cursor/environment.json",
                ".github/hooks/hushrun.json",
                ".github/workflows/copilot-setup-steps.yml",
                ".devcontainer/devcontainer.json",
            ]
        );
        let claude: serde_json::Value = serde_json::from_str(&files[0].text).unwrap();
        assert_eq!(claude["permissions"]["allow"][0], "Bash(npm test)");
        assert_eq!(
            claude["hooks"]["Stop"][0]["hooks"][0]["command"],
            "npx --no-install hushrun flush -q || true"
        );
        // ADR 0161: the one command, gated on Claude Code on the web, with a timeout for its
        // budget.
        assert_eq!(
            claude["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "[ \"$CLAUDE_CODE_REMOTE\" != true ] || npx --no-install hushrun hook session-start || true"
        );
        assert_eq!(
            claude["hooks"]["SessionStart"][0]["hooks"][0]["timeout"],
            crate::cmd::session_start::HOOK_TIMEOUT_SECONDS
        );
        const _: () = assert!(
            crate::cmd::session_start::BUDGET_SECONDS + 10
                <= crate::cmd::session_start::HOOK_TIMEOUT_SECONDS
        );
        let cursor: serde_json::Value = serde_json::from_str(&files[1].text).unwrap();
        assert_eq!(
            cursor["hooks"]["stop"][0]["command"],
            "npx --no-install hushrun flush -q || true"
        );
        // ADR 0164: the install script pulls before it fetches, as root through sudo with no
        // password, from PATH, and never fails the Build.
        let script = &files[2].text;
        let pull = script.find("build pull").unwrap();
        assert!(pull < script.find("hushrun fetch").unwrap(), "{script}");
        assert!(script.contains("sudo -n"), "{script}");
        assert!(
            script.contains("--preserve-env=HUSHRUN_REGISTRY_TOKEN"),
            "{script}"
        );
        assert!(script.trim_end().ends_with("exit 0"), "{script}");
        assert!(!script.contains("npx"), "{script}");
        let environment: serde_json::Value = serde_json::from_str(&files[3].text).unwrap();
        assert_eq!(
            environment,
            serde_json::json!({
                "install": "sh .cursor/hushrun-install.sh",
                "start": "hushrun hook install -q || true",
            })
        );
        let copilot: serde_json::Value = serde_json::from_str(&files[4].text).unwrap();
        assert_eq!(
            copilot["hooks"]["sessionEnd"][0]["bash"],
            "npx --no-install hushrun flush -q || true"
        );
        assert!(files[5].text.contains("id-token: write"));
        assert!(files[5].text.contains("login --session"));
        // Written, init has nothing more to add.
        for file in &files {
            let path = root.join(&file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &file.text).unwrap();
        }
        assert!(cloud_files(root, &clouds, true).is_empty());
        assert!(parse_clouds(&["vscode".into()]).is_err());
        assert!(parse_clouds(&["none".into()]).unwrap().is_empty());
        // Without npm, hushrun from PATH.
        let dir = tempfile::tempdir().unwrap();
        let without = cloud_files(dir.path(), &[Cloud::Cursor], false);
        assert!(
            without[0].text.contains("\"hushrun flush -q || true\""),
            "{}",
            without[0].text
        );
        // Only the stop hook follows npm: the script is the same either way.
        assert_eq!(without[1].path, ".cursor/hushrun-install.sh");
        assert_eq!(without[1].text, files[2].text);
        assert_eq!(without[2].text, files[3].text);
    }

    // covers: C-145
    #[test]
    fn antigravity_gets_one_hushrun_group_beside_the_others_once() {
        for npm in [true, false] {
            let run = runner(npm);
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let files = cloud_files(root, &[Cloud::Antigravity], npm);
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].path, ".agents/hooks.json");
            let value: serde_json::Value = serde_json::from_str(&files[0].text).unwrap();
            assert_eq!(value.as_object().unwrap().len(), 1, "{value:#}");
            let group = &value["hushrun"];
            assert_eq!(
                group["SessionStart"],
                serde_json::json!([{
                    "type": "command",
                    "command": format!("{run} hook session-start --format antigravity || echo '{{}}'"),
                    "timeout": 60,
                }])
            );
            assert_eq!(
                group["Stop"],
                serde_json::json!([{
                    "type": "command",
                    "command": format!("{run} hook stop --format antigravity || echo '{{}}'"),
                    "timeout": 30,
                }])
            );
            // The recipe is what init writes for hushrun from PATH.
            if !npm {
                assert_eq!(
                    files[0].text,
                    include_str!("../../../../../recipes/agent-clouds/antigravity-hooks.json")
                );
            }
            // hushrun's own group is no sign the team uses Antigravity.
            std::fs::create_dir_all(root.join(".agents")).unwrap();
            std::fs::write(root.join(".agents/hooks.json"), &files[0].text).unwrap();
            assert!(clouds_in(root).is_empty());
            // Written, init has nothing more to add.
            assert!(cloud_files(root, &[Cloud::Antigravity], npm).is_empty());
        }
        // Beside a team's own group: that group stays, hushrun's is added, and it counts as a sign.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".agents")).unwrap();
        let mine =
            serde_json::json!({"lint": {"Stop": [{"type": "command", "command": "./lint.sh"}]}});
        std::fs::write(root.join(".agents/hooks.json"), mine.to_string()).unwrap();
        assert_eq!(clouds_in(root), [Cloud::Antigravity]);
        let files = cloud_files(root, &[Cloud::Antigravity], false);
        assert_eq!(files.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&files[0].text).unwrap();
        assert_eq!(value["lint"], mine["lint"]);
        assert_eq!(value["hushrun"], antigravity_group("hushrun"));
        std::fs::write(root.join(".agents/hooks.json"), &files[0].text).unwrap();
        assert!(cloud_files(root, &[Cloud::Antigravity], false).is_empty());
        // An edited hushrun group stays as it is.
        let edited =
            serde_json::json!({"hushrun": {"Stop": [{"type": "command", "command": "true"}]}});
        std::fs::write(root.join(".agents/hooks.json"), edited.to_string()).unwrap();
        assert!(cloud_files(root, &[Cloud::Antigravity], false).is_empty());
        // A file that doesn't parse, or isn't an object, stays as it is.
        for text in ["{not json", "[]"] {
            std::fs::write(root.join(".agents/hooks.json"), text).unwrap();
            assert!(cloud_files(root, &[Cloud::Antigravity], false).is_empty());
            assert!(clouds_in(root).is_empty());
        }
        assert_eq!(
            parse_clouds(&["antigravity".into()]).unwrap(),
            [Cloud::Antigravity]
        );
    }

    /// Cursor's files, written into `root` with `environment` as `.cursor/environment.json` (none
    /// when `None`), and what init plans for Cursor then.
    fn cursor_plan(environment: Option<&str>) -> (tempfile::TempDir, Vec<File>) {
        let dir = tempfile::tempdir().unwrap();
        if let Some(text) = environment {
            std::fs::create_dir_all(dir.path().join(".cursor")).unwrap();
            std::fs::write(dir.path().join(".cursor/environment.json"), text).unwrap();
        }
        let files = cloud_files(dir.path(), &[Cloud::Cursor], false);
        (dir, files)
    }

    /// `install` in the plan's `environment.json`, or `None` when the plan has no such file.
    fn planned_install(files: &[File]) -> Option<serde_json::Value> {
        let file = files
            .iter()
            .find(|f| f.path == ".cursor/environment.json")?;
        assert!(file.text.ends_with("}\n"), "{}", file.text);
        let value: serde_json::Value = serde_json::from_str(&file.text).unwrap();
        Some(value)
    }

    // covers: C-145
    #[test]
    fn cursors_install_runs_hushruns_script_after_the_command_already_there() {
        let (_dir, files) = cursor_plan(Some(
            r#"{"install": "pnpm install && ./custom_script.sh", "start": "sudo service docker start", "terminals": [{"name": "dev", "command": "pnpm dev"}]}"#,
        ));
        let value = planned_install(&files).unwrap();
        assert_eq!(
            value["install"],
            "pnpm install && ./custom_script.sh && sh .cursor/hushrun-install.sh"
        );
        assert_eq!(
            value["start"],
            "sudo service docker start; hushrun hook install -q || true"
        );
        assert_eq!(value["terminals"][0]["command"], "pnpm dev");
        let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            ["install", "start", "terminals"],
            "keys keep their order"
        );
        assert!(
            files[2]
                .change
                .contains("after the install command already there"),
            "{}",
            files[2].change
        );
        // With no file, the recipe's bytes.
        let (_dir, files) = cursor_plan(None);
        assert_eq!(
            files[2].text,
            include_str!("../../../../../recipes/agent-clouds/cursor-environment.json")
        );
        // A trailing `;` or newline isn't left before `&&`.
        let (_dir, files) = cursor_plan(Some("{\"install\": \"npm ci; \\n\"}"));
        assert_eq!(
            planned_install(&files).unwrap()["install"],
            "npm ci && sh .cursor/hushrun-install.sh"
        );
        // An empty install, or none, is the script alone.
        for text in [
            r#"{"install": "  "}"#,
            r#"{"build": {"dockerfile": "Dockerfile"}}"#,
        ] {
            let (_dir, files) = cursor_plan(Some(text));
            let value = planned_install(&files).unwrap();
            assert_eq!(value["install"], "sh .cursor/hushrun-install.sh", "{text}");
        }
        // Already there, however it starts the script: nothing to add to it.
        for install in [
            "pnpm install && sh .cursor/hushrun-install.sh",
            "bash .cursor/hushrun-install.sh",
        ] {
            let (_dir, files) = cursor_plan(Some(
                &serde_json::json!({ "install": install, "start": CURSOR_START }).to_string(),
            ));
            assert!(planned_install(&files).is_none(), "{install}");
            assert!(files.iter().any(|f| f.path == ".cursor/hushrun-install.sh"));
            let (_dir, files) =
                cursor_plan(Some(&serde_json::json!({ "install": install }).to_string()));
            assert_eq!(planned_install(&files).unwrap()["install"], install);
        }
        // Not a string, or not JSON: the file stays, and the script is still written.
        for text in [r#"{"install": ["pnpm install"]}"#, "{not json", "[]"] {
            let (_dir, files) = cursor_plan(Some(text));
            assert!(planned_install(&files).is_none(), "{text}");
            let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
            assert_eq!(
                paths,
                [".cursor/hooks.json", ".cursor/hushrun-install.sh"],
                "{text}"
            );
        }
    }

    // covers: C-145 (ADR 0187: `start` puts the pre-push hook in each agent's clone, after the
    // command already there, once)
    #[test]
    fn cursors_start_puts_the_pre_push_hook_in_each_agents_clone_once() {
        let start = |text: Option<&str>| {
            let (dir, files) = cursor_plan(text);
            (
                dir,
                planned_install(&files).map(|value| value["start"].clone()),
            )
        };
        // None there: the hook alone, as the recipe has it.
        assert_eq!(start(None).1.unwrap(), "hushrun hook install -q || true");
        assert_eq!(
            start(Some(r#"{"start": "  ;\n"}"#)).1.unwrap(),
            "hushrun hook install -q || true"
        );
        // After a command there, with `;`, so that one that fails keeps the hook in.
        assert_eq!(
            start(Some(r#"{"start": "sudo service docker start;"}"#))
                .1
                .unwrap(),
            "sudo service docker start; hushrun hook install -q || true"
        );
        // Written, init has nothing more to add, whichever runner.
        for npm in [false, true] {
            let (dir, _) = start(None);
            let files = cloud_files(dir.path(), &[Cloud::Cursor], npm);
            for file in &files {
                let path = dir.path().join(&file.path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, &file.text).unwrap();
            }
            assert!(cloud_files(dir.path(), &[Cloud::Cursor], npm).is_empty());
        }
        // One that installs the hook already, or isn't a string, stays.
        for text in [
            r#"{"install": "sh .cursor/hushrun-install.sh", "start": "npx hushrun hook install"}"#,
            r#"{"install": "sh .cursor/hushrun-install.sh", "start": ["x"]}"#,
        ] {
            assert_eq!(start(Some(text)).1, None, "{text}");
        }
    }

    // covers: C-145
    #[test]
    fn cursors_install_script_is_replaced_only_when_hushrun_wrote_it() {
        let current = cursor_install_script();
        assert_eq!(script_state(None, &[]), Script::Absent);
        assert_eq!(script_state(Some(current), &[]), Script::Current);
        assert_eq!(
            script_state(
                Some("#!/bin/sh\nhushrun build pull\n"),
                &["#!/bin/sh\nhushrun build pull\n"]
            ),
            Script::Older
        );
        assert_eq!(
            script_state(
                Some("#!/bin/sh\nmy own\n"),
                &["#!/bin/sh\nhushrun build pull\n"]
            ),
            Script::Edited
        );
        // A hand edit stays, and the rest of Cursor's files are still planned.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".cursor")).unwrap();
        let edited = format!("{current}echo mine\n");
        std::fs::write(dir.path().join(".cursor/hushrun-install.sh"), &edited).unwrap();
        let files = cloud_files(dir.path(), &[Cloud::Cursor], false);
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, [".cursor/hooks.json", ".cursor/environment.json"]);
        // Missing, it is written, and says what it does.
        let (_dir, files) = cursor_plan(None);
        assert_eq!(files[1].text, current);
        assert!(files[1].change.starts_with("Cursor's install script: pull"));
        // An older copy is replaced, and the plan says so.
        let older = script_file(Some("old"), &["old"]).unwrap();
        assert_eq!(older.text, current);
        assert!(older.change.contains("an older copy"), "{}", older.change);
        assert!(script_file(Some(current), &["old"]).is_none());
    }

    /// The install script, run by `sh` with `hushrun`, `id`, `sudo` and `curl` faked on `PATH`:
    /// what each was asked, a line each, and the script's exit code.
    #[cfg(unix)]
    fn run_install_script(
        uid: &str,
        sudo: bool,
        pull_fails: bool,
        lower: Option<&str>,
    ) -> (String, i32) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.path().join("log");
        let fake = |name: &str, body: &str| {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let pull = if pull_fails { "exit 1" } else { "exit 0" };
        fake(
            "hushrun",
            &format!(
                "echo \"hushrun $* token=$HUSHRUN_REGISTRY_TOKEN\" >> \"$LOG\"\n[ \"$1\" = build ] && {pull}\nexit 0"
            ),
        );
        fake("id", &format!("echo {uid}"));
        // What sudo runs is looked up on PATH, which holds only the fakes.
        fake("true", "exit 0");
        fake("curl", "echo \"curl $*\" >> \"$LOG\"; exit 1");
        if sudo {
            // Records what it was asked, then runs the command after its options.
            fake(
                "sudo",
                "echo \"sudo $*\" >> \"$LOG\"\nwhile [ \"${1#-}\" != \"$1\" ]; do shift; done\nexec \"$@\"",
            );
        }
        let script = dir.path().join("hushrun-install.sh");
        std::fs::write(&script, cursor_install_script()).unwrap();
        let mut command = std::process::Command::new("/bin/sh");
        command
            .arg(&script)
            .env_clear()
            // Only the fakes: a real sudo must never run here.
            .env("PATH", &bin)
            .env("LOG", &log)
            .env("HUSHRUN_REGISTRY_TOKEN", "pull-token");
        if let Some(lower) = lower {
            command.env("HUSHRUN_BUILD_LOWER", lower);
        }
        let status = command.status().unwrap();
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        (said, status.code().unwrap_or(-1))
    }

    // covers: C-145
    #[cfg(unix)]
    #[test]
    fn cursors_install_script_pulls_as_root_and_fetches_as_the_user() {
        // As root: no sudo.
        let (said, code) = run_install_script("0", true, false, None);
        assert_eq!(code, 0);
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "hushrun build pull token=pull-token",
                "hushrun fetch token=pull-token",
                "hushrun hook record cursor-build build-pull=0 fetch=0 token=pull-token"
            ],
            "{said}"
        );
        // As a user with sudo that needs no password: the pull through sudo, by its path, with
        // the token kept; fetch as the user.
        let (said, code) = run_install_script("1000", true, false, None);
        assert_eq!(code, 0);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines[0], "sudo -n true", "{said}");
        assert!(
            lines[1].starts_with(
                "sudo -n --preserve-env=HUSHRUN_REGISTRY_TOKEN,HUSHRUN_BACKEND,HUSHRUN_HOST /"
            ) && lines[1].ends_with("/bin/hushrun build pull"),
            "{said}"
        );
        assert_eq!(lines[2], "hushrun build pull token=pull-token", "{said}");
        assert_eq!(lines[3], "hushrun fetch token=pull-token", "{said}");
        assert!(lines[4].starts_with("hushrun hook record"), "{said}");
        assert_eq!(lines.len(), 5, "{said}");
        // A store someone named is theirs: no sudo for the pull.
        let (said, code) = run_install_script("1000", true, false, Some("/home/me/baked"));
        assert_eq!(code, 0);
        assert!(!said.contains("sudo -n --preserve-env"), "{said}");
        assert!(
            said.contains("hushrun build pull token=pull-token"),
            "{said}"
        );
        // A failed pull, and no sudo: fetch still runs, and the Build goes on.
        let (said, code) = run_install_script("1000", false, true, None);
        assert_eq!(code, 0);
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "hushrun build pull token=pull-token",
                "hushrun fetch token=pull-token",
                "hushrun hook record cursor-build build-pull=1 fetch=0 token=pull-token"
            ],
            "{said}"
        );
    }

    // covers: C-145, C-170
    #[cfg(unix)]
    #[test]
    fn cursors_install_script_records_what_each_step_did_last() {
        for (uid, sudo, fails, pulled) in [("0", false, false, 0), ("1000", true, true, 1)] {
            let (said, code) = run_install_script(uid, sudo, fails, None);
            assert_eq!(code, 0, "{said}");
            assert_eq!(
                said.lines().last(),
                Some(
                    format!(
                        "hushrun hook record cursor-build build-pull={pulled} fetch=0 token=pull-token"
                    )
                    .as_str()
                ),
                "{said}"
            );
        }
        // The script an earlier hushrun wrote, which doesn't record, is replaced by init.
        assert!(OLD_CURSOR_SCRIPTS.contains(&include_str!("old/cursor-hushrun-install-0.22.sh")));
        assert_eq!(
            script_state(
                Some(include_str!("old/cursor-hushrun-install-0.22.sh")),
                &OLD_CURSOR_SCRIPTS
            ),
            Script::Older
        );
    }

    /// Every hook and step the clouds' files hold, written through npx in an empty repository.
    fn written_through_npx() -> Vec<File> {
        let dir = tempfile::tempdir().unwrap();
        cloud_files(dir.path(), &Cloud::ALL, true)
    }

    // covers: C-145 (ADR 0168: one table says which release each command the clouds' files start
    // through npx needs, and it can't drift from the files)
    #[test]
    fn each_command_the_clouds_files_start_through_npx_has_a_release_in_the_table() {
        let this = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let files = written_through_npx();
        let prefix = format!("{} ", runner(true));
        let mut started = std::collections::BTreeSet::new();
        for file in &files {
            // Each file is one of its cloud's paths, where init and doctor look.
            assert!(
                Cloud::ALL
                    .iter()
                    .any(|c| c.paths().contains(&file.path.as_str())),
                "{}",
                file.path
            );
            for (at, _) in file.text.match_indices(&prefix) {
                let rest = &file.text[at + prefix.len()..];
                let row = NEEDS
                    .iter()
                    .filter(|need| rest.starts_with(need.starts))
                    .max_by_key(|need| need.starts.len())
                    .unwrap_or_else(|| panic!("{}: no row of NEEDS for {rest:.40}", file.path));
                started.insert(row.starts);
            }
        }
        for need in NEEDS {
            assert!(
                need.version() <= this,
                "{need:?} is newer than this hushrun"
            );
            assert!(started.contains(need.starts), "no file starts {need:?}");
        }
        // Each hosted platform of C-140's table is a cloud init knows.
        for platform in hushrun_ci::platforms::PLATFORMS
            .iter()
            .filter(|p| p.kind == Kind::Platform)
        {
            let cloud = Cloud::of_platform(platform.id)
                .unwrap_or_else(|| panic!("{}: no cloud", platform.id));
            assert!(
                hushrun_ci::platforms::credential(platform).is_some(),
                "{}",
                platform.id
            );
            assert!(!setup_step(cloud).contains("docs name"), "{}", platform.id);
        }
    }

    // covers: C-145 (ADR 0168)
    #[test]
    fn each_clouds_files_need_the_release_of_the_newest_command_they_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let need = |clouds: &[Cloud], planned: &[File]| {
            let found = needs(root, clouds, planned);
            newest(&found).map(|(path, need)| (path.clone(), need.starts, need.since))
        };
        let npx = |cloud: Cloud| cloud_files(root, &[cloud], true);
        assert_eq!(
            need(&[Cloud::ClaudeCode], &npx(Cloud::ClaudeCode)),
            Some((
                ".claude/settings.json".into(),
                "hook session-start",
                "0.22.0"
            ))
        );
        assert_eq!(
            need(&[Cloud::Cursor], &npx(Cloud::Cursor)),
            Some((".cursor/hooks.json".into(), "flush", "0.20.0"))
        );
        assert_eq!(
            need(&[Cloud::Copilot], &npx(Cloud::Copilot)),
            Some((
                ".github/workflows/copilot-setup-steps.yml".into(),
                "login --session",
                "0.20.0"
            ))
        );
        assert_eq!(
            need(&[Cloud::Antigravity], &npx(Cloud::Antigravity)),
            Some((
                ".agents/hooks.json".into(),
                "hook session-start --format antigravity",
                "0.22.0"
            ))
        );
        for cloud in [
            Cloud::Codex,
            Cloud::Jules,
            Cloud::Devin,
            Cloud::Devcontainer,
        ] {
            assert_eq!(need(&[cloud], &npx(cloud)), None, "{cloud:?}");
        }
        // From PATH, hushrun is whatever is installed: nothing pinned to check.
        let path = cloud_files(root, &Cloud::ALL, false);
        assert_eq!(need(&Cloud::ALL, &path), None);
        // A file the plan leaves as it is is read from the repository.
        let written = npx(Cloud::Antigravity);
        std::fs::create_dir_all(root.join(".agents")).unwrap();
        std::fs::write(root.join(".agents/hooks.json"), &written[0].text).unwrap();
        assert_eq!(
            need(&[Cloud::Antigravity], &[]).map(|(_, _, since)| since),
            Some("0.22.0")
        );
        // Only the clouds named.
        assert_eq!(need(&[Cloud::Cursor], &[]), None);
    }

    // covers: C-145 (ADR 0168: an older hushrun that runs a hook it lacks the command of, or none
    // installed, ends it cleanly: exit 0, and nothing on stdout, which the agent would read, or
    // `{}` for Antigravity's)
    #[cfg(unix)]
    #[test]
    fn a_hook_an_older_hushrun_runs_ends_cleanly() {
        use std::os::unix::fs::PermissionsExt as _;
        let mut hooks: Vec<(String, String)> = Vec::new();
        for file in written_through_npx() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&file.text) else {
                continue;
            };
            let mut stack = vec![&value];
            while let Some(value) = stack.pop() {
                match value {
                    serde_json::Value::Object(map) => {
                        for key in ["command", "bash"] {
                            if let Some(command) = map.get(key).and_then(|v| v.as_str()) {
                                hooks.push((file.path.clone(), command.to_string()));
                            }
                        }
                        stack.extend(map.values());
                    }
                    serde_json::Value::Array(items) => stack.extend(items),
                    _ => {}
                }
            }
        }
        assert_eq!(hooks.len(), 6, "{hooks:?}");
        // hushrun 0.15's answer to a command it lacks, as clap gives it; and npx with no hushrun.
        for (npx, says) in [
            (
                "echo \"error: unrecognized subcommand '$4'\" >&2; exit 2",
                "an older hushrun",
            ),
            (
                "echo 'npm error npx canceled due to missing packages' >&2; exit 1",
                "no hushrun",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let fake = dir.path().join("npx");
            std::fs::write(&fake, format!("#!/bin/sh\n{npx}\n")).unwrap();
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
            for (path, command) in &hooks {
                let out = std::process::Command::new("/bin/sh")
                    .args(["-c", command])
                    .env_clear()
                    .env("PATH", dir.path())
                    .env("CLAUDE_CODE_REMOTE", "true")
                    .output()
                    .unwrap();
                assert_eq!(out.status.code(), Some(0), "{says}: {path}: {command}");
                let stdout = String::from_utf8_lossy(&out.stdout);
                let expected = if path == ANTIGRAVITY_HOOKS {
                    "{}\n"
                } else {
                    ""
                };
                assert_eq!(stdout, expected, "{says}: {path}: {command}");
            }
        }
    }

    // covers: C-145, C-168
    #[test]
    fn an_earlier_inits_build_pull_becomes_session_start_and_the_rest_stays() {
        for npm in [true, false] {
            let run = runner(npm);
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            std::fs::create_dir_all(root.join(".claude")).unwrap();
            let old = format!("[ \"$CLAUDE_CODE_REMOTE\" != true ] || {run} build pull -q || true");
            let flush = format!("{run} flush -q || true");
            let settings = serde_json::json!({
                "permissions": {"allow": ["Bash(npm test)"]},
                "hooks": {
                    "SessionStart": [
                        {"matcher": "startup", "hooks": [{"type": "command", "command": "./scripts/setup.sh"}]},
                        {"hooks": [{"type": "command", "command": old}]},
                    ],
                    "Stop": [{"hooks": [{"type": "command", "command": flush}]}],
                },
            });
            std::fs::write(
                root.join(".claude/settings.json"),
                serde_json::to_string_pretty(&settings).unwrap(),
            )
            .unwrap();
            let files = cloud_files(root, &[Cloud::ClaudeCode], npm);
            assert_eq!(files.len(), 1);
            assert!(
                files[0].change.contains("an earlier init wrote"),
                "{}",
                files[0].change
            );
            let value: serde_json::Value = serde_json::from_str(&files[0].text).unwrap();
            let start = value["hooks"]["SessionStart"].as_array().unwrap();
            assert_eq!(start.len(), 2, "replaced, not added: {value:#}");
            assert_eq!(start[0]["matcher"], "startup");
            assert_eq!(start[0]["hooks"][0]["command"], "./scripts/setup.sh");
            assert_eq!(start[1]["hooks"][0]["command"], session_start(run));
            assert_eq!(start[1]["hooks"][0]["timeout"], 60);
            assert_eq!(value["hooks"]["Stop"].as_array().unwrap().len(), 1);
            assert_eq!(value["permissions"]["allow"][0], "Bash(npm test)");
            assert!(!files[0].text.contains("build pull"), "{}", files[0].text);
            // Written, init has nothing more to do.
            std::fs::write(root.join(".claude/settings.json"), &files[0].text).unwrap();
            assert!(cloud_files(root, &[Cloud::ClaudeCode], npm).is_empty());
        }
        // Beside the new hook already, the old one only goes.
        let mut value = serde_json::json!({"hooks": {"SessionStart": [
            {"hooks": [{"type": "command", "command": session_start("hushrun")}]},
            {"hooks": [
                {"type": "command", "command": "[ \"$CLAUDE_CODE_REMOTE\" != true ] || hushrun build pull -q || true"},
                {"type": "command", "command": "echo hi"},
            ]},
        ]}});
        let entry = serde_json::json!({"type": "command", "command": session_start("hushrun")});
        assert!(replace_old_pull(
            &mut value,
            &entry,
            &session_start("hushrun")
        ));
        assert_eq!(
            value["hooks"]["SessionStart"],
            serde_json::json!([
                {"hooks": [{"type": "command", "command": session_start("hushrun")}]},
                {"hooks": [{"type": "command", "command": "echo hi"}]},
            ])
        );
        assert!(!replace_old_pull(
            &mut value,
            &entry,
            &session_start("hushrun")
        ));
    }
}
