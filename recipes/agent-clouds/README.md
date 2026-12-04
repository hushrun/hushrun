# Agent clouds

What to put in each hosted agent platform so a session skips what this exact code already passed
(ADR 0140 to 0143). Replace `acme` with your organization and `shop` with the repository's name.
`hushrun init --agent-clouds <list>` writes the hooks, Cursor's install script and Copilot's setup
steps for you. Run in one of these platforms' sandboxes, init's plan names it, prints the command
that adds its files, and lists what only a person can do in its settings: the hosts to allow, the
credential and the setup script. Where package.json pins hushrun, the hooks run that one through
`npx`: init raises a pin older than the files need (`hook session-start` needs 0.20.0, its package
store pull and Antigravity's hooks 0.22.0), and `hushrun doctor` says when it is.

| File | Platform | What it does |
|---|---|---|
| `claude-code-setup.sh` | Claude Code on the web | The environment's Setup script, pasted in its settings: installs hushrun if it is missing, pulls the baked store and the package store into the disk the environment's sessions start from, runs the install command through `hushrun packages exec`, fetches the newest results and records what it did for `hushrun doctor`; holds no token; always exits 0 |
| `claude-code-settings.json` | Claude Code on the web | `.claude/settings.json`: when a cloud session starts, `hushrun hook session-start` pulls the baked store and the package store and fetches the newest results (its setup script has no secrets), then tells Claude what this code already passed; when a session stops, sends waiting results |
| `cursor.Dockerfile` | Cursor cloud agents | `.cursor/Dockerfile`: the hushrun binary; the baked store is pulled by the Build, not kept in a layer |
| `cursor-hooks.json` | Cursor cloud agents | `.cursor/hooks.json`: sends waiting results when an agent stops |
| `cursor-hushrun-install.sh` | Cursor cloud agents | `.cursor/hushrun-install.sh`: while Cursor builds the environment, installs hushrun if it is missing, pulls the baked store into `/hushrun`, fetches the newest results and records what it did for `hushrun doctor`; always exits 0 |
| `cursor-environment.json` | Cursor cloud agents | `.cursor/environment.json`: `install` runs that script, after the install command already there; `start` puts the pre-push hook in each agent's clone as it starts, after the start command already there |
| `copilot-setup-steps.yml` | GitHub Copilot cloud agent | `.github/workflows/copilot-setup-steps.yml`: a session from the job's ID token, and the baked store |
| `copilot-hooks.json` | GitHub Copilot cloud agent | `.github/hooks/hushrun.json`: sends waiting results when the session ends |
| `antigravity-hooks.json` | Google Antigravity Remote Agents | `.agents/hooks.json`: a `hushrun` group beside your own; when a conversation starts, `hushrun hook session-start --format antigravity` warms it and tells the agent what this code already passed; when the agent is idle, `hushrun hook stop` sends waiting results. Each prints `{}` when hushrun can't start, with `\|\|`, which a Windows shell without it doesn't run |
| `codex-setup.sh` | Codex cloud | The environment's setup script: a session, results and compiled code fetched while there is a network |
| `jules-setup.sh` | Jules | The repository's setup script |
| `devin-setup.sh` | Devin | The machine's setup, before it is saved |
| `antigravity-env-setup.sh` | Google Antigravity Remote Agents | The remote project's Environment setup script, pasted in its settings: installs hushrun if it is missing, pulls the baked store and the package store (as root, through `sudo -n`, or into folders under `$HOME` that `~/.profile` names), runs the install command through `hushrun packages exec`, puts `hushrun packages env`'s variables in the profile, and fetches the newest results; always exits 0 |

`hushrun hook session-start` does nothing outside a hosted agent's sandbox and always exits 0. It
stops after 45 seconds (`--budget`), and the hook's `timeout` of 60 leaves `npx` time to start it.
A step still running then goes on in the background. Its steps' output is in
`session-start.log` in hushrun's cache directory. Other platforms' start hooks can call it too.
A repository with the older hook, which ran `hushrun build pull`, gets the new one from `hushrun
init --agent-clouds claude-code`, in the old one's place.

Its steps are `hushrun build pull` (compiled code, into `/hushrun`), `hushrun packages pull` (the
package store, into `/hushrun-packages`, before anything installs) and `hushrun fetch`. CI
publishes the package store with `hushrun packages bake --oci REPOSITORY … -- COMMAND` on the
default branch (ADR 0163). `--oci hushrun` publishes it into hushrun's own registry, beside the
baked store, with the job's own ID token (`permissions: id-token: write` on GitHub), and the step
pulls it from there with no setting. To publish to a registry of your own instead (`--oci
ghcr.io/acme/shop`), set `HUSHRUN_PACKAGES_IMAGE=ghcr.io/acme/shop` in the environment's settings,
and `HUSHRUN_PACKAGES_REGISTRY_TOKEN` too if that registry needs a token; `HUSHRUN_REGISTRY_TOKEN`
stays the one for hushrun's registry. A sandbox that
doesn't run as root sets `HUSHRUN_PACKAGES_LOWER` to a folder it may write.

Cursor runs `install` on every Build and snapshots the disk; a new agent boots that disk, so it
starts with the baked store and the results fetched for the Build's commit. The pull swaps
`/hushrun` into place by renames in `/`, so the script runs it as root: directly, or through
`sudo -n`, which never asks for a password. Without root or passwordless sudo the pull fails, the
Build log says why, and fetch still runs. For a private registry, set `HUSHRUN_REGISTRY_TOKEN` as a
Cursor team or environment secret (Builds don't read a person's own secrets): the pull reads it,
and no file stores it. A public repository needs no token.

A saved environment reads a committed `.cursor/environment.json` only when its environment.json
location points at that file, and environments start with that location set to none. A cloud
agent start that creates a saved environment for a single repository that has none yet points it
at a valid committed file. A personal or team environment that ignores the file doesn't run the
script until someone points it there. Builds read the default branch, so the files work once they
are merged there.

Cursor's own limits, which hushrun can only work with:

- **Its agent isn't root.** It runs as `ubuntu`, so `npm install -g hushrun` fails there. A
  repository whose package.json holds hushrun gets it with its dependencies. Without one, use the
  installer line, as `cursor-hushrun-install.sh` does in the Build, or npm into a folder of the
  agent's own: `npm install -g --prefix "$HOME/.local" hushrun` and `export
  PATH="$HOME/.local/bin:$PATH"`.
- **The first agent after a change starts cold.** It starts while the Build runs, on the base
  image, whose toolchains are old, and the next agent boots the Build's disk. Put the toolchain
  first in the environment's install, before the dependencies and this script, such as `rustup
  toolchain install stable && rustup default stable && npm ci && sh .cursor/hushrun-install.sh`;
  `hushrun doctor` names a toolchain older than the repository asks for, and says when the Build
  left no record.
- **Drafts and freshness.** "Trigger build" makes a draft by default, which agents don't boot
  until it is activated: turn "Draft build" off, or activate the draft. Cursor rebuilds an
  environment by itself about once a day, and "Update stale builds", on by default, refreshes a
  Build older than its staleness threshold, 24 hours unless changed, so the stores and results the
  script pulled are at most about a day old. A Build clones the default branch when it runs: a push
  after it reaches agents with the next Build.

An older `.cursor/Dockerfile` with `RUN hushrun build pull` keeps a store from the day the
Dockerfile last changed. `hushrun init` doesn't edit it: remove that line yourself.

Claude Code on the web runs an environment's Setup script once, as root, and every session of the
environment starts from the disk it leaves. Paste `claude-code-setup.sh` there, and edit its
install command (`npm ci`); `hushrun init --agent-clouds claude-code` gives its link. What reaches
that disk depends on the repository:

- **A public repository**: its baked store and package store need no credential, so setup pulls
  them, the install reads the package store, and a session has them from its first second. The
  session-start hook then asks the registry which store is newest and downloads nothing when the
  disk has it; when CI published a newer one since, it downloads that one whole.
- **A private repository**: setup sees none of the environment's variables, and Network secrets
  don't apply to it. That is the platform's limit: setup has no credential, so its pulls get
  nothing, and the stores arrive with the session-start hook, after the install ran.
- **Never a token in the setup script**: the script is in the environment's settings, which
  everyone who uses the environment can read.

`hushrun doctor` in a session says when the setup script ran, for which commit and how long ago,
which is how old the disk the sessions start from is, and that the hook brings each session what
is newer.

Cursor runs `.cursor/environment.json`'s `start` as each agent's machine starts. Cursor makes the
folder its `core.hooksPath` names only then, so a pre-push hook installed in the Build isn't
there; `start` runs `hushrun hook install -q || true`, which makes the folder when it is missing,
so the hook holds the agent's pushes from before its first hushrun command. Whether `start` runs
before or after Cursor sets that folder hasn't been seen in a real agent yet; if it runs first,
the agent's first `hushrun run` or `hushrun ready` installs the hook, as before.

Claude Code on the web keeps the credential best in a Network secret for `api.hushrun.com`
(`Authorization`, `Bearer`, the token `hushrun token create --bearer` prints), with the
environment variables `HUSHRUN_AUTH=proxy` and `HUSHRUN_BACKEND`. The variable `HUSHRUN_AGENT`
works too, but the platform shows an environment's variables to everyone who uses the
environment, so it is the fallback, for an environment whose users may all read it.

A dev container gets hushrun from its feature, `ghcr.io/hushrun/features/hushrun:1` (`features/`).

The hosts to allow, where a platform limits the network: `api.hushrun.com`,
`registry.hushrun.com` and `*.r2.cloudflarestorage.com`. `hushrun doctor` checks them.

In a sandbox, `hushrun doctor` also says whether the platform ran hushrun's setup there: the
session-start hook, Cursor's install script, Antigravity's setup script and Claude Code on the
web's each record what they did in `setup.json` in hushrun's cache directory (the scripts through
`hushrun hook record`, from hushrun 0.23.0, and 0.24.0 for Claude Code on the web's), and doctor
says when each ran, for which commit, and what each step did, or that it never ran and what to
check. Session-start's run there is also its stamp: a start on the same
commit within 10 minutes runs no step again. It names a toolchain older than the repository asks
for (`rust-version`, `rust-toolchain.toml`, `engines.node`, `.nvmrc`, go.mod's `go`) and what to
put in the environment's setup script, such as `rustup toolchain install stable && rustup default
stable`.

Antigravity keeps a remote project's setup script in its settings, so `hushrun init` can't write
it: paste `antigravity-env-setup.sh` there whole, and edit its install command (`npm ci`).
[`recipes/github/packages-bake.yml`](../github/packages-bake.yml) publishes the package store on
each push to the default branch, into hushrun's registry (`hushrun packages bake --oci hushrun --
npm ci`, with the job's ID token), where the setup script's pull finds it with no setting. To use a
registry of your own instead, the recipe's comments show `--oci ghcr.io/acme/shop` with the job's
`GITHUB_TOKEN` and `packages: write`; then uncomment the script's `HUSHRUN_PACKAGES_IMAGE` line (or
set it in the project's settings), with `HUSHRUN_PACKAGES_REGISTRY_TOKEN` if the package is private.
What the probe ([docs/validation/antigravity-remote.md](../../docs/validation/antigravity-remote.md))
hasn't answered yet is marked `[probe]` in the script: whether setup runs once or per
conversation (the profile block is replaced, never added twice), whether it has root (`AGENT_USER`
names the agent's user when setup runs as root and the agent doesn't), whether the agent's shell
reads `~/.profile` or `~/.bashrc` (both get the block), and where the workspace is. Hosts to allow
there: hushrun's three above; `github.com`, `objects.githubusercontent.com` and
`release-assets.githubusercontent.com` for the installer; and, for a registry of your own, its
hosts (`ghcr.io` and `pkg-containers.githubusercontent.com` for GHCR).
