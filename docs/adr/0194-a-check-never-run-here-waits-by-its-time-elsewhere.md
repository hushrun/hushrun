# 0194. A check never run here waits by its time elsewhere

- **Status:** proposed; the CLI built, the server's `checkTimes` to come
- **Date:** 2026-12-05
- **Rules:** C-194 new; C-174 changed (the budget of a check this machine never ran); C-12 changed
  (`checkTimes`, optional, in a lookup's answer)
- **Amends:** [0174](0174-a-run-waits-for-its-lookup-only-within-its-budget.md) (decision 1)
- **Amended by:** [0201](0201-a-lookup-that-may-decide-a-skip-waits-as-long-as-an-answer-takes-here.md),
  decisions 1 (the longest figure of one lookup), 3 (never under the least a deciding lookup waits,
  wherever the code is) and 4 (the server says each check's longest recent pass)

## Context

ADR 0174 keeps a promise: a wrapped check takes at most 100 ms and 5% of its usual time longer
than the command run plainly. `results::lookup_wait` decides, when the lookup starts, how long the
run waits for its answer: 100 ms and a twentieth of how long the check took when it last ran on
this machine (`known_duration`, the newest run in its record, ADR 0175), less what the run already
spent and 30 ms for what follows; at least a second (`FIRST_LOOKUP_BUDGET`) where another machine
may hold a pass of the code; and a second for a check this machine never ran, since nothing says
what its 5% is. The request is then given up, COMMAND runs, and the answer isn't acted on.

In a fresh Antigravity sandbox, minutes after the backend redeployed and its instances started
cold, a test check that had already passed on this exact code ran in full, 3 min 37 s:

```text
hushrun: test running: <org> didn't answer within 908 ms, as long as a check this machine never ran waits
```

The check had run on another machine, which recorded `durationMs` 217,000 with its pass. Had the
sandbox known that, its budget would have been 100 ms and a twentieth of 217 s, 10.95 s, which L-4
caps at 10 s: a cold start's answer of a few seconds would have skipped it, inside the promise.
What it had instead was the second a check never run here gets, because the one function that
decides the wait knows only this machine's runs.

Where can the time come from before the answer? Not from that same lookup: an answer that arrives
in time skips or runs on its own, and one that doesn't arrive can't say anything. It has to come
from an earlier answer. Those exist in the sandboxes that matter: the session-start hook, `hushrun
ready`, the pre-push hook and `hushrun fetch` look up every check of the repository; the bench's
sequence runs fmt and clippy before test; and a check that skipped once on CI's pass never ran on
that machine, so its next run waits a second however long it is. Every one of those answers that
holds a result already carries the result's `durationMs`, the time that check took where it ran.
Nothing kept it.

## Decision

1. **What a server said of a check's time is kept.** Every lookup's answer that holds a result
   (`GET {base}/v0/results/{key}`, each key of `POST {base}/v0/lookup`), whoever asked (`run`,
   `ready`, the hook, session start, `fetch`), says how long that check took where it ran: the
   result's `durationMs`, under its repository and check name. This machine keeps, for each server,
   repository and check, the figure of the newest lookup that said one, the shortest when one lookup
   says several, in `<cache dir>/checks/told-<id>.json` (`hushrun.check-times/v1`), the id the
   first 32 hex digits of the SHA-256 of the server's URL and the repository: written whole through
   a temporary file and a rename, holding `checks.lock`, and only when a figure is new, differs, or
   was said a day ago. One write per lookup, after its answer is read. Never in CI.
2. **Read when it is used, for 30 days.** A figure counts 30 days after it was said, by this
   machine's clock, decided when the wait is: none is kept as a verdict, and the sweep removes a
   file nobody wrote for 30 days, as it does a check's record.
3. **The budget.** `lookup_wait` takes the figure, `told`, beside `known`. With no time of this
   machine's own, the budget is 100 ms and a twentieth of `told`, as it would be of a time measured
   here; at least a second where another machine may hold a pass (pushed code, or a pass of this
   machine's own the server took), as before; and less than a second, for a short check, on code
   only this machine has. This machine's own time outranks the server's, `HUSHRUN_LOOKUP_WAIT_MS`
   outranks both, L-4's 10 s caps it, and CI waits as it always did. The line names it: `<org>
   didn't answer within <the wait>, as long as a check waits that this machine never ran, by the
   time it takes elsewhere`.
4. **The server may say more: `checkTimes`.** A server may add to a lookup's answer, once for a
   batch, `"checkTimes": {"repository": "<host/owner/name>", "checks": [{"check": "<name>",
   "durationMs": <ms>}, …]}`: for the repository of the result it answers (with no result, the
   repository an agent token is scoped to, or none), each check's shortest `durationMs` among the
   passes the caller may read recorded in the last 30 days, 100 checks at most. The client keeps
   them as it keeps a result's (decision 1), and ignores a check whose name isn't one or a time that
   isn't a whole number above 0. A server without it changes nothing: decision 1 still holds. With
   it, the first check's answer in a fresh sandbox teaches every check's time: in the bench's
   sequence, fmt's answer would have said test takes 217 s.
5. **Nothing else of ADR 0174 changes.** No retry; the request is given up at the wait; a late
   answer is not acted on and not kept; a given-up lookup is not out of reach.

## Why it can't make a run slower than the promise

The wait is still 100 ms and a twentieth of the check's time, now the time it took where it last
ran when this machine never ran it, and it lasts only as long as the answer takes: a server that
answers in 0.4 s costs 0.4 s, as before. For a long check a slow answer may now be waited for
longer than a second, never past 5% of the check's time and 100 ms, nor 10 s. For a short check on
code only this machine has, the wait falls under the second it was. Where another machine may hold
a pass, it never waits less than before.

The figure is another machine's time, not this one's. The shortest recent pass bounds the error
from above: a sandbox twice as fast as CI pays up to 10% of its own time, for its first run only,
since that run writes its own time to the check's record, which outranks the server's from then
on. A fail's time, which can be shorter than a pass's, only shortens the wait.

## What it doesn't fix

A machine that never heard from the server about the repository, whose very first command is the
long check, still waits a second: there is no earlier answer, and a cold start of a few seconds
still costs that run. Session start, `ready`, `fetch` or any earlier check's answer close it with
today's server for the checks they looked up; `checkTimes` closes it for every check of the
repository after the first answer. Keeping instances warm across a deploy (a minimum instance
count, traffic moved only to started instances) is the server's side of the same gap.

## Alternatives considered

- **Running COMMAND while the lookup goes on, and stopping it if a pass arrives.** Rejected in ADR
  0174 again: safe only for a command with no effects.
- **One quick retry when the first failure is a connect timeout.** A cold Cloud Run instance's
  front end accepts the connection and holds the request until the instance starts: what fails is
  a slow answer, not a connect, so a retry would ask the same cold instance again. L-4 already
  retries a dropped connection, a 429 or a 5xx within the wait.
- **Opening the connection while the digest runs.** The run that failed had spent about 60 ms of
  its second before the lookup; overlapping the handshake saves a fraction of that second, against
  a cold start of seconds, and still needs the backend chosen before the repository is read. Left
  for later.
- **A longer first wait for every check this machine never ran.** It breaks the promise for every
  short check on its first run here, to help the long ones.
- **The server's figure in the same answer.** An answer in time decides the run by itself; a late
  one isn't read. Only an earlier answer helps, which is why the figure is kept.
- **Reading a given-up answer in the background while COMMAND runs.** It would keep the check's
  time, but that check is running here, and its record keeps this machine's own time when it ends.
