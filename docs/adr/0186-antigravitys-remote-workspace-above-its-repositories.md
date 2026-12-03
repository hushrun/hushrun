# 0186. Antigravity's remote workspace, above its repositories

- **Status:** proposed; decisions 1 and 2 built, 3 and 4 still to come
- **Date:** 2026-12-03
- **Rules:** C-177 new; C-140 and C-23 changed (Antigravity's markers); C-168 and C-145 to change
  with decisions 3 and 4

## Context

ADR 0140 gave Antigravity's Remote Agents a row in the table of hosted platforms with no marker:
Google documents no variable for that environment, and a weak sign such as the home directory
would claim other machines. Only `HUSHRUN_SANDBOX=antigravity-remote`, which the setup recipe
exports, named it. A Remote Agent whose shell never read that line ran as a person's machine:
`hushrun doctor` said `local run (not CI)`, with no sandbox, credential or hosts line, and none of
the sandbox's defaults applied.

A probe in a Remote Agent's environment (2026-12-03) found two variables set: `JULES_SESSION_ID`
and `ANTIGRAVITY_APP_DATA_DIR`. Neither alone is the platform's own: a Jules sandbox has the
first, and Antigravity on a person's machine may set the second.

The same probe found the agent's shell and its workspace in `$HOME`, which is not a git work tree,
with each repository the project names cloned below it, as `~/<owner>/<repo>`. A command started
where the agent starts, `hushrun ready` say, answered only `no git repository at or above
/home/antigravity`, and the repository's `.agents/hooks.json` gave the agent nothing: Antigravity
reads hooks from the workspace's root, the user's global file and plugins, not from folders below.

## Decision

1. **Both variables are the marker.** A new kind of marker, `Marker::All`, matches when each of
   its variables is set to anything but nothing. The `antigravity-remote` row has
   `JULES_SESSION_ID` and `ANTIGRAVITY_APP_DATA_DIR` together, with `Evidence::Probed`. As any
   platform row's marker, it makes the run that platform's sandbox beside `CI=true` and a named
   CI, and names Antigravity as the agent (C-23). doctor's `sandbox` line says `as
   JULES_SESSION_ID and ANTIGRAVITY_APP_DATA_DIR say`. `HUSHRUN_SANDBOX` still names the row.
2. **Above the repositories, say which lie below.** Wherever a command finds no git repository at
   or above the folder it starts in, it looks one and two levels below for checkouts: a folder
   holding `.git`, which isn't looked into. It names at most 20, in name order, and gives this
   same command run in the first, with `cd` and with `-C`. It reads folder listings and whether
   `.git` is there, nothing else, and passes by hidden folders and links. It exits 2 as before.
   It never goes into a repository by itself, not even when exactly one lies below: which one an
   agent means is the agent's to say, and a command that picked one could act on the wrong
   repository without a word.
3. **Still to come: a session start per repository.** When the session-start hook's payload
   names a workspace that isn't a repository, collect the repositories below it that use hushrun
   and run the hook's steps for each within the one budget, one stamp each in the setup record,
   one block each in what the agent reads. Not built: it waits for probes of how long Antigravity
   lets a remote `SessionStart` hook run, and whether `$HOME` stays the workspace with one
   repository attached.
4. **Still to come: hooks at the workspace.** `hushrun hook install --agent-cloud antigravity
   --workspace "$HOME"` would merge the `hushrun` group into `$HOME/.agents/hooks.json`, written
   whole, or the user's global file if only that loads. Not built: which of the workspace's, the
   global and the repository's files a Remote Agent loads is still to be probed.

## Consequences

A Remote Agent is a sandbox with no setting: the credential lines, the hosts, the allowlist entry
and the setup record apply there without `HUSHRUN_SANDBOX`. The setup recipe still exports it, for
a setup script that may not see the platform's variables.

If Google renames either variable, the row stops matching and the sandbox reads as a person's
machine again, as it did before; `HUSHRUN_SANDBOX` still names it. The evidence is one probe, so
the row says `Probed`, not `Documented`.

An agent that starts in `$HOME` gets the command to run instead of a dead end. Until decisions 3
and 4 are built, the session-start hook may never run in a Remote Agent whose workspace is
`$HOME`, and the hint is what reaches the agent.

## Alternatives considered

- **`JULES_SESSION_ID` alone.** It is set in every Jules sandbox, which is not this platform.
- **`ANTIGRAVITY_APP_DATA_DIR` alone.** A person's Antigravity may set it, and a person's machine
  must never be taken for a hosted sandbox.
- **Go into the one repository below.** Decided against. A command that changes where it runs
  by itself surprises the person who reads its output, and a second repository attached later
  would change what the same command does.
- **Search deeper, or read each checkout's files** to pick the repositories that use hushrun.
  Two levels match how the platform clones (`~/<owner>/<repo>`), and reading only listings keeps
  the hint cheap in a large home folder.
