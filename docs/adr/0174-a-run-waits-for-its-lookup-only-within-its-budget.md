# 0174. A run waits for its lookup only within the check's budget

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-174 new; C-12 and C-14 changed (how long a lookup is waited for)
- **Amended:** 2026-12-03, decision 10 (a pass of this machine's past its window); by
  [0175](0175-what-this-machine-remembers-of-a-check.md), decision 9; by
  [0194](0194-a-check-never-run-here-waits-by-its-time-elsewhere.md), decision 1 (a check this
  machine never ran waits by the time a server said it takes); by
  [0201](0201-a-lookup-that-may-decide-a-skip-waits-as-long-as-an-answer-takes-here.md), decision 2
  (a lookup that may decide a skip waits at least twice the last answer here, up to 3 s)

## Context

A run asked its server whether this code passed and waited for the answer as long as L-4 allows
all of a run's requests: 10 s. A server that takes 0.3 to 0.6 s, as one across the internet does
from a laptop, put that before every command that had to run anyway; a server that takes
connections and never answers put 10 s before it. Measured with `true` for COMMAND: 0.45 s over
plain against a server that answers after 150 ms, and 10 s against one that never answers.

What a run should cost is said in one line: at most 100 ms and 5% of the check's own time over
the command run plainly. A lookup that takes longer than that can't be waited for.

But that budget is 110 to 150 ms for a check of a second or two, less the digest, and a server
across the internet answers in 0.3 to 0.6 s. A sandbox that ran a check once, or a laptop whose
cache knows it, then never skips on a pass CI or a teammate recorded of the commit it just
pulled: the skip the server exists for. Where a pass can come from decides what waiting is worth.

## Decision

1. **The wait is what is left of the budget.** 100 ms and a twentieth of how long the check
   took when it last ran on this machine, less the time the run has already spent, on its digest
   for one, and 30 ms for what follows the lookup; 10 ms at least. A check this machine never ran
   gets 1 s: nothing says what its 5% is, and a first run on a machine has nothing local to fall
   back on, so the lookup is its only chance to skip.
2. **Code another machine may have passed waits up to a second.** When the scope's files are as
   a commit holds them, and a remote-tracking ref reaches that commit, the code was pushed: CI or
   another machine may have run the check on it, and a fresh sandbox, or a laptop that just
   pulled, skips only if the answer comes. Its budget is 1 s, or the check's own when that is
   more. Changes in the scope that no commit holds, or a commit no remote has, are code only this
   machine has: a pass of it is this machine's own (ADR 0171) or none, so nothing is lost by not
   waiting, and the budget of decision 1 holds. Changes outside the scope don't count: a doc
   edited beside the code leaves the code a pushed commit's. A commit found on a remote is kept
   in the cache, so the question costs one `git for-each-ref --contains` per commit.
3. **One function decides,** when the lookup starts, from whether this is CI, whether another
   machine may hold a pass, the check's last time here, the variable and the time spent. It also
   says why the wait is what it is, and the run's line says that.
4. **Then COMMAND runs.** The request is given up, with no retry, and the run says so in one
   line, with why it waited as long as it did. The record goes as it does after any lookup that
   failed.
5. **A late answer is not acted on, and not kept.** Keeping it would be an answer trusted
   without asking, which ADR 0171 allows only for this machine's own pass.
6. **Given up is not out of reach.** What waits in the outbox, and what `hushrun fetch` saved,
   answer such a lookup as they answer one that fails (C-143, C-144): a setup script's fetch is
   what a sandbox with a slow network has. This machine's own pass doesn't: its window (ADR
   0171) says when the server must be asked again, and a server slower than the wait would
   otherwise make that never.
7. **Not in CI.** A job's checks are long, a fresh runner knows no check's time, and a skip there
   saves the most: CI waits as before.
8. **`HUSHRUN_LOOKUP_WAIT_MS`** sets the wait; 0 is the old behavior.
9. **The time a check took** is kept by this machine in one small file per check, written whole
   after COMMAND exits. [Amended by ADR 0175: it is the newest run's in the check's record,
   `checks/<id>.json`; `durations/<id>` is read for one release when the record has nothing.]
10. **Code this machine passed, past its window** (amended, 2026-12-03). Code this machine itself
    passed more than 10 minutes ago and hasn't pushed has its pass on the server, but its own
    pass's window (ADR 0171) has ended, so the lookup had the budget of code only this machine has,
    and the check ran again. When this machine holds a `trusted` pass of its own of the key, for
    this server and credential, whatever its window, the one function counts it as code another
    machine may have passed: it waits up to a second, or the check's budget when that is more, and
    says `as long as a check waits on code this machine passed`. The window's length is unchanged.

## What is given up

For a check of a second or two run on changes only this machine has, the wait is 100 to 200 ms
less the digest: a pass of that code from elsewhere would be a coincidence, and the check runs.
For pushed code a server slower than a second still costs the skip, and a check that must run
anyway on pushed code with no pass anywhere, the first run after a pull, pays up to the server's
answer, 0.3 to 0.6 s across the internet, over the budget. That is the price of the skips CI's
passes give a fresh sandbox; one lookup for all of a repository's checks, made once and before
any check runs, is the design's next step and needs the server.

## Alternatives considered

- **A fixed wait** (say 300 ms). Over the budget for a fast check, and far under 5% of a long
  one, where waiting is cheap and a skip saves minutes.
- **A longer wait in every hosted agent's sandbox, and on a machine that never ran the check.**
  A check never run here already waits a second. In a sandbox, most runs come after the agent's
  own edits, code no other machine has: a platform-wide wait would put the server's 0.3 to 0.6 s
  before each of them, the cost this ADR removes. Whether the code was pushed says where a pass
  can come from; the platform doesn't.
- **Running COMMAND while the lookup goes on, and stopping it if a pass arrives.** Safe only for
  a command with no effects.
- **Opening the connection while the digest runs.** It would let more answers arrive in time. It
  needs the backend chosen before the repository is read, and is left for later.
