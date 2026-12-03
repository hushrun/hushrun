# 0173. A run that ends before its record

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-173 new; C-10, C-14 and C-143 changed (when a result is checked and recorded;
  the outbox's `ran` and `dropped` states)
- **Amends:** [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md) (the outbox's states),
  [0172](0172-what-a-run-leaves-for-after-it.md) (what the process left behind does)

## Context

After COMMAND exits, a run digested the worktree again, to record a pass only if the files
didn't change under it, and then recorded the result. Measured on a laptop in a repository of
300 files, with `true` for COMMAND: the second digest is 50 to 100 ms, and the record 0.15 s to a
server on the loopback that answers after 150 ms, 0.3 to 0.6 s to one across the internet. A
check that takes 0.2 s plainly took 0.5 to 2 s wrapped, on code nobody had passed. The person, or
the agent, waits for a line that says what COMMAND's exit code already said.

## Decision

1. **The run ends when COMMAND does.** It writes one file, whole: the result as it would record
   it, in the outbox, in a new state `ran`, with where its files are. It says its last line and
   exits. A process of its own ([ADR 0172](0172-what-a-run-leaves-for-after-it.md)) digests the
   files again and records the result.
2. **One record, one function.** The entry is the outbox's, moved by the outbox's one function:
   `ran`, then `pending` when the files are the ones the run started on, or `dropped` when they
   aren't or can't be read; `pending` goes on as before, to `sent`, `refused` or `expired`. No
   second file, and no state read from which files exist. `ran` is never sent, answers no
   lookup, and a skip never replaces it.
3. **Every flush finishes it.** The process the run left; the one the next run leaves; `hushrun
   ready`, `hushrun flush` and the stop hook, which wait for a flush under way and then do what
   is left. A flush killed between any two steps leaves the entry in the state it reached: `ran`
   is checked again, `pending` is sent again, and the server takes the same result once.
   Nothing is known only to a process.
4. **Only a plain check, and never in CI.** A check with a `counts_from` rule measures its tools
   after COMMAND; one with test files observes them, runs some again and sends their results
   with the run; a build session says what it reused. Those runs do their work before they
   report, as before. So does a run whose result needs a machine's signature when this machine's
   key isn't known to the server yet: what a person must be told at once is never left to a
   process that says nothing. In CI every run checks and records before it reports: what CI
   counts, and when, is unchanged.
5. **The last line promises what is true.** `…; it is recorded after this run, and then it won't
   run again on this code` in place of `…; it won't run again on this code`. The guide agents
   read says both.
6. **What came of it is told.** A result dropped, or refused by the server, after its run ended
   is marked `untold`, and the next run of the same check says it before COMMAND, once: the line
   about `.gitignore` that the run used to end with, or the server's reason. `hushrun flush`
   counts the dropped. `hushrun ready` reads the same mark a run's own refusal leaves (C-22), so
   it doesn't ask for the same run for ever.

## What is given up

- **A machine that stops first loses the record.** A sandbox destroyed in the second after a
  check passes never records it, and CI runs the check. Where nothing says a process left
  behind survives, a hosted platform's sandbox, the run records before it reports, unless
  `HUSHRUN_DETACH=on` (C-172).
- **The window of the file check is longer.** The files are compared a moment after the run
  rather than at its end. A file a person changes in that moment drops a pass that was good:
  the check runs once more. It never records a pass for files that differ from the ones digested
  before COMMAND, as before.
- **The same key, run again at once,** before the process is done, asks the server, finds
  nothing, and runs COMMAND again.
- **A check that writes files** learns it at its next run, not at the end of this one.

## Alternatives considered

- **A journal of its own, beside the outbox.** Two records for one result, and a move between
  them that a crash can cut in two.
- **Verifying in the run, recording after.** The second digest alone is over the budget for a
  fast check.
- **Trusting the pass at once on this machine** (skipping the same key before the record lands):
  the server may still refuse it, and then the run didn't count (ADR 0171, item 1).
