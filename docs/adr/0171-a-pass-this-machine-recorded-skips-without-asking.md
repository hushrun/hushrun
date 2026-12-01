# 0171. A pass this machine recorded skips without asking

- **Status:** proposed; built
- **Date:** 2026-12-01
- **Rules:** C-171 new; C-10 and C-12 changed (a run may decide without a lookup; what a lookup's
  answer also does)
- **Amends:** [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md) (what this machine
  keeps of its own results)

## Context

With results on a server, every `hushrun run` asked it before deciding, a pass included: a skip
cost a lookup and a record, each a few tenths of a second from a laptop, so a skip that takes
0.1 s on this machine's own directory took 0.6 to 0.8 s. An agent that runs a repository's 19
checks again on code it just passed waited about 12 s for answers it already had: the passes were
its own, recorded a moment before.

C-10 says the newest result for a key decides. Asking every time is what makes "newest" true the
moment a run decides: a fail another machine recorded on the same files, a second ago, runs the
check here. Not asking gives that up for a while. The question is how much, for whom, and what it
buys.

## Decision

1. **Only this machine's own pass.** When the server takes (2xx) a pass this machine sent, the run
   or the flush that sent it keeps the pass in `<cache dir>/passes/<key>-<server>.json`. Nothing
   else makes an entry: not a pass CI or another machine recorded (a lookup's answer is never
   kept for this), not a pass that still waits in the outbox, not one the server refused, not a
   run that didn't count. So a run never skips, unasked, code this machine didn't itself pass and
   have counted.
2. **One state, one function.** `trusted`, or `contested`. Every lookup's answer, whoever asked
   (`run`, `ready`, the hook, `fetch`, the refresh), is given to the one function that moves the
   state: a pass checks the entry again; a fail, no result, or an answer from CI's results only
   contests it, and so does a fail this machine records. Contested stays contested until this
   machine passes the key again. The entry moves only for a request sent after it was recorded,
   under its lock, so a late answer never undoes a newer run.
3. **A window, judged when read.** A trusted entry skips only within 10 minutes of the last
   request whose answer left it trusted: the record itself, or a lookup. Past that, the run asks,
   as before; a pass in the answer starts the window again. No verdict is stored: the time is
   compared when the entry is read, by this machine's clock.
4. **A refresh after the skip.** Where a run may leave a process behind
   ([ADR 0172](0172-what-a-run-leaves-for-after-it.md)), the skip starts one that asks the server
   for the key. So in practice the entry is as old as the last skip, not 10 minutes. Where it may
   not, or the process dies, item 3 alone bounds it: nothing depends on the refresh.
5. **The line says which skip it was:** `…; skipped on this machine's own pass, without asking
   <org>`, so a person or an agent who reads it knows the server wasn't asked.
6. **Never where the answer must be fresh.** In CI a run asks, always: nothing a runner keeps
   answers anything there (ADR 0067), and what CI skips on is unchanged. `hushrun ready`,
   `--strict`, the pre-push hook, `hushrun why` and `hushrun fetch` ask the server whatever this
   machine keeps: what tells a person the code is ready is never an entry. `--force` asks. An
   entry answers only the credential that recorded it, the same kind and whose, as the outbox
   sends only as who wrote (C-143).
7. **Where CI reuses only CI's results,** a pass recorded here isn't one CI skips on. A server
   tells that setting only to a lookup that asks what CI would find (`?as=ci`), as `hushrun ready`
   does; such an answer contests the entry. A machine that never runs `ready` there isn't told,
   and skips on its own pass as it did when it asked: the server answered its own pass to it
   then too.
8. **The skip's record waits** when a process is left behind (ADR 0172), and also in a hosted
   sandbox when `HUSHRUN_DETACH` is unset: the pass is already on the server, and waiting to
   record how long the skip saved is the time an agent spends between checks. `hushrun flush`,
   `hushrun ready` and the stop hook send it. `hushrun run` still sends a pass or a fail that
   waited, and leaves the skip. A skip is not kept in place of a pass or a fail already in the
   outbox, pending, sent or refused: that entry stays, so a lookup still finds it while the
   server is out of reach, and where it is already sent or refused the run records the skip.
   `HUSHRUN_DETACH=off` records the skip before the run returns.

### Why 10 minutes

The window is how long a fail recorded elsewhere on the same key can stay unseen by this
machine's runs when no refresh runs. It has to cover what the rule is for, and no more:

- What it is for: the same code run again soon. An agent runs the checks, then `hushrun ready`
  prints them and it runs them again; a person runs `npm test`, then the pre-commit hook does.
  Those are seconds to minutes apart.
- What bounds it from above: a fail on the same key from elsewhere means the check is flaky or
  depends on its machine. This machine learns of it at its next `hushrun ready`, which it runs
  before every push; 10 minutes is shorter than most sessions between two pushes, so the run that
  matters is rarely the one that finds out.
- Nothing is known yet of whether a dashboard may withdraw a pass. If it may, the window is how
  long a withdrawn pass still skips here; an hour, the most the variable allows, would be too
  long to default to.

`HUSHRUN_OWN_PASS_SECONDS` sets another length, 3,600 at most; 0 turns the rule off, and every
run asks.

## What is given up

- A fail that CI or another machine records for a key this machine passed isn't seen by this
  machine's `hushrun run` until the refresh answers (about a second after the next skip), or the
  window ends, or `hushrun ready` runs. Until then the check skips here where C-10 alone would
  have run it. It never skips in CI, and never tells a person the code is ready.
- G13's "it may be flaky" line needs the newest result; a run that skips on its own pass prints
  none, since it ran nothing.
- One more kind of file in the cache directory, removed 7 days after its pass.

## Why CI is unaffected

Entries are neither written nor read in CI, by the same test every other part of hushrun uses
for CI (§11.2). A CI job's lookup goes to the server with its job and variant, and the server's
answer alone decides, as C-10 says. What a laptop's or an agent's pass means to CI is what the
server holds, which this changes nothing of: the pass is recorded as before, and so is the skip.

## Alternatives considered

- **Trust any pass a lookup answered, for a while.** That would cover CI's passes too, with no
  request on the second run. It is step G of the design (one lookup for all checks, trusted for
  a short time), and wider: this machine can't tell how such a pass came to be, and the server's
  rules (a job's own pass, CI's results only) would have to be applied here from a kept answer.
  Left for its own decision.
- **Racing the lookup against COMMAND** and killing COMMAND when a pass arrives: only safe for a
  command with no effects.
- **No window, only the refresh.** A sandbox that kills the refresh would then never ask again.
- **Trusting a pass that waits in the outbox.** The server hasn't taken it, and may refuse it
  (the plan's limit, another repository's token): the run wouldn't have counted. C-143 already
  reads such a pass while the server is out of reach, and only then.
