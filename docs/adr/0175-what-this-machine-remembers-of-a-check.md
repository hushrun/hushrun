# 0175. What this machine remembers of a check

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-175 new; C-174 changed (where a check's time is kept); C-143 changed (the line of a
  result that waits)
- **Amends:** [0174](0174-a-run-waits-for-its-lookup-only-within-its-budget.md) (decision 9)

## Context

A fail never skips, and the marks this machine keeps are per key: nothing was kept of a check
across versions of the code. So a check that can't pass on this machine, such as tests that need a
tool the sandbox lacks or an environment variable it sets, ran in full on every run, and nothing
could say "this check has never passed here". Seen in agents' sandboxes: one repository's git tests
failed in one platform's agent shell on every run, and another's documentation tests failed on
every run in a sandbox that sets `RUST_BACKTRACE`, while CI passed the same files.

ADR 0174 already kept one figure per check, how long it took last time, in `durations/<id>`. A
second file per check for its outcomes would be two homes for one check's runs, written at the
same moment by the same run.

## Decision

1. **One record per check,** `<cache dir>/checks/<id>.json` (`hushrun.check-here/v1`), with the id
   `durations/<id>` had: the check's name, directory, scope, repository and command. It holds the
   newest 20 runs of the last 30 days, `{key, tree, verdict, at, durationMs}`. It replaces
   `durations/<id>`, which a run reads for one release when the record has nothing, and no longer
   writes.
2. **Written after COMMAND, whole, under a lock.** The run reads the file, adds its run, and writes
   it through a temporary file and a rename, holding `checks.lock` from the read to the rename: two
   runs at once keep both runs, and a crash leaves the old file or the new one. A file that doesn't
   read is no record; the next run starts it again.
3. **No verdict is stored.** How a check stands here is one function's, `standing(record,
   newest_elsewhere, now)`, evaluated whenever it is read, from the runs of the last 30 days:
   `FailsHereOnly` when this machine failed key K and a lookup shows a pass of K by CI or another
   machine, and no pass of K here; `NeverPassed` with at least 3 fails over at least 2 keys and no
   pass; else `Passes`, `Mixed` or `Unknown`. `hushrun run`, `ready`, `doctor` and `why` all call
   it; none keeps a copy. A run 30 days old drops out when read, and when the file is next written;
   a file nobody wrote for 30 days is swept after a run.
4. **What is said.** The run's last line, once per key: `…; test has failed here 4 times on 3
   versions of the code and never passed here`, when a fail finds the check so and no earlier fail
   of that key did. `hushrun ready`, for a check whose lookup found a pass: `test passes in CI and
   failed here on the same files (2 min ago): this machine differs from CI; hushrun doctor says
   what it knows`. `hushrun doctor`: a `checks` warning, `test: never passed on this machine (4 runs
   since <date>)`.
5. **Nothing changes for CI or anyone else.** A failure here never stops CI, or another machine,
   from skipping on a pass. Never in CI: nothing is written or read there.
6. **The tree of each run** is kept, the one the digest already wrote in the worktree, so that
   `hushrun why NAME` can say what changed since the last pass (ADR 0176).
7. **A result that waits on this machine is said as delayed** (C-143). After a long check whose
   record didn't fit the command's budget, the line read `passed in 7m 54s, but it couldn't be
   recorded (…)`, which reads like a failure though the next command sends it. It now leads with
   that, and keeps the cause: `passed in 7m 54s; its record is delayed: the result waits on this
   machine, and the next run, hushrun ready or hushrun flush sends it (<base>: <why>)`. Nothing
   else about it changes.

## Consequences

- A check that fails on this machine and passes elsewhere is named where a person or an agent
  looks: the run, `ready` and `doctor`. What it costs is a small file per check and one lock per
  run after COMMAND.
- The thresholds are a contract of the lines, not of the results: a team may want them different,
  and changing them changes nothing recorded.
- `durations/` is read for one release; the next can stop.

## Alternatives considered

- **Keep `durations/<id>` beside a new file.** Two homes for one check's runs, written by the same
  run: they could disagree after a crash between the two writes.
- **Store the standing.** A verdict written at one time and read at another would freeze it: a
  fail 31 days old would still say "never passed".
- **Stop CI from skipping on a pass when a machine fails the same code.** Rejected: a sandbox that
  differs from CI says nothing about the code, and one machine's environment shouldn't make CI run
  what it already passed.
- **Let a check that never passes here skip.** It would hide the failure; what helps is saying it,
  so a person fixes the environment or the check.
