# 0169. A program CI fills in from its env

- **Status:** accepted; built
- **Date:** 2026-11-30
- **Rules:** C-15 changed (**What CI and the shell fill in**, **What init could also wrap**)
- **Amends:** [0050](0050-init-reads-what-ci-runs.md) (items on what CI fills in, and the
  lines init could also wrap); [0055](0055-init-reads-ci-as-hushruns-own-repository-writes-it.md)
  (what an earlier step writes to `$GITHUB_ENV`)

## Context

`hushrun init --local --dry-run` on ripgrep at 91f5d22 missed the repository's longest check. Its
`test` job runs `${{ env.CARGO }} test --verbose --workspace ${{ env.TARGET_FLAGS }}`, where the
job's `env` sets `CARGO: cargo`, and a step that runs only for cross builds writes `CARGO=cross`
and `TARGET_FLAGS=--target ${{ matrix.target }}` to `$GITHUB_ENV`. The table of commands reads a
line's first word as its program, and `${{ env.CARGO }}` is none it knows, so the line said
nothing. Worse, the `test` name went to `cargo +nightly test -p ignore --benches`, the only cargo
test init saw, so a dashboard's `test` would have been the benches.

ADR 0050 already reads `${{ env.X }}` among a line's words, nearest first, to tell whether its
value is safe to record. A program in a variable is the same lookup, with one more question: is
the program the one the job's `env` names, or may a step change it?

A cross build is the common case: `cross test` runs the tests in an emulator, a different program
with different flags. A key holds the words as the shell passes them, so a wrap wouldn't share a
pass between `cargo` and `cross`; but init would be wrapping a command it doesn't know, which is
what C-15 leaves to a person.

Reading the step showed a second gap. `env_write` split the line at spaces before it found the
quoted argument, so `echo "TARGET_FLAGS=--target ${{ matrix.target }}" >> $GITHUB_ENV` read as a
line that may write anything, and every variable of the job became unknown, `CARGO` and
`RUSTFLAGS` included.

## Decision

1. **A program set in env is that program.** A command whose first word is all one
   `${{ env.NAME }}` is read as the program NAME holds, found nearest first: the step's `env`, then
   the job's and the workflow's, through each composite action on the way out. When that value is
   one program's name, a plain word, and no earlier step writes NAME to `$GITHUB_ENV`, the table
   reads the line with that program, and every other rule applies as to that program's line. The
   line is wrapped as written: `hushrun run test -- ${{ env.CARGO }} test --workspace`.
2. **A program a step may change is a person's to wrap.** When an earlier step writes NAME, with a
   literal in a step that may not run or a value only run time knows, or a line init can't read
   may write anything, init doesn't wrap the line. It lists it under "Could also wrap", named as
   the program's line would be, with why: `an earlier step may set CARGO to cross, so it may not
   run cargo`, then the doubts among its other words a person can settle by reading the steps
   (`an earlier step sets TARGET_FLAGS, and hushrun can't tell it holds no secret`, or that a step
   may set `RUSTFLAGS`), then `: wrap it if each program it may run only runs checks`. A word that
   holds a secret, a command's output, or anything else no person can settle leaves the line, with
   the reason, as before. The text prints the reason under such a line; a script's and a task's
   suggestions keep the heading's.
3. **The name is the workspace test's.** Such a line takes its name among the lines init wraps,
   in the order the files have them, before it moves to the suggestions. So ripgrep's workspace
   test is `test` and the benches' line `benches-test`: a lesser line doesn't take the name.
4. **A quoted argument holds its spaces.** `env_write` takes one quoted argument after `echo` or
   `printf`, spaces and all, when nothing in it closes or escapes its quote. It sets its own
   variable only. Two arguments, or an escaped quote, still may write anything.
5. **What stays as it was.** A value that isn't one word (`cargo +nightly`), or that CI fills in
   (`${{ matrix.cargo }}`), leaves the line a command the table doesn't know, saying nothing. A
   line whose program may change in a composite action, or that sets `NAME=value` first, says
   nothing too: a suggestion there would need the action's own naming, which nothing asks for yet.

## Consequences

- ripgrep's `init` names its workspace test `test` under "Could also wrap", with the reason, and
  the benches' line `benches-test`. Its four `${{ env.CARGO }} test` lines are each listed.
- A repository that sets a program in its job's `env` and never changes it gets the line wrapped,
  the same as if it had written the program.
- A workflow whose `$GITHUB_ENV` lines quote a value with spaces now has its other variables read
  exactly: some lines left before for `may set anything` are wrapped.
- Fixture F45 pins all three cases, and A9 fills a line's `${{ env.X }}` from the job's `env`, as
  GitHub does, so the wrapped line runs for real.
- A secret in a suggested line's other words leaves it, as a wrapped line would be. A person who
  wraps a suggested line decides whether `cross`'s runs should share a check's name with `cargo`'s.
