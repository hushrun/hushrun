//! \[ADR 0140\] Coding agents and the hosted platforms they run on (C-140): one table, read by
//! [`crate::detect`], which tells a hosted agent's sandbox from CI, and by the CLI's test of who
//! runs hushrun (C-23), so the two never disagree about which agent this is.
//!
//! Two kinds of row. A **platform** row is a vendor's hosted sandbox, whose marker only that
//! vendor's platform sets: it makes the run a sandbox beside `CI=true` and beside a named CI's own
//! variable, since a platform such as GitHub's Copilot cloud agent runs inside GitHub Actions. An
//! **agent** row is a coding agent that also runs on people's machines and in CI jobs: it makes a
//! run a sandbox beside bare `CI=true` only, as `HUSHRUN_AGENT` does (ADR 0046), and never beside
//! a named CI, where an agent's step in a job keeps ADR 0044's guards.

/// \[ADR 0140\] Names a platform row by its id, such as `copilot-cloud`, for a sandbox whose own
/// marker is missing or wrong: it is that platform's sandbox, with everything that follows.
pub const SANDBOX_VARIABLE: &str = "HUSHRUN_SANDBOX";

/// What a row's marker needs of a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// Set, to anything but nothing.
    Set(&'static str),
    /// Set to anything but nothing, `false` or `0`, in any case.
    Yes(&'static str),
    /// Set to exactly this value.
    Is(&'static str, &'static str),
    /// \[ADR 0186\] Each of these set, to anything but nothing: variables none of which alone is
    /// the platform's own, and which only its sandbox sets together.
    All(&'static [&'static str]),
}

impl Marker {
    /// The variables' names: one, or for [`Marker::All`] each.
    pub fn names(&'static self) -> &'static [&'static str] {
        match self {
            Marker::Set(name) | Marker::Yes(name) | Marker::Is(name, _) => {
                std::slice::from_ref(name)
            }
            Marker::All(names) => names,
        }
    }
}

/// Which kind of row it is (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A vendor's hosted sandbox: a sandbox beside any CI's variables.
    Platform,
    /// A coding agent that also runs on people's machines: a sandbox beside bare `CI=true` only.
    Agent,
}

/// How hushrun knows a row's marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// Seen in that platform's sandbox, with `scripts/agent-cloud-probe.sh`.
    Probed,
    /// The vendor's documentation names it.
    Documented,
    /// Reported by others, and neither seen nor documented: it may change or be wrong.
    Unconfirmed,
}

/// One coding agent or platform.
#[derive(Debug, PartialEq, Eq)]
pub struct Platform {
    /// A stable id, for `--format json` and the docs' pages: `claude-code-web`.
    pub id: &'static str,
    /// The platform's name, as lines say it: `Claude Code on the web`.
    pub name: &'static str,
    /// The coding agent it runs, as C-23 names it: `Claude Code`.
    pub agent: &'static str,
    pub kind: Kind,
    /// Any one of them, set, is the row. A platform row may have none, while none is known:
    /// `HUSHRUN_SANDBOX` alone names it.
    pub markers: &'static [Marker],
    pub evidence: Evidence,
    /// Where that platform lets a team allow hosts, for `hushrun doctor`; `None` where the
    /// sandbox's network isn't limited, or the row isn't a sandbox of its own.
    pub allowlist: Option<&'static str>,
}

impl Platform {
    /// Whether the environment `env` has this row's marker.
    pub fn matches(&self, env: &crate::Env) -> bool {
        let set = |name: &str| env.get(name).is_some_and(|v| !v.trim().is_empty());
        self.markers.iter().any(|marker| match *marker {
            Marker::Set(name) => set(name),
            Marker::Yes(name) => env.says_yes(name),
            Marker::Is(name, value) => env.get(name).map(str::trim) == Some(value),
            Marker::All(names) => names.iter().all(|name| set(name)),
        })
    }

    /// Its name as a possessive: `Claude Code on the web's`, and `Cursor cloud agents'` for a
    /// name that ends in "s".
    pub fn possessive(&self) -> String {
        match self.name.ends_with('s') {
            true => format!("{}'", self.name),
            false => format!("{}'s", self.name),
        }
    }
}

/// Every row, platforms first. Each is a coding agent: C-23 takes whoever runs under one for an
/// agent, so a person's own hosted machine, such as a codespace, has no row. The first that
/// matches is the one. A platform runs one of the agents below it (Claude Code on the web sets
/// `CLAUDECODE` too), and its row is the more exact.
pub const PLATFORMS: &[Platform] = &[
    // \[ADR 0186\] Google documents no variable for Antigravity's Remote Agents' environment. A
    // probe there found `JULES_SESSION_ID` and `ANTIGRAVITY_APP_DATA_DIR` set; neither alone is
    // the platform's own (a Jules sandbox has the first, Antigravity on a person's machine may
    // have the second), so the row needs both. A weak sign, such as its home directory, would
    // claim other machines (ADR 0140 turned `IS_SANDBOX` down for that). It comes before the
    // `antigravity` agent row, which its sandbox may set too.
    Platform {
        id: "antigravity-remote",
        name: "Antigravity Remote Agents",
        agent: "Antigravity",
        kind: Kind::Platform,
        markers: &[Marker::All(&[
            "JULES_SESSION_ID",
            "ANTIGRAVITY_APP_DATA_DIR",
        ])],
        evidence: Evidence::Probed,
        allowlist: Some("the Remote Agents environment's network settings, where it limits egress"),
    },
    Platform {
        id: "claude-code-web",
        name: "Claude Code on the web",
        agent: "Claude Code",
        kind: Kind::Platform,
        markers: &[Marker::Yes("CLAUDE_CODE_REMOTE")],
        evidence: Evidence::Probed,
        allowlist: Some(
            "the environment's network access: Custom, with the hosts added to the allowed domains",
        ),
    },
    Platform {
        id: "cursor-cloud",
        name: "Cursor cloud agents",
        agent: "Cursor",
        kind: Kind::Platform,
        markers: &[Marker::Set("CURSOR_AGENT_SOCKET")],
        evidence: Evidence::Documented,
        allowlist: Some("the cloud agent environment's network settings"),
    },
    Platform {
        id: "copilot-cloud",
        name: "GitHub Copilot cloud agent",
        agent: "GitHub Copilot",
        kind: Kind::Platform,
        markers: &[Marker::Set("COPILOT_AGENT_SESSION_ID")],
        evidence: Evidence::Unconfirmed,
        allowlist: Some(
            "the repository's Copilot settings: the coding agent's firewall allowlist (custom allowlist)",
        ),
    },
    Platform {
        id: "codex-cloud",
        name: "Codex cloud",
        agent: "Codex",
        kind: Kind::Platform,
        markers: &[Marker::Set("CODEX_PROXY_CERT")],
        evidence: Evidence::Unconfirmed,
        allowlist: Some(
            "the environment's internet access: On, with the hosts in the domain allowlist",
        ),
    },
    Platform {
        id: "claude-code",
        name: "Claude Code",
        agent: "Claude Code",
        kind: Kind::Agent,
        markers: &[Marker::Set("CLAUDECODE"), Marker::Set("CLAUDE_CODE")],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "codex",
        name: "Codex",
        agent: "Codex",
        kind: Kind::Agent,
        markers: &[
            Marker::Set("CODEX_SANDBOX"),
            Marker::Set("CODEX_CI"),
            Marker::Set("CODEX_THREAD_ID"),
        ],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "opencode",
        name: "OpenCode",
        agent: "OpenCode",
        kind: Kind::Agent,
        markers: &[Marker::Set("OPENCODE_CLIENT"), Marker::Is("OPENCODE", "1")],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "cursor",
        name: "Cursor",
        agent: "Cursor",
        kind: Kind::Agent,
        markers: &[
            Marker::Set("CURSOR_AGENT"),
            Marker::Is("CURSOR_EXTENSION_HOST_ROLE", "agent-exec"),
        ],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "gemini-cli",
        name: "Gemini CLI",
        agent: "Gemini CLI",
        kind: Kind::Agent,
        markers: &[Marker::Set("GEMINI_CLI")],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "augment",
        name: "Augment",
        agent: "Augment",
        kind: Kind::Agent,
        markers: &[Marker::Set("AUGMENT_AGENT")],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "antigravity",
        name: "Antigravity",
        agent: "Antigravity",
        kind: Kind::Agent,
        markers: &[Marker::Set("ANTIGRAVITY_AGENT")],
        evidence: Evidence::Documented,
        allowlist: None,
    },
    Platform {
        id: "copilot",
        name: "GitHub Copilot",
        agent: "GitHub Copilot",
        kind: Kind::Agent,
        markers: &[
            Marker::Set("COPILOT_MODEL"),
            Marker::Set("COPILOT_ALLOW_ALL"),
            Marker::Set("COPILOT_GITHUB_TOKEN"),
        ],
        evidence: Evidence::Documented,
        allowlist: None,
    },
];

/// The first row the environment matches, platforms first.
pub fn of(env: &crate::Env) -> Option<&'static Platform> {
    PLATFORMS.iter().find(|platform| platform.matches(env))
}

/// The hosted platform the environment says this is: a [`Kind::Platform`] row only.
pub fn hosted(env: &crate::Env) -> Option<&'static Platform> {
    PLATFORMS
        .iter()
        .filter(|platform| platform.kind == Kind::Platform)
        .find(|platform| platform.matches(env))
}

/// A row by its id.
pub fn by_id(id: &str) -> Option<&'static Platform> {
    PLATFORMS.iter().find(|platform| platform.id == id)
}

/// \[ADR 0141\] Where a hosted platform's sandbox gets its credential for hushrun, as a person sets
/// it up there: what a line that finds none says in its place (C-141), since an agent in a sandbox
/// can't sign in. `None` for an agent row. One phrase per platform, by id, kept beside the table
/// so that init's steps for each cloud can read the same words.
pub fn credential(platform: &Platform) -> Option<&'static str> {
    match platform.id {
        "antigravity-remote" => Some(
            "in Antigravity Remote Agents, a person sets HUSHRUN_AGENT in the project's secret store, to the string `hushrun token create` prints",
        ),
        // \[ADR 0141\] A Network secret first: the platform adds it to requests for that host
        // only, and nobody who uses the environment can read it, as they can its variables.
        "claude-code-web" => Some(
            "in Claude Code on the web, a person adds a Network secret for api.hushrun.com (Authorization, Bearer, the token hushrun token create --bearer prints) and sets HUSHRUN_AUTH=proxy and HUSHRUN_BACKEND; or, where everyone who uses the environment may read it, the variable HUSHRUN_AGENT",
        ),
        "cursor-cloud" => Some(
            "a Cursor cloud agent in a team needs no secret: hushrun swaps Cursor's ID token (CURSOR_AGENT_SOCKET) for a session once an owner or admin links the Cursor team on the dashboard's Agents page, for a repository the organization connected; a personal Cursor account has no team to link, so a person stores the string hushrun token create --agent cursor prints as the secret HUSHRUN_AGENT in the Cursor environment's settings",
        ),
        "copilot-cloud" => Some(
            "a Copilot cloud agent needs no secret: the job in .github/workflows/copilot-setup-steps.yml swaps its ID token for a session, for a repository the organization connected",
        ),
        "codex-cloud" => Some(
            "in Codex cloud, a person stores a bearer token from `hushrun token create --bearer` as the environment's secret HUSHRUN_BEARER, which its setup script swaps for a session",
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Env;

    // covers: C-140
    #[test]
    fn the_table_has_one_row_per_id_and_platforms_first() {
        let mut ids: Vec<&str> = PLATFORMS.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PLATFORMS.len(), "ids are unique");
        let first_agent = PLATFORMS
            .iter()
            .position(|p| p.kind == Kind::Agent)
            .unwrap();
        assert!(
            PLATFORMS[first_agent..]
                .iter()
                .all(|p| p.kind == Kind::Agent),
            "platforms come before agents"
        );
        assert!(
            PLATFORMS.iter().all(|p| !p.markers.is_empty()
                || (p.kind == Kind::Platform && p.evidence == Evidence::Unconfirmed)),
            "only an unconfirmed platform goes without a marker, named by HUSHRUN_SANDBOX"
        );
    }

    // covers: C-140, C-177
    #[test]
    fn antigravitys_remote_agents_are_known_by_both_their_variables() {
        let remote = by_id("antigravity-remote").unwrap();
        assert_eq!(remote.kind, Kind::Platform);
        assert_eq!(remote.agent, "Antigravity");
        assert_eq!(remote.evidence, Evidence::Probed);
        let both = Env::from_pairs([
            ("JULES_SESSION_ID", "s-1"),
            ("ANTIGRAVITY_APP_DATA_DIR", "/home/antigravity/.antigravity"),
        ]);
        assert_eq!(hosted(&both).map(|p| p.id), Some("antigravity-remote"));
        assert_eq!(of(&both).map(|p| p.id), Some("antigravity-remote"));
        // Either alone is someone else: a Jules sandbox, or Antigravity on a person's machine.
        for one in [
            Env::from_pairs([("JULES_SESSION_ID", "s-1")]),
            Env::from_pairs([("ANTIGRAVITY_APP_DATA_DIR", "/home/ana/.antigravity")]),
            Env::from_pairs([
                ("JULES_SESSION_ID", "s-1"),
                ("ANTIGRAVITY_APP_DATA_DIR", " "),
            ]),
        ] {
            assert_eq!(hosted(&one), None);
        }
        assert!(!remote.matches(&Env::from_pairs([("HOME", "/home/antigravity")])));
        let env = Env::from_pairs([("ANTIGRAVITY_AGENT", "1")]);
        assert_eq!(of(&env).map(|p| p.id), Some("antigravity"));
        assert_eq!(hosted(&env), None);
        assert_eq!(
            remote
                .markers
                .iter()
                .flat_map(|m| m.names())
                .copied()
                .collect::<Vec<_>>(),
            ["JULES_SESSION_ID", "ANTIGRAVITY_APP_DATA_DIR"]
        );
    }

    // covers: C-140
    #[test]
    fn a_platform_is_known_by_its_marker() {
        let env = Env::from_pairs([("CLAUDE_CODE_REMOTE", "true"), ("CLAUDECODE", "1")]);
        assert_eq!(of(&env).map(|p| p.id), Some("claude-code-web"));
        assert_eq!(hosted(&env).map(|p| p.id), Some("claude-code-web"));
        let env = Env::from_pairs([("CLAUDE_CODE_REMOTE", "false"), ("CLAUDECODE", "1")]);
        assert_eq!(of(&env).map(|p| p.id), Some("claude-code"));
        assert_eq!(hosted(&env), None);
        let env = Env::from_pairs([("CURSOR_AGENT_SOCKET", "/run/cursor.sock")]);
        assert_eq!(hosted(&env).map(|p| p.agent), Some("Cursor"));
        let env = Env::from_pairs([("COPILOT_AGENT_SESSION_ID", "abc")]);
        let copilot = hosted(&env).unwrap();
        assert_eq!(copilot.evidence, Evidence::Unconfirmed);
        let env = Env::from_pairs([("OPENCODE", "0")]);
        assert_eq!(of(&env), None);
        let env = Env::from_pairs([("CURSOR_TRACE_ID", "abc")]);
        assert_eq!(of(&env), None, "everyone's terminal in Cursor has it");
        assert_eq!(by_id("codex-cloud").map(|p| p.agent), Some("Codex"));
    }

    // covers: C-141
    #[test]
    fn each_platform_names_its_own_credential_and_never_a_sign_in() {
        for platform in PLATFORMS {
            match (platform.kind, credential(platform)) {
                (Kind::Platform, Some(how)) => assert!(
                    !how.contains("hushrun login") && !how.contains("HUSHRUN_TOKEN"),
                    "{}: {how}",
                    platform.id
                ),
                (Kind::Platform, None) => panic!("{}: no credential", platform.id),
                (Kind::Agent, how) => assert_eq!(how, None, "{}", platform.id),
            }
        }
        let cursor = by_id("cursor-cloud").unwrap();
        assert!(credential(cursor).unwrap().contains("Agents page"));
        // A personal account has no team: its token names none, so the link can't be made.
        assert!(
            credential(cursor)
                .unwrap()
                .contains("a personal Cursor account")
        );
        // The Network secret leads; the variable, which everyone on the environment reads, is
        // the fallback.
        let claude = credential(by_id("claude-code-web").unwrap()).unwrap();
        assert!(
            claude.starts_with(
                "in Claude Code on the web, a person adds a Network secret for api.hushrun.com"
            ),
            "{claude}"
        );
        assert!(claude.contains("HUSHRUN_AUTH=proxy"), "{claude}");
        assert!(
            claude.find("Network secret") < claude.find("HUSHRUN_AGENT"),
            "{claude}"
        );
    }

    // covers: C-140
    #[test]
    fn a_name_that_ends_in_s_takes_an_apostrophe_alone() {
        assert_eq!(
            by_id("cursor-cloud").unwrap().possessive(),
            "Cursor cloud agents'"
        );
        assert_eq!(
            by_id("antigravity-remote").unwrap().possessive(),
            "Antigravity Remote Agents'"
        );
        assert_eq!(
            by_id("claude-code-web").unwrap().possessive(),
            "Claude Code on the web's"
        );
    }
}
