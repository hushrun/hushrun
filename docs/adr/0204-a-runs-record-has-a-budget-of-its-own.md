# 0204. A run's record has a budget of its own

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** L-4 changed; C-14, C-143, C-174 read
- **Relies on:** [0174](0174-a-run-waits-for-its-lookup-only-within-its-budget.md) (the
  lookup's wait inside the budget), [0198](0198-a-large-runs-record-answers-before-its-test-results-are-written.md)
  (a large run's record and the server's time)

## Context

On a Mac, `hushrun run test-macos -- cargo nextest run --workspace --locked --no-tests=pass` on
this repository (about 3,800 tests) said several times in one day `its record is delayed: … the
requests to hushrun's server took longer than this command's 10 s budget`. An earlier look
measured about 1.2 s between the line before the record and that message: the record was given
what was left of the budget, and something before it had spent the rest.

### How the budget works

`hushrun run` opens its server with one budget, 10 s (`results::SERVER_BUDGET`), held by the
HTTP ledger (`runtime::Budget`). Every request the run's process makes through it spends the
time it took, and once the budget is spent every later request fails at once, out of budget. One
budget for the whole run: the outbox's flush before COMMAND (in a run that does its work itself),
the lookup (which C-174 also gives a shorter wait), a reuse plan's lookups and hints, and, after
COMMAND, the record, the suspension of a check's reuse, the hints sent and the flaky lookups. The
build relay is another process with its own client and no budget (ADR 0144): its requests don't
count.

### What was measured

A run on 2026-12-05 with the installed hushrun (0.25.0), in a worktree of this repository, with
`HUSHRUN_LOG=debug` and each line timed from the start (`perl -MTime::HiRes=time …`); request
ends read from the HTTP/2 frames:

| request | sent | answered | took |
|---|---|---|---|
| lookup, `GET {base}/v0/results/{key}` (a new connection) | 0.13 s | 0.70 s | 0.57 s |
| record, `POST {base}/v0/runs/{key}`, 2,005 tests | 455.85 s | 462.18 s | 6.33 s |

The record's 6.33 s: 0.13 s to connect (the connection the lookup opened had closed during the
7 minutes of COMMAND), 0.26 s to send the body, and 5.95 s until the server's answer. Nothing else
of the run's process asked the server: the build relay's 400-odd requests to the shared store
went through its own process. The run said `every test binary runs: reuse would save less than it
costs here` (C-180) and planned nothing; nextest stopped at 2,005 of 3,804 tests on a failure. So
the record had 9.43 s left, needed 6.33, and was recorded.

The runs that were delayed planned their reuse (reuse of `test-macos` is suspended since, and a
run plans nothing while it stands down, so a planned run can't be repeated today). A plan asks,
before COMMAND, through the same budget: the units lookup of every test binary's and test's key,
about 3,950 in one request (`POST {base}/v0/units/lookup`, up to 5,000 keys a page), and the
hints of each system it reads (`POST {base}/v0/units/hints/lookup`, answers of up to 12 MiB). The
server's time for each grows with what it reads, as the record's does with what it writes. With
the lookup's half second, those requests, minutes before the record, left it about 1.2 s.

A second finding: the record alone of a whole run is near the budget. 5.95 s of server time for
2,005 tests (about 2,150 units: 2.8 ms a unit) is about 11 s for 3,950 units. ADR 0198's server
half answers a run of more than 250 units before it writes them, in about what a result alone
takes; an answer after 5.95 s is a server that wrote them first, so that half wasn't what
answered here.

## Decision

1. **Two waits, two budgets.** The budget is for what a person waits for: COMMAND's minutes
   separate what they wait for before it starts from what they wait for after it ends. When
   COMMAND exits, `hushrun run` starts the budget over (`Backend::command_ended`, which calls
   `HttpLedger::renew_budget`): the record and everything after it (suspensions, hints sent,
   flaky lookups) have the whole 10 s, whatever the outbox's flush, the lookup and a plan's
   lookups and hints took. Each start of COMMAND (C-32's second start too) ends with it. Before
   COMMAND nothing changes: the lookup still waits as C-174 says, inside the first 10 s.
2. **One place.** The budget is one value in the ledger's runtime (`Budget`), and `renew_budget`
   is the one move that resets what it spent; a request on the way when it is called keeps the
   time it was given.

## Consequences

- A large run's record is no longer delayed by requests made before COMMAND: the run above, with a
  plan's requests that took 9 s, would have recorded in the same 6.33 s.
- The most hushrun's requests add to a run is 10 s before COMMAND and 10 s after it, where it was
  10 s in all. The second 10 s was spent before only by a record that got the leftover and was
  delayed for it; a person waits at most as long for the record as for the lookup.
- A record that takes longer than 10 s by itself is still delayed and kept in the outbox with its
  test results (ADR 0198): about 3,950 units against a server that writes them before answering.
  ADR 0198's server half removes that; this change doesn't.
- `hushrun flush --detached` and `hushrun ready` are processes of their own with their own budget,
  as before.

## Alternatives considered

- **Leave the lookup out of the budget.** The lookup was half a second here; the plan's lookups
  and hints and a flush would still spend the record's time.
- **A budget for the record alone, sized by its units.** It answers the second finding rather
  than the first, and a server's time per unit is what ADR 0198 changes; one rule a person can
  state ("10 s before, 10 s after") is easier to hold.
- **Bound each earlier request.** A plan's requests already stop at the budget; shortening them
  would lose reuse to save time the record shouldn't have shared in the first place.
