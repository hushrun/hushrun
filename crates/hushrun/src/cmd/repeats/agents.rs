//! The estimated half of `hushrun repeats` (C-211): the same checks run while the code was
//! written, on a laptop or in an agent's sandbox. GitHub never sees those runs, so this is an
//! estimate, from evidence in the commits that a coding agent wrote a pushed version: an agent's
//! co-author or footer line, an agent's bot as author, an agent's branch name.
//!
//! Low on purpose: an agent that leaves no trace is not detected, a version counts its checks
//! once at CI's time, and a check that ran in several jobs counts once, at its shortest.
//!
//! [`PATTERNS`] is built from observed data, not memory: each pattern has a real commit or pull
//! request in a public repository, found with GitHub's search API on 2026-12-16 (search/commits,
//! search/issues, and `git ls-remote` for the branch of an agent's pull request). A pattern with
//! no real example stays out.

// Until mod.rs's run calls it.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};

use super::model::{CommitInfo, Estimated, Execution};

/// What a pattern looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// An address of the agent, its bot's or its noreply: the author's, the committer's, or one in
    /// a trailer line (`Co-authored-by: Name <address>`, `Assisted-by: …`). Compared without
    /// case; GitHub's `ID+login@users.noreply.github.com` matches with or without its ID.
    Email(&'static str),
    /// Text a line of the message starts with, without case, leading symbols, `[` and `]`.
    Line(&'static str),
    /// The pushed version's branch starts with it.
    Branch(&'static str),
}

/// One piece of evidence that a coding agent wrote a commit or a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pattern {
    /// The agent's short name, as the output says it.
    pub agent: &'static str,
    pub signal: Signal,
}

const fn p(agent: &'static str, signal: Signal) -> Pattern {
    Pattern { agent, signal }
}

use Signal::{Branch, Email, Line};

/// Every pattern, each with a real example.
pub const PATTERNS: &[Pattern] = &[
    // Claude Code: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`, also `Claude Code`,
    // `Claude Sonnet …`, `Claude <…>`:
    // https://github.com/jan-ru/my-svelte-app/commit/22f23b4274d018217f8c21130614fd1a9b3cac59
    p("claude", Email("noreply@anthropic.com")),
    // `🤖 Generated with Claude Code`:
    // https://github.com/nuwave/lighthouse/commit/a31e6b6e8a6feed85fea6a2a8110740cedc843b5
    p("claude", Line("generated with claude code")),
    // Claude's GitHub app as author, `209825114+claude[bot]@users.noreply.github.com`:
    // https://github.com/mudeshi/rag-gist/commit/6b59ea07b689a239131c2e5a59a8890671baa6e3
    p("claude", Email("claude[bot]@users.noreply.github.com")),
    // `claude/issue-3313-20261216-2026`, the head of a pull request by claude[bot]:
    // https://github.com/freelensapp/freelens/pull/3388; `claude/zen-faraday-zbd1ba`:
    // https://github.com/pehlivan/pollangu/pull/57; and hushrun's own,
    // https://github.com/hushrun/hushrun/actions/runs/44142405494 (`claude/build-blocks-gitlab`).
    p("claude", Branch("claude/")),
    // Codex: `Co-authored-by: Codex <noreply@openai.com>`:
    // https://github.com/lastobelus/dopamine/commit/c7bcb6a2f92c472f77815860e0231dc7fe75cece
    p("codex", Email("noreply@openai.com")),
    // `Co-authored-by: Codex <codex@openai.com>`:
    // https://github.com/tmt-ninja/tmt/commit/cb12a2dd946eddc10ee34abe76c5653e46c23d22
    p("codex", Email("codex@openai.com")),
    // Codex's GitHub app as author, `199175422+chatgpt-codex-connector[bot]@…`:
    // https://github.com/LYH2263/gitpython-03-remote-fetch-push-handoff-epoch/commit/e4ad410ac3baf2046bd4043394e7cbb119045cc1
    p(
        "codex",
        Email("chatgpt-codex-connector[bot]@users.noreply.github.com"),
    ),
    // `codex/laufuhr-teilfuellung`: https://github.com/Funcry241/DepotSchlopf/pull/603
    p("codex", Branch("codex/")),
    // Copilot's coding agent as author (`copilot-swe-agent[bot]`,
    // `198982749+Copilot@users.noreply.github.com`):
    // https://github.com/Mryan2005/novel-manager/commit/a6fc1dfdf3befcf3f87fc81b76fb5d56128f739b;
    // as co-author: https://github.com/changelog-app/changelog/commit/9912dc3834981b2c905db727162e25e013335158;
    // `Co-authored-by: Copilot <223556219+Copilot@…>`:
    // https://github.com/RodrigoMSV94/personal-finance-management/commit/fff42655648978f2098a1e74c8f59ff302542fb9
    p("copilot", Email("copilot@users.noreply.github.com")),
    // `copilot/add-unit-tests-loyalty-service-again`, the head of a pull request by Copilot:
    // https://github.com/roshair-se/contoso-orders/pull/54
    p("copilot", Branch("copilot/")),
    // Cursor: `Co-authored-by: Cursor <cursoragent@cursor.com>`:
    // https://github.com/elastic/detection-rules/commit/24492df607b762a06cc9ef0d58e49521aded2ec5;
    // `Cursor Agent` as author:
    // https://github.com/AuraHQ-ai/aura/commit/e4293143c6dcc4c7bc24d6fcdb6c081b4188d167
    p("cursor", Email("cursoragent@cursor.com")),
    // `cursor/persian-writing-style-guidelines-5509`, the head of a pull request by cursor[bot]:
    // https://github.com/git-nexv/site-stock/pull/9
    p("cursor", Branch("cursor/")),
    // Devin: `158243242+devin-ai-integration[bot]@…` as author:
    // https://github.com/Huvinesh-Rajendran-12/culture-engine/commit/87932144689a4ecab83a88d91f13920634ea2cb6;
    // `Co-Authored-By: Devin AI <…>`:
    // https://github.com/lymanballif/studio-hub-public/commit/b4efc40312710bd9ac214a81216aaab42d52255e
    p(
        "devin",
        Email("devin-ai-integration[bot]@users.noreply.github.com"),
    ),
    // `devin/ticket-4f508718-strip-nul-eve-session`, the head of a pull request by Devin:
    // https://github.com/COG-GTM/otterchat/pull/178
    p("devin", Branch("devin/")),
    // Jules: `161369871+google-labs-jules[bot]@…` as author:
    // https://github.com/rvoidex7/r7crypto/commit/113f1001725ffcb38a401bd5a0a401223bf5432c
    p(
        "jules",
        Email("google-labs-jules[bot]@users.noreply.github.com"),
    ),
    // Gemini: `Co-Authored-By: Gemini <noreply@google.com>`:
    // https://github.com/stu2230085-maker/antigravity-chrome-bridge/commit/68393dc72fe0762c9591aa525ffb86fa6b160112
    p("gemini", Email("noreply@google.com")),
    // `Co-authored-by: Gemini <gemini-code-assist@google.com>`:
    // https://github.com/agoodkind/lmd/commit/81f7358a84a38d0b43d8b9d645a8ada6e503d28f
    p("gemini", Email("gemini-code-assist@google.com")),
    // Aider: `Co-authored-by: aider (o4-mini) <noreply@aider.chat>`:
    // https://github.com/marinade-finance/ds-sam/commit/d23447d8347afe25a457c4086f704d1da524057d
    p("aider", Email("noreply@aider.chat")),
    // OpenHands: `Co-authored-by: openhands <openhands@all-hands.dev>`:
    // https://github.com/NetLogo-Mobile/plweb2/commit/9dfdd970f0835b57810eab3dc9a071dba987320b;
    // as author (`openhands-agent`):
    // https://github.com/9501893704rahul/messageauto/commit/c2d45d78b45219fb471f292464878fb0a9bb3ae1
    p("openhands", Email("openhands@all-hands.dev")),
    // Amp: `Co-authored-by: Amp <amp@ampcode.com>`:
    // https://github.com/ardanlabs/kronk/commit/182ecb84023146dd74590f04d84e5910c676193c
    p("amp", Email("amp@ampcode.com")),
    // `Amp-Thread-ID: https://ampcode.com/threads/T-…`:
    // https://github.com/craftcms/docs/commit/f1f21e0f0f98e3a7774ca5c9fba1085658c8a4fa
    p("amp", Line("amp-thread-id: https://ampcode.com/threads/")),
    // Factory's Droid: `138933559+factory-droid[bot]@…` as author:
    // https://github.com/supraniti/gridsheet/commit/a6845be7d878ad54abb56b473d2584daaa88da9b
    p(
        "droid",
        Email("factory-droid[bot]@users.noreply.github.com"),
    ),
    // `droid/mcp-version-aware-names`, the head of a pull request by factory-droid[bot]:
    // https://github.com/Factory-AI/droid-action/pull/338
    p("droid", Branch("droid/")),
    // OpenCode: `Co-Authored-By: OpenCode <noreply@opencode.ai>`:
    // https://github.com/AdamStrojek/rust-agentai/commit/037fc3ed2bbc03249c049cddd67f55f25b4c20ae
    p("opencode", Email("noreply@opencode.ai")),
    // Crush: `Co-Authored-By: Crush <crush@charm.land>`:
    // https://github.com/PHPCraftdream/rush/commit/e3240a2209b9b2f99a6fb03283fac7ca8ebe861d;
    // `Assisted-by: GLM-5.1 via Crush <crush@charm.land>`:
    // https://github.com/guangda88/LingFlow/commit/9374c785f70482760253b4cab7715b9410cbc3e5
    p("crush", Email("crush@charm.land")),
    // Warp: `Co-Authored-By: Warp <agent@warp.dev>`:
    // https://github.com/warpdotdev/warp-factory-examples/commit/d7bb88cfebdc35f42f829f2068d299b915f6495b
    p("warp", Email("agent@warp.dev")),
    // `Co-Authored-By: Oz <oz-agent@warp.dev>`:
    // https://github.com/warpdotdev/warp-factory-examples/commit/203ff03125f004954aef927932c56b155789ec0b
    p("warp", Email("oz-agent@warp.dev")),
    // Junie: `Co-authored-by: Junie <junie@jetbrains.com>`:
    // https://github.com/average-67/lol-macro-scouting-draft-management-system/commit/9b9908e6bc879bb5286d5d2b85a4a79091eee62c
    p("junie", Email("junie@jetbrains.com")),
];

/// The agents whose evidence is in `commits` or `branch`, each once, sorted.
pub fn evidence(commits: &[CommitInfo], branch: Option<&str>) -> Vec<&'static str> {
    let mut agents: Vec<&'static str> = Vec::new();
    let mut found = |agent| {
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    };
    for c in commits {
        let emails = emails(c);
        let lines: Vec<String> = c.message.lines().map(normalize).collect();
        for pattern in PATTERNS {
            let hit = match pattern.signal {
                Email(address) => emails.iter().any(|e| same_address(e, address)),
                Line(start) => lines.iter().any(|l| l.starts_with(start)),
                Branch(_) => false,
            };
            if hit {
                found(pattern.agent);
            }
        }
    }
    if let Some(branch) = branch {
        for pattern in PATTERNS {
            if let Branch(prefix) = pattern.signal
                && branch.starts_with(prefix)
            {
                found(pattern.agent);
            }
        }
    }
    agents.sort_unstable();
    agents
}

/// A line of a message, for [`Signal::Line`]: from its first letter or digit (past an emoji such
/// as 🤖), lower case, markdown's brackets out.
fn normalize(line: &str) -> String {
    line.trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end()
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '[' | ']'))
        .collect()
}

/// The commit's author's and committer's addresses, and every address in a trailer line
/// (`Key: Name <address>`), lower case.
fn emails(c: &CommitInfo) -> Vec<String> {
    let mut out = vec![
        c.author_email.to_lowercase(),
        c.committer_email.to_lowercase(),
    ];
    for line in c.message.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.is_empty()
            || !key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            continue;
        }
        if let Some(address) = value
            .rsplit_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
        {
            out.push(address.trim().to_lowercase());
        }
    }
    out
}

/// `found` is `wanted`, or GitHub's `ID+wanted` form of a noreply address.
fn same_address(found: &str, wanted: &str) -> bool {
    found == wanted
        || found.split_once('+').is_some_and(|(id, rest)| {
            !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && rest == wanted
        })
}

/// A distinct tree that reached CI through `push` or `pull_request`, and what the estimate needs
/// of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushedVersion {
    pub tree: String,
    pub branch: Option<String>,
    /// The commit CI ran on, the first time it ran on this tree.
    pub head_sha: String,
    /// The commit of the version of the same branch that CI ran before this one, when there is
    /// one in the window: the commits between it and `head_sha` are this version's.
    pub previous_sha: Option<String>,
    /// The counted checks' CI step time for this version: each check once, at its shortest
    /// passing run on this tree.
    pub checks_ms: u64,
    /// The agents with evidence ([`evidence`]); empty when none. The caller fills it in, from the
    /// commits `previous_sha..head_sha` and `branch`.
    pub agents: Vec<&'static str>,
}

/// The pushed versions of the window, from the counted step executions, earliest first, their
/// `agents` empty. An execution of another event (`schedule`, `workflow_dispatch`, …) isn't a
/// pushed version.
pub fn pushed_versions(executions: &[Execution]) -> Vec<PushedVersion> {
    struct Seen<'a> {
        first: &'a Execution,
        /// Per check: its shortest passing time; else its shortest time that ran at all.
        checks: BTreeMap<&'a str, (Option<u64>, Option<u64>)>,
    }
    let mut trees: HashMap<&str, Seen> = HashMap::new();
    for e in executions {
        if !matches!(e.event.as_str(), "push" | "pull_request") || e.tree.is_empty() {
            continue;
        }
        let seen = trees.entry(e.tree.as_str()).or_insert(Seen {
            first: e,
            checks: BTreeMap::new(),
        });
        if (e.started, e.run_id) < (seen.first.started, seen.first.run_id) {
            seen.first = e;
        }
        let (passed, ran) = seen.checks.entry(e.identity.check.as_str()).or_default();
        let shortest = |old: &mut Option<u64>| *old = Some(old.map_or(e.ms, |o| o.min(e.ms)));
        if e.conclusion == "success" {
            shortest(passed);
        } else if e.ms > 0 {
            shortest(ran);
        }
    }
    let mut versions: Vec<(&Execution, u64)> = trees
        .into_values()
        .map(|s| {
            let ms = s.checks.values().map(|(p, r)| p.or(*r).unwrap_or(0)).sum();
            (s.first, ms)
        })
        .collect();
    versions.sort_by_key(|(e, _)| (e.started, e.run_id, e.tree.clone()));
    let mut last_on_branch: HashMap<Option<&str>, &str> = HashMap::new();
    versions
        .into_iter()
        .map(|(e, checks_ms)| {
            let branch = e.branch.as_deref();
            let previous_sha = last_on_branch
                .insert(branch, e.head_sha.as_str())
                .filter(|_| branch.is_some())
                .map(str::to_string);
            PushedVersion {
                tree: e.tree.clone(),
                branch: e.branch.clone(),
                head_sha: e.head_sha.clone(),
                previous_sha,
                checks_ms,
                agents: Vec::new(),
            }
        })
        .collect()
}

/// The estimate from the pushed versions, their `agents` filled in.
pub fn estimate(versions: &[PushedVersion]) -> Estimated {
    let mut by_agent: BTreeMap<&str, u64> = BTreeMap::new();
    let mut agent_versions = 0;
    let mut agent_ms = 0;
    for v in versions {
        if v.agents.is_empty() {
            continue;
        }
        agent_versions += 1;
        agent_ms += v.checks_ms;
        for agent in &v.agents {
            *by_agent.entry(agent).or_default() += 1;
        }
    }
    let mut by_agent: Vec<(String, u64)> = by_agent
        .into_iter()
        .map(|(a, n)| (a.to_string(), n))
        .collect();
    // The most versions first; by name when equal.
    by_agent.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Estimated {
        pushed_versions: versions.len() as u64,
        agent_versions,
        by_agent,
        agent_ms,
        every_version_ms: versions.iter().map(|v| v.checks_ms).sum(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::repeats::model::{Identity, RunnerClass};
    use hushrun_core::time::Time;

    fn commit(author: &str, author_email: &str, message: &str) -> CommitInfo {
        CommitInfo {
            sha: "a".repeat(40),
            author_name: author.into(),
            author_email: author_email.into(),
            committer_name: author.into(),
            committer_email: author_email.into(),
            message: message.into(),
        }
    }

    fn person(message: &str) -> CommitInfo {
        commit("Someone", "someone@example.com", message)
    }

    // covers: C-211
    #[test]
    fn every_pattern_finds_its_agent_in_its_real_example() {
        // One case per pattern, in the table's order, from its example (people's addresses
        // replaced).
        let cases: &[(&str, CommitInfo, Option<&str>)] = &[
            (
                "claude",
                person("Fix\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"),
                None,
            ),
            (
                "claude",
                person("Fix\n\n🤖 Generated with Claude Code\n"),
                None,
            ),
            (
                "claude",
                commit(
                    "claude[bot]",
                    "209825114+claude[bot]@users.noreply.github.com",
                    "Fix",
                ),
                None,
            ),
            (
                "claude",
                person("Fix"),
                Some("claude/issue-3313-20261216-2026"),
            ),
            (
                "codex",
                person("Fix\n\nCo-authored-by: Codex <noreply@openai.com>"),
                None,
            ),
            (
                "codex",
                person("Fix\n\nCo-authored-by: Codex <codex@openai.com>"),
                None,
            ),
            (
                "codex",
                commit(
                    "chatgpt-codex-connector[bot]",
                    "199175422+chatgpt-codex-connector[bot]@users.noreply.github.com",
                    "Fix",
                ),
                None,
            ),
            ("codex", person("Fix"), Some("codex/laufuhr-teilfuellung")),
            (
                "copilot",
                commit(
                    "copilot-swe-agent[bot]",
                    "198982749+Copilot@users.noreply.github.com",
                    "Initial plan",
                ),
                None,
            ),
            (
                "copilot",
                person("Fix"),
                Some("copilot/add-unit-tests-loyalty-service-again"),
            ),
            (
                "cursor",
                person("Fix\n\nCo-authored-by: Cursor <cursoragent@cursor.com>"),
                None,
            ),
            (
                "cursor",
                person("Fix"),
                Some("cursor/persian-writing-style-guidelines-5509"),
            ),
            (
                "devin",
                commit(
                    "Devin AI",
                    "158243242+devin-ai-integration[bot]@users.noreply.github.com",
                    "Fix",
                ),
                None,
            ),
            (
                "devin",
                person("Fix"),
                Some("devin/ticket-4f508718-strip-nul-eve-session"),
            ),
            (
                "jules",
                commit(
                    "google-labs-jules[bot]",
                    "161369871+google-labs-jules[bot]@users.noreply.github.com",
                    "Fix",
                ),
                None,
            ),
            (
                "gemini",
                person("Fix\n\nCo-Authored-By: Gemini <noreply@google.com>"),
                None,
            ),
            (
                "gemini",
                person("Fix\n\nCo-authored-by: Gemini <gemini-code-assist@google.com>"),
                None,
            ),
            (
                "aider",
                person("feat: x\n\nCo-authored-by: aider (o4-mini) <noreply@aider.chat>"),
                None,
            ),
            (
                "openhands",
                person("Fix\n\nCo-authored-by: openhands <openhands@all-hands.dev>"),
                None,
            ),
            (
                "amp",
                person("Fix\n\nCo-authored-by: Amp <amp@ampcode.com>"),
                None,
            ),
            (
                "amp",
                person(
                    "Fix\n\nAmp-Thread-ID: https://ampcode.com/threads/T-e3d2b06c-fa2a-45ca-a1b6-689ee2a1489e",
                ),
                None,
            ),
            (
                "droid",
                commit(
                    "factory-droid[bot]",
                    "138933559+factory-droid[bot]@users.noreply.github.com",
                    "Fix",
                ),
                None,
            ),
            (
                "droid",
                person("Fix"),
                Some("droid/mcp-version-aware-names"),
            ),
            (
                "opencode",
                person("Fix\n\nCo-Authored-By: OpenCode <noreply@opencode.ai>"),
                None,
            ),
            (
                "crush",
                person("Fix\n\nAssisted-by: GLM-5.1 via Crush <crush@charm.land>"),
                None,
            ),
            (
                "warp",
                person("Fix\n\nCo-Authored-By: Warp <agent@warp.dev>"),
                None,
            ),
            (
                "warp",
                person("Fix\n\nCo-Authored-By: Oz <oz-agent@warp.dev>"),
                None,
            ),
            (
                "junie",
                person("Fix\n\nCo-authored-by: Junie <junie@jetbrains.com>"),
                None,
            ),
        ];
        assert_eq!(cases.len(), PATTERNS.len(), "a case per pattern");
        for ((agent, c, branch), pattern) in cases.iter().zip(PATTERNS) {
            assert_eq!(*agent, pattern.agent, "{pattern:?}");
            assert_eq!(
                evidence(std::slice::from_ref(c), *branch),
                [*agent],
                "{pattern:?}"
            );
        }
    }

    // covers: C-211
    #[test]
    fn people_and_look_alikes_are_not_agents() {
        let c = [
            person(
                "Fix the Claude Code integration\n\nCo-authored-by: Someone <someone@example.com>",
            ),
            person("Mention noreply@anthropic.com in the docs"),
            person("Not a trailer <noreply@anthropic.com> in prose"),
            commit(
                "Someone",
                "12+someone-copilot@users.noreply.github.com",
                "Fix",
            ),
            commit("Someone", "x+copilot@users.noreply.github.com", "Fix"),
            person("Co-authored-by: Someone <hongyi@warp.dev>"),
        ];
        assert_eq!(evidence(&c, Some("main")), Vec::<&str>::new());
        assert_eq!(
            evidence(&[], Some("feature/claude-support")),
            Vec::<&str>::new()
        );
        assert_eq!(evidence(&[], None), Vec::<&str>::new());
    }

    // covers: C-211
    #[test]
    fn evidence_is_case_blind_and_lists_each_agent_once() {
        let c = [
            person("A\n\nco-authored-by: Claude <NoReply@Anthropic.com>"),
            person(
                "B\n\nCo-Authored-By: Claude Code <noreply@anthropic.com>\nCo-authored-by: Cursor <cursoragent@cursor.com>",
            ),
            person("C\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"),
        ];
        assert_eq!(evidence(&c, Some("claude/x")), ["claude", "cursor"]);
    }

    fn minute(m: i64) -> Time {
        Time::from_millis(1_790_000_000_000 + m * 60_000).unwrap()
    }

    fn exec(
        tree: &str,
        branch: &str,
        event: &str,
        check: &str,
        start: i64,
        ms: u64,
        conclusion: &str,
    ) -> Execution {
        Execution {
            identity: Identity {
                workflow: "ci.yml".into(),
                job_key: "test".into(),
                matrix: String::new(),
                check: check.into(),
                scope_key: tree.into(),
            },
            run_id: start as u64,
            run_attempt: 1,
            job_id: start as u64,
            job_name: "test".into(),
            event: event.into(),
            head_sha: format!("sha-{tree}"),
            tree: tree.into(),
            branch: Some(branch.into()),
            started: minute(start),
            completed: minute(start + 1),
            conclusion: conclusion.into(),
            runner: RunnerClass::Linux,
            ms,
        }
    }

    // covers: C-211
    #[test]
    fn a_pushed_version_counts_each_check_once_at_its_shortest_pass() {
        let es = [
            // Tree t1 on feature: test in two jobs (5 and 8 min), lint failed then passed.
            exec(
                "t1",
                "feature",
                "pull_request",
                "test",
                0,
                5 * 60_000,
                "success",
            ),
            exec(
                "t1",
                "feature",
                "pull_request",
                "test",
                0,
                8 * 60_000,
                "success",
            ),
            exec(
                "t1",
                "feature",
                "pull_request",
                "lint",
                0,
                2 * 60_000,
                "failure",
            ),
            exec("t1", "feature", "push", "lint", 3, 60_000, "success"),
            // Tree t2, later on feature: only failed.
            exec("t2", "feature", "push", "test", 10, 4 * 60_000, "failure"),
            // Tree t3 on main; t4 from a schedule: not pushed.
            exec("t3", "main", "push", "test", 20, 6 * 60_000, "success"),
            exec("t4", "main", "schedule", "test", 30, 6 * 60_000, "success"),
        ];
        let vs = pushed_versions(&es);
        let got: Vec<_> = vs
            .iter()
            .map(|v| {
                (
                    v.tree.as_str(),
                    v.previous_sha.as_deref(),
                    v.checks_ms / 60_000,
                )
            })
            .collect();
        assert_eq!(
            got,
            [("t1", None, 6), ("t2", Some("sha-t1"), 4), ("t3", None, 6)]
        );
        assert_eq!(vs[0].head_sha, "sha-t1");
        assert_eq!(vs[0].branch.as_deref(), Some("feature"));
    }

    // covers: C-211
    #[test]
    fn the_estimate_sums_agent_written_versions_apart_from_all() {
        let version = |ms: u64, agents: Vec<&'static str>| PushedVersion {
            tree: "t".into(),
            branch: None,
            head_sha: "s".into(),
            previous_sha: None,
            checks_ms: ms,
            agents,
        };
        let vs = [
            version(10, vec!["claude"]),
            version(20, vec!["claude", "cursor"]),
            version(40, vec![]),
            version(80, vec!["copilot"]),
        ];
        let e = estimate(&vs);
        assert_eq!(e.pushed_versions, 4);
        assert_eq!(e.agent_versions, 3);
        assert_eq!(e.agent_ms, 110);
        assert_eq!(e.every_version_ms, 150);
        assert_eq!(
            e.by_agent,
            [
                ("claude".to_string(), 2),
                ("copilot".to_string(), 1),
                ("cursor".to_string(), 1)
            ]
        );
        assert_eq!(estimate(&[]), Estimated::default());
    }
}
