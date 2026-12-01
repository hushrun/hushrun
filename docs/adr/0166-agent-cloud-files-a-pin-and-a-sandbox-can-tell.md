# 0166. What the agent clouds' files need of a pinned hushrun, and what init says in a hosted sandbox

- **Status:** proposed; built
- **Date:** 2026-11-30
- **Rules:** C-145, C-15 and C-24 changed; relies on C-140
- **Amends:** [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md) (init writes a cloud's
  files only for `--agent-clouds`, which stays)

## Context

Preparing a benchmark of hushrun 0.22.0 in hosted agent sandboxes (Claude Code on the web, Cursor's
cloud agents, Antigravity's Remote Agents) found two gaps in `hushrun init --agent-clouds`:

1. **A pin too old for the files** (G5). The hooks init writes start hushrun as
   `npx --no-install hushrun …` when package.json holds it, so in a sandbox they run the
   repository's own hushrun, not the one that ran init. A repository pinning `"hushrun": "^0.15.0"`
   (the real case) gets hooks from a newer global hushrun that run `hook session-start` (0.20.0),
   pull the package store from it (0.22.0) or answer in Antigravity's format (0.22.0), none of
   which 0.15 has. Each hook ends `|| true`, so nothing fails and nothing is said either: the
   session starts cold, and no one knows why.
2. **An agent asked to "set hushrun up" may not find `--agent-clouds`** (G13). ADR 0142 writes a
   cloud's files only for the clouds the flag names: a repository's own `.claude/settings.json` is
   no sign the team wants hooks, and a terminal prompt broke scripted answers. Only a person at a
   terminal was told how to name them. An agent runs init with `--yes` and no terminal, so it was
   told nothing, and the skill's "Setting hushrun up" didn't name the flag. The steps that make a
   hosted platform's sandbox work (allowed hosts, the credential, the setup script) are in the
   platform's settings, which the agent can't change, and init said nothing of them.

## Decision

1. **One table of what each command needs.** `NEEDS` in `cmd/setup/agents.rs` gives, for each
   command the clouds' files start through npx, the first release that does what they start it
   for; a command can have a row per thing it does (`hook session-start` warms from 0.20.0 and
   pulls the package store from 0.22.0). A file needs its newest row. A test fails when a file init
   writes starts a command through npx that the table lacks, or when a row is newer than this
   hushrun or started by no file, so the table can't drift from the files.
2. **One verdict on the pin.** `Pin::verdict` (`cmd/setup/pin.rs`) decides whether what
   package.json installs has a need: the version the first lockfile resolves the package to at the
   root (pnpm's root importer, Yarn's, Bun's text lockfile, npm's shrinkwrap and lockfile), else
   the floor of a one-comparator range, else unknown. Lockfiles are read as text where a YAML parser
   would refuse one past its limits.
3. **init raises it the way it adds hushrun.** With clouds named, a pin older than their files
   need is raised in place to the range init adds hushrun at (`^<this version>`), as a line under
   package.json saying what the file starts, the release that has it and what the lockfile holds,
   then installed with the package manager so the lockfile follows: shown with `--dry-run` (the
   JSON plan's package.json diff), applied with `--yes`, in a repository set up already too. A
   range it can't raise or read is a line to change by hand. Without clouds named, nothing is
   checked: the decision is about the files `--agent-clouds` writes.
4. **`hushrun doctor` asks the same table and verdict** for the hooks in the repository, any
   cloud's, so the two can't disagree: `agent clouds`, `ok` or a warning with the command that
   raises it.
5. **An older hushrun ends a hook cleanly**, as it already did: each hook ends `|| true` (or
   `|| echo '{}'`), so a hushrun that lacks the command, or none, gives exit 0 and nothing on stdout
   (the agent reads a hook's stdout). A test runs the written hooks against such a hushrun. The hook
   commands stay as they are: a changed command would be a second hook beside the old one in every
   repository an earlier init set up, and the plan and doctor now say what the hook can't.
6. **In a hosted platform's sandbox, init's plan says so**, for any run, terminal or not, text or
   JSON: which platform, the command that adds its cloud's files unless `--agent-clouds` names it
   (with `--local`, `--org` and `--yes` as the run had them), and the three steps only a person can
   do in that platform's settings: the allowed hosts (C-140's allowlist line, the same doctor
   prints), the credential and the setup script. The JSON plan has them as `agentCloud`, present
   only there so every other plan stays byte for byte as it was. Nothing is asked and no file is
   written for it: ADR 0142's decision stands.
7. **The skill and the guide say it.** "Setting hushrun up" names `--agent-clouds` and says the
   platform's settings are the person's (skill revision 5); the guide names each word the flag
   takes and the plan's `agentCloud`.

## Consequences

- A repository pinned too old gets the raise the first time someone runs
  `init --agent-clouds …`, and `doctor` names it for one set up before. A raise rewrites the
  lockfile through the package manager, which needs the registry.
- In a monorepo whose root's package.json doesn't hold hushrun (only a member's), the hooks run
  hushrun from `PATH` (C-145), so nothing is checked.
- The person's steps are hushrun's text for each platform, kept beside the platforms' pages; a
  platform that changes its settings needs that text changed too.
- The lockfile readers are small and text based: a lockfile format they don't know reads as no
  lockfile, and the range decides.

## Alternatives considered

- **Detect the sandbox's cloud and write its files.** That is ADR 0142's prompt again in another
  form: running in Claude Code on the web says nothing of what the team wants committed.
- **Make the hook tell the agent that hushrun is too old** (`|| echo "…"`). A changed command is a
  second hook in every repository set up before, and in Claude Code's `SessionStart` the line would
  reach the agent on every session where hushrun is merely absent.
- **A minimum version in hushrun.yaml.** Another place for the same fact; the files themselves say
  what they start.
