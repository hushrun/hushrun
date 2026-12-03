# 0178. A launcher before the test runner

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-32 changed (which adapter a COMMAND gets, what its tools and keys read of its
  environment, and what a run says when no adapter knows its runner); relies on C-31, ADR 0068,
  0080, 0095, 0096

## Context

hushrun read through `env NAME=value …` before a test runner, and through nothing else. A COMMAND
that put any option of `env`'s own first, `env -u RUST_BACKTRACE cargo test`, or another launcher,
`nice -n 10 cargo test` or `timeout 30m go test ./...`, was recognized as `env` or `nice`: no
recognizer took it, so it went to the pytest adapter, which any COMMAND nobody else takes gets.
pytest never started, wrote no facts, and the run said nothing. `tests: reuse` was off for that
check and nobody was told.

Reading the launcher only for recognizing would not be enough. Cargo's adapter starts tools of its
own for COMMAND (the plan's build, `cargo metadata`, `rustc -vV`), and its keys hold variables'
values. They read COMMAND's environment as hushrun's own with the assignments over it. A variable
`env -u` unsets is still set in hushrun's environment: the plan's build would compile with it set
while COMMAND's own compiled without it, and the reading after COMMAND would find a build that
wasn't COMMAND's and record nothing.

## Decision

1. **One reading of the launchers** (C-32). One function reads what COMMAND starts: the program
   after its launchers, and the changes they make to its environment, in order (set or unset). It
   reads through `env` with `NAME=value`, `-u NAME`, `--unset=NAME` and `--`, and through `nice`,
   `time`, `timeout DURATION`, `nohup`, `stdbuf`, `command` and `exec`, each with the options that
   only say how it starts its program, and through any of them before another. Recognizing, the
   tools an adapter starts, and every key that holds a variable all go by it.
2. **An unset is an unset everywhere.** The one function that gives a variable as COMMAND's
   program has it applies the launchers' changes in their order, unsets included, over hushrun's
   environment; the one function that starts an adapter's tools does the same. A run with the
   variable set in hushrun's environment keys as a run with it unset, which is what COMMAND's
   program saw. This is the part that bears on correctness.
3. **What can't be read through loads nothing, and says why.** `env -i` clears what hushrun gives
   COMMAND (`env -i clears what hushrun gives the test runner; start it without -i`); `env -S`
   splits a word of its own; `env -C` starts the runner elsewhere; an option hushrun doesn't know
   may do anything. Each is opaque, and the run says `<NAME>: test files aren't observed: <why>`,
   the line every adapter that can't load already has. So is an `env -u` of a variable the adapter
   gives COMMAND, such as `PYTHONPATH` for pytest or Cargo's runner variable.
4. **A runner nobody knows is said.** When the pytest adapter, which took COMMAND because nothing
   else did, saw nothing, no adapter wrote any facts at all, and this machine's store never held
   the check, the run says once: `<NAME>: test files weren't observed: hushrun doesn't know the test
   runner <program> starts, so tests: reuse reuses nothing here`. It is said on every such run: the
   check asks for something it doesn't get, and nothing in the store changes, so nothing could make
   it true later without hushrun learning that runner.
5. **The key holds COMMAND as written** (C-31), launchers and all, as it did with `env NAME=value`.

## What is given up

`sudo`, `xvfb-run`, `cross-env` and `dotenv --` are not read through: each changes the environment
or the user in ways of its own (`sudo` resets the environment by default, `dotenv` reads a file),
and which of them to support is left for a decision of its own. A COMMAND that starts one stays
the pytest adapter's, and now says that hushrun doesn't know the runner it starts.

`env -i` and the other opaque launchers no longer go to the pytest adapter, which set its variables
for a COMMAND that dropped them. A wrapper script that clears the environment and starts pytest
with its own `PYTHONPATH` was never observed either.

## Alternatives considered

- **Reading only for recognizing**, with tools and keys as before: the plan's build and the key
  would see a variable COMMAND's program doesn't, and a Cargo check behind `env -u` would record
  nothing, or worse, key a pass by a value its tests never saw.
- **Each adapter reading launchers itself:** what one adapter took for COMMAND's environment would
  drift from another's, and from the key's.
- **A line on the first such run only**, kept as a mark in the store: the store doesn't hold the
  check, and a mark kept for a check that records nothing would be state of its own for a fact
  every run can see.
