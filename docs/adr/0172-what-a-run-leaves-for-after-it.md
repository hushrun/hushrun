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
