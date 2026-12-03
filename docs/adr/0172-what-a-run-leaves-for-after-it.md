# 0172. What a run leaves for after it

- **Status:** proposed; built
- **Date:** 2026-12-01
- **Rules:** C-172 new; relies on C-143 and C-171
- **Amends:** [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md) (when a result is sent)

## Context

A skip that already knows the answer from this machine's own pass (ADR 0171) still waited on the
record of that skip, a few tenths of a second, and on the refresh that asks whether a newer fail
exists. An agent that runs a repository's checks again paid that on every check. In a hosted
sandbox nothing was known about whether a process left behind outlives the tool call that started
it, so the run did the work itself.

Cursor's cloud agents, which are also what the Grok dashboard starts, already run `hushrun flush`
from the stop hook. A skip that waits in the outbox until that hook, or until `hushrun ready`,
costs the agent nothing while it is still working.

## Decision

1. **Where a process left behind finishes.** Outside CI, on Linux or macOS, and not in a hosted
   platform's sandbox, a run may start `hushrun flush --detached`. It sends the outbox, then asks
   the server about each key the run skipped on its own pass. It holds none of the run's output,
   is in its own process group, and ends itself after 30 seconds. What it doesn't finish stays in
   the outbox for the next run, `hushrun ready` or `hushrun flush`.
2. **Where it may not.** In CI and on Windows the run does that work itself, whatever
   `HUSHRUN_DETACH` says. In a hosted sandbox it does too, unless `HUSHRUN_DETACH=on`: nothing
   here says the platform keeps a child after the tool call. A skip's record is the exception
   (C-171): with `HUSHRUN_DETACH` unset it waits in the outbox, and the stop hook or `hushrun
   ready` sends it. The run returns without it.
3. **`HUSHRUN_DETACH=off`** keeps the work in the run, a hosted sandbox included, so the skip is
   recorded before the run returns. `on`, `1` and `true` are on; `off`, `0` and `false` are off.

4. **Nothing is sent between a person and COMMAND.** Where a run leaves a process behind, it no
   longer sends what waited in the outbox before it decides: the process does, after the run,
   when something waited before the run or the run kept a skip. The run's line `sent <n> results
   that waited on this machine` is said only where the run still sends them itself.
5. **A flush has its own lock.** One flush runs at a time, holding `flush.lock`. It takes
   `outbox.lock` only to settle an entry, never across a request, and settles an entry only if it
   is still the one it sent. So a run that keeps a result never waits for the process another
   run left, and a newer result kept during a flush stays pending. `hushrun ready` and `hushrun
   flush` wait up to 35 s for a flush under way, since what they say next is about what was
   sent; a run never waits.
6. **Skips go together.** A flush sends the pending skips last, and more than one in one
   request, `POST {base}/v0/results:batch`: each result as its own text, signed as it would be
   alone, answered with the status it would get alone. A server from before it answers 404 or
   405, and each skip goes alone. The same caller's result of the same key and body is taken
   once, as before, so a flush that didn't see its answer sends again safely.
7. **What the server took doesn't stay in the outbox.** A sent skip answers nothing, and a sent
   pass is this machine's own pass (C-171), which a lookup out of reach now reads: both entries
   are removed when they settle, so the outbox holds what waits, a refusal, or a fail, and a run
   reads few files to know whether anything waits.

## What is given up

A sandbox that never runs the stop hook, `hushrun flush` or `hushrun ready` doesn't record the
skip. The pass is already recorded. What is lost is the time the skip saved, which is usage, and
the refresh, which `hushrun ready` does when the agent asks whether the code is ready.

## Alternatives considered

- **Leaving the process behind in every sandbox.** Faster when the platform keeps it, and a silent
  loss of the refresh when the platform kills it. The outbox already covers the skip; the refresh
  can wait for `hushrun ready`.
- **Recording the skip in the run, in the sandbox.** That is today's cost: one request per check
  on the path the agent is waiting on.
