# 0174. A run waits for its lookup only within the check's budget

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-174 new; C-12 and C-14 changed (how long a lookup is waited for)

## Context

A run asked its server whether this code passed and waited for the answer as long as L-4 allows
all of a run's requests: 10 s. A server that takes 0.3 to 0.6 s, as one across the internet does
from a laptop, put that before every command that had to run anyway; a server that takes
connections and never answers put 10 s before it. Measured with `true` for COMMAND: 0.45 s over
plain against a server that answers after 150 ms, and 10 s against one that never answers.

What a run should cost is said in one line: at most 100 ms and 5% of the check's own time over
the command run plainly. A lookup that takes longer than that can't be waited for.

## Decision

1. **The wait is what is left of the budget.** 100 ms and a twentieth of how long the check
   took when it last ran on this machine, less the time the run has already spent, on its digest
   for one, and 30 ms for what follows the lookup; 10 ms at least. A check this machine never ran gets 1 s: nothing says what its 5% is,
   and a first run that skips saves the most.
2. **Then COMMAND runs.** The request is given up, with no retry, and the run says so in one
   line. The record goes as it does after any lookup that failed.
3. **A late answer is not acted on, and not kept.** Keeping it would be an answer trusted
   without asking, which ADR 0171 allows only for this machine's own pass.
4. **Given up is not out of reach.** What waits in the outbox, and what `hushrun fetch` saved,
   answer such a lookup as they answer one that fails (C-143, C-144): a setup script's fetch is
   what a sandbox with a slow network has. This machine's own pass doesn't: its window (ADR
   0171) says when the server must be asked again, and a server slower than the wait would
   otherwise make that never.
5. **Not in CI.** A job's checks are long, a fresh runner knows no check's time, and a skip there
   saves the most: CI waits as before.
6. **`HUSHRUN_LOOKUP_WAIT_MS`** sets the wait; 0 is the old behavior.
7. **The time a check took** is kept by this machine in one small file per check, written whole
   after COMMAND exits.

## What is given up

For a check of a second or two, the wait is 100 to 200 ms less the digest: across the internet
the server usually answers later, so a pass CI or another machine recorded doesn't skip the
check here, and it runs. That is within the budget, by construction, but it is a skip that
happened before. Three things make up for it: this machine's own passes skip with no request
(ADR 0171); what `hushrun fetch` saved at a sandbox's setup answers when the server is slow; and
one lookup for all of a repository's checks, made once and before any check runs, is the
design's next step and needs the server. Until then a team whose sandboxes mostly skip on CI's
passes sets `HUSHRUN_LOOKUP_WAIT_MS`.

## Alternatives considered

- **A fixed wait** (say 300 ms). Over the budget for a fast check, and far under 5% of a long
  one, where waiting is cheap and a skip saves minutes.
- **Running COMMAND while the lookup goes on, and stopping it if a pass arrives.** Safe only for
  a command with no effects.
- **Opening the connection while the digest runs.** It would let more answers arrive in time. It
  needs the backend chosen before the repository is read, and is left for later.
