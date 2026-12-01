# 0167. Doctor says what a sandbox's toolchains lack and what its setup did

- **Status:** proposed; built
- **Date:** 2026-11-30
- **Rules:** C-140 and C-145 changed; C-168's stamp moves into C-170, new; relies on C-25 and C-144
- **Amends:** [0164](0164-a-cursor-build-that-starts-warm.md) and
  [0165](0165-a-session-start-in-antigravitys-format.md)

## Context

A benchmark of hushrun 0.22.0 in hosted agent sandboxes found two things a person couldn't tell
from inside one.

- **The toolchain.** Each sandbox ships one Rust, one Node and one Go. Claude Code on the web had
  rustc 1.94.0; current starship asks for 1.95, ripgrep 16 for 1.96 and jj for 1.97. Nothing
  builds until the environment's setup script installs a newer one, and the person sees only
  cargo's error. hushrun already measures toolchains for `counts_from` (C-25), with lines such as
  `needs go 1.25, this is go1.24.3`.
- **Whether the platform ran hushrun's setup.** Cursor runs `.cursor/hushrun-install.sh` in a
  Build only when the saved environment's environment.json location points at the committed file,
  Builds read only the default branch, and the store's pull needs root. When any of that isn't so,
  the Build silently doesn't warm the disk, and the agent starts cold. Claude Code on the web's
  and Antigravity's `hushrun hook session-start`, and Antigravity's Environment setup script, raise
  the same question. Session-start already wrote `session-start.stamp`, for a start soon after;
  the scripts wrote nothing.

## Decision

1. **Doctor compares toolchains, in a sandbox or with `--hosts`.** It reads what the repository's
   root asks: `rust-version` (Cargo.toml's package, else workspace package), the channel
   `rust-toolchain`/`rust-toolchain.toml` pins, `engines.node` when it is one version or a `>=`,
   `.nvmrc`, `.node-version`, and go.mod's `go`. Each is a `toolchain` line, against the tool
   started in the root. A requirement written another way, such as `^18.18.0 || >=20`, is a
   `skipped` line: doctor compares only what is unambiguous.
2. **One definition of "meets".** `measure` gains `Wants`, a rule's prefixes or at least a
   version, and one function words how a tool's answer stands against it. `counts_from`'s
   judgement goes through the same function, so doctor's lines use its words, with what asks in
   brackets: `needs rust 1.95 or newer (Cargo.toml's rust-version), this is rust 1.94.0`.
   `version_at_least` sits beside `version_matches` in `hushrun-core`, and compares by dotted
   number with what follows the numbers left out, as cargo compares `rust-version`.
3. **Asking changes nothing.** go is asked with `GOTOOLCHAIN=local`, so go.mod's `go` doesn't make
   it download a toolchain; in a module that asks for a newer go it then refuses to start, so it is
   asked again outside. rustup installs a pinned toolchain when rustc is asked in the repository,
   so doctor first reads `rustup toolchain list`, which installs nothing, and doesn't ask rustc
   there when the pinned toolchain is missing: that is the line. A mismatch says what fixes it in
   the environment's setup script. None of these lines is an error.
4. **One setup record.** Session-start's stamp becomes its run in `<cache dir>/setup.json`
   (`hushrun.setup/v1`), beside a run for each other setup: `cursor-build` and
   `antigravity-setup`. A run holds the root, HEAD and its tree, each step's outcome from C-168's
   closed list, and when it ended by this machine's clock. One function writes a run: under its own
   lock, `setup.lock`, it reads the file, replaces that setup's run, keeps the others, and renames
   a whole new file into place. One function reads the runs. One function, `seen`, decides when it
   reads a run whether it is current, stale (another repository, another commit than HEAD, dated
   ahead of the clock, or 24 hours or more old, the time fetched results are read) or never
   happened. No state is written.
5. **The scripts record through hushrun.** `hushrun hook record BY STEP=CODE...`, hidden, writes a
   script's run, each step by the exit code it ended with, read as session-start reads a step's.
   Cursor's install script calls it last, and Antigravity's setup recipe too, with output
   discarded, so both still always exit 0. A script whose hushrun failed to install has nothing to
   call, and no run is what doctor calls "never ran here".
6. **Doctor says each setup's run.** In a sandbox it names the setups that platform runs, and any
   other run the record holds: `Cursor's Build ran .cursor/hushrun-install.sh 2 h ago, for
   1a2b3c4: build pull done; fetch done`. A failed step says why: session-start's from the last
   line that step wrote in `session-start.log`, the scripts' by where their output is. A run that
   never happened says the one thing to check; for Cursor, the environment.json location, the
   default branch, root, and that 0.22's script records nothing.
7. **Init replaces 0.22's Cursor script.** It is the first entry in the list of scripts an earlier
   hushrun wrote (ADR 0164), so `hushrun init --agent-clouds cursor` updates a copy nobody edited.

## Consequences

- A person in a sandbox runs `hushrun doctor` and learns that the repository asks for a newer Rust
  than the machine has, and that the Build never ran hushrun's script, before reading cargo's
  error or wondering why nothing skipped.
- The record lives in the cache directory of the user that wrote it. Cursor's script and
  Antigravity's recipe record as the user that runs them, like `hushrun fetch`. Where setup runs
  as root and the agent as another user, the agent's doctor finds no run and says it never ran;
  which user runs setup there is still for the platforms' probes to confirm.
- A session-start step left running in the background stays `still running in the background` in
  the record: nothing updates it when the step ends. Doctor says so, and points at the log.
- The first start after upgrading reads no stamp from `session-start.stamp`, and runs its steps
  again. The old file is left where it is.
- The JSON of `toolchain` and `setup` checks gains a `toolchain` or `setup` object
  (`hushrun.doctor/v1`, additive).

## Alternatives considered

- **A stamp file per script, written from shell.** Each script would carry its own JSON writer, and
  the format would have as many writers as scripts.
- **Infer the Build from what is on disk** (`/hushrun`, `fetched/`). A store left by an earlier
  Build, or a fetch from an agent, would read as this Build's.
- **Reuse `session-start.lock` for the record.** A step session-start leaves running holds it for
  minutes; a script's record would wait for it. The record's lock is held only for a read and a
  rename.
- **Decide staleness when writing.** A run fresh when written is stale a day later, or once the
  agent's branch moves; only the reader knows HEAD and the time.
- **Ask rustc in the repository and let rustup install.** Doctor would download a toolchain, which
  it promises not to.
