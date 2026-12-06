# 0207. The terminal's width is not an input of clippy

- **Status:** proposed; built
- **Date:** 2026-12-06
- **Rules:** B-161 changed (the variables a member's check is keyed by)
- **Relies on:** [0200](0200-clippys-driver-under-one-name.md)

## Context

B-161 keys a compile under clippy's driver by every variable whose name starts with `CLIPPY_` or
`__CLIPPY_`. `cargo-clippy` sets one of them itself, before it starts cargo:

```rust
// Currently, `CLIPPY_TERMINAL_WIDTH` is used only to format "unknown field" error messages.
let terminal_width = termize::dimensions().map_or(0, |(w, _)| w);
cmd.env("CLIPPY_TERMINAL_WIDTH", terminal_width.to_string())
```

(clippy 0.1.94, `src/tools/clippy/src/main.rs`, `ClippyCmd::into_std_cmd`). `termize` asks the
terminal on any of the standard streams, so the value is `0` in CI and in a sandbox whose shell
has no terminal, and the terminal's columns where one is there, on standard input alone too: a
person's terminal, or an agent's shell that runs commands in a pseudo-terminal, with the output
sent to a file.

Measured in a linux/amd64 container shaped like a coding-agent sandbox, mdBook over a store baked
in CI (`HUSHRUN_BUILD_LOWER`, no backend), after an edit to `mdbook-core`: with no terminal clippy
reused 308 of 328 crates; with a terminal of 120 columns on standard input, 296. The 12 more are
the workspace members that don't depend on `mdbook-core` (their checks, 31 in all, each had
another first key: `CLIPPY_TERMINAL_WIDTH` `120`, not `0`). The same on a person's machine: a
member's check stored in CI is never reused from a terminal, and one stored from a terminal of
another width neither.

What the driver does with it (clippy 0.1.94, `clippy_config/src/conf.rs`): `calculate_dimensions`
reads it to lay out, in columns, the list of fields `unknown_field` gives when a `clippy.toml` names
a field clippy doesn't know. That message is an error (`TryConf::errors`, reported with
`struct_span_err`), so the compile fails, and a compile that fails is never stored (B-3,
`rustc-failed`). The driver doesn't list the variable in its dep-info.

## Decision

1. **`CLIPPY_TERMINAL_WIDTH` is not in a check's first key under clippy's driver.** Every other
   `CLIPPY_` and `__CLIPPY_` variable stays (B-161). The name is one constant
   (`known::CLIPPY_TERMINAL_WIDTH`), left out where the keyed variables are chosen
   (`invocation::read_env`).
2. **Nothing else changes.** The driver still sees the value cargo-clippy set when a compile runs.

## Consequences

- A member's clippy check stored without a terminal is reused with one, and from a terminal of any
  width. Every member's check whose block was stored with a width other than `0` gets another key
  once; those stored with `0` (CI's) keep theirs.
- If a later clippy laid out a message of a compile that passes by that width, a reused block
  would replay the text laid out for another terminal: the same diagnostics, other line breaks.
  *Breaks if:* a clippy read the variable for anything but a message's layout.

## Alternatives considered

- **Setting the variable to `0` in hushrun's `cargo-clippy` (ADR 0200)**: that program runs before
  the real `cargo-clippy`, which sets the variable after it; the cargo it then starts could unset
  it, but that changes what clippy prints a person, for a key that needn't hold it.
- **Keeping it, and saying so**: a check that is reused in CI and never at a person's terminal is
  the failure B-161's prefix rule was not written for.
