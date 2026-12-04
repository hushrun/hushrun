# 0187. Claude Code on the web's setup script, and Cursor's start

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-178 new; C-170, C-145 and C-140 changed; C-168 read

## Context

Claude Code on the web runs an environment's Setup script once, as root, with the repository
cloned, and every session of the environment starts from the disk it leaves: a probe's second
session was another machine that still held what setup wrote. Setup reaches hushrun's registry and
API, but sees none of the environment's variables, and the Network secrets that add a credential
to requests don't apply to it. hushrun's page said only that setup can't pull, so each session's
session-start hook (C-168) pulled the baked store and the package store from nothing, within its
45 s, after the setup script's install had already run without the package store.

For a public repository, nothing stops setup from pulling: the stores need no credential. For a
private one, setup can't, and that is the platform's limit, not hushrun's.

How the session-start hook pulls after such a setup, as `build pull` and `packages pull` read it
(B-240, K-15): each asks the registry which store the tag names now, a manifest and its label,
and downloads nothing when the destination holds that store already (the same manifest, and a check
of its names). When CI published a newer store since the disk was made, the pull downloads the new
image whole into a folder beside the store and swaps it in: nothing the disk holds is reused.

Cursor's cloud agents make the folder `core.hooksPath` names when an agent starts, so a pre-push
hook installed while the environment's Build ran isn't there, and the hook that holds an agent's
push appears only with the agent's first `hushrun run` or `hushrun ready`.

## Decision

1. **A setup recipe.** `recipes/agent-clouds/claude-code-setup.sh`, about fifteen lines, which a
   person pastes into the environment's Setup script: install hushrun with the release installer
   when it is missing, `hushrun build pull`, `hushrun packages pull`, the install through
   `hushrun packages exec --`, `hushrun fetch`, and `hushrun hook record claude-setup …`; it
   always exits 0 and holds no token. A public repository's stores are on the disk from a
   session's first second, and its install reads the package store. A private repository's come
   with the session-start hook, as before.
2. **Its record.** The setup record (C-170) gets a fifth writer, `claude-setup`. Doctor in Claude
   Code on the web expects `claude-setup` and `session-start`, in that order. The setup's run is
   the disk sessions start from, so its age and its commit, which doctor says relative to when it
   reads them, are what that disk is, not a fault: a run current, or stale only for another commit
   or its age, says that the sessions start from what it left and the hook brings each what is
   newer, and isn't a warning for it. Another repository, or a date after now, is stale as for any
   setup. Which setups are disks is one method, `By::snapshot`.
3. **init points at it.** `hushrun init --agent-clouds claude-code` says on stderr that the Setup
   script is in the environment's settings and gives the recipe's URL, as it does for
   Antigravity's; in Claude Code on the web's sandbox, the plan's `Setup script:` line names it.
4. **Cursor's start.** `init --agent-clouds cursor` adds `"start": "hushrun hook install -q ||
   true"` to `.cursor/environment.json`, after a `start` already there with `;`, once. `hook
   install` makes the hooks folder when it is missing, and `|| true` leaves a start whose hushrun
   is missing or fails as it was. It runs from `PATH`, where the install script puts hushrun, for
   either runner, so the file is the same with or without npm.

## Consequences

- A public repository's sessions in Claude Code on the web start warm, and the hook's pulls are a
  manifest each. A private repository's are as before, and the docs say why.
- When the registry has a newer store than the disk, the hook downloads it whole. Pulling only
  what changed would need the store published in parts a pull can tell apart (layers keyed by
  their content, which the store's file records), and the pull to keep the parts the disk has;
  that is not built here.
- Not known yet, and to check in a real environment: whether the agent's shell has the same
  `HOME` as setup (`/root`), which decides whether doctor finds setup's record; and, for Cursor,
  whether `start` runs before or after Cursor makes the hooks folder and sets `core.hooksPath`.
  A `start` that runs first installs into `.git/hooks`, which Cursor's folder then hides, and the
  agent's first hushrun command installs it again, as before.
