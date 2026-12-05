# 0198. A large run's record answers before its test results are written

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** C-143 changed (an outbox entry keeps a run's test results); results-v0 §3 (cloud
  `docs/contracts/results-v0.md`, `POST {base}/v0/runs/{key}`: answered before the unit results
  are written)
- **Relies on:** [0069](0069-test-files-reused.md) (a run's test results go with
  it), [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md) (the outbox)

## Context

On a Mac, `hushrun run test-macos -- cargo nextest run --workspace --locked --no-tests=pass` on
this repository (3,780 tests in 153 binaries) ended three times in one day with `its record is
delayed: … the requests to hushrun's server took longer than this command's 10 s budget`. Smaller
checks recorded fine, and `hushrun ready` later sent the delayed result in a moment.

What was measured on 2026-12-05:

- **One request.** The record is one `POST {base}/v0/runs/{key}`: the result and one entry per test
  binary and per test, about 115 bytes each. Nothing is sent per unit, and the record waits on no
  upload.
- **Not the bytes.** From the same Mac, 450 KB reaches Cloudflare's edge in 0.11 s (4 MB/s up),
  and 1.4 MB in 0.21 s. A run of 3,930 units is about 450 KB.
- **The server's time grows with the units.** A run that ran 1,205 tests (about 1,358 units)
  took 5.0 s from `POST` to its answer; `fmt`'s `POST {base}/v0/results/{key}` from the same
  checkout took 0.42 s, connection included: about 3.4 ms a unit. A later run of all 3,782 tests
  (about 3,935 units) took 7.2 s from its last line before the request to its answer, and was
  recorded, within the budget only because its lookup had spent little: 1.8 ms a unit. So 3,930
  units take 7 to 13 s, as busy as the database is.
- **Why.** The server writes each unit as a row of `unit_results`, which is in two indexes led by
  the unit's key, a hash: `(org_id, key, run_id DESC)` and `(org_id, key, last_used_at DESC)`.
  Random keys put each row on its own leaf page of each. On a local Postgres with 5,000,000 rows,
  after a checkpoint, inserting 3,930 dirtied 7,825 pages, read 10,216 that weren't in shared
  buffers, and wrote 59.7 MB of WAL (7,684 full-page images); 1,358 dirtied 2,742 and wrote
  20.9 MB. A laptop's SSD does that in 120 ms. hushrun's database, a shared Cloud SQL instance,
  takes seconds.

A delayed record lost more than time: the run gave up the request and kept the result alone in
the outbox, so the test results of all 3,930 units were never recorded, and the next machine could
reuse none of them. And a run's request that the server failed with a 5xx after L-4's retries
wasn't kept at all (`couldn't be recorded`), where a result alone that got the same answer was.

Compressing the body (cloud `docs/plans/faster-lookups-and-smaller-uploads.md`, part B) would save
about 0.06 s here: the bytes aren't what takes the time.

## Decision

1. **The server answers before it writes the unit rows.** In the request's transaction it keeps
   the run's units in one row of a new `run_unit_batches`, `pending`, whose arrays cost their bytes
   and no index page of `unit_results`: 45 pages dirtied and 0.3 MB of WAL for the 3,930 above.
   One function writes a pending batch to `unit_results`, notes the flakes they prove, and moves
   the batch to `written` in the same transaction, holding its row, guarded by the state in the
   statement, so two writers write it once and a failed write leaves it pending. The request calls
   it before answering for a run of 250 units or fewer, so a lookup right after finds them, as
   before; for a larger run it starts it after answering. The scheduler's tick, every minute,
   writes whatever is still pending: an instance that stopped after the answer, a write that
   failed.
2. **What the answer tells is unchanged.** The request still notes the flakes the run's fails and
   retried units prove, which its `flaky` answer counts. What its passes prove of other runs'
   fails is noted when its rows are written; noting is idempotent, so the request's notes are
   kept once.
3. **The rows are used when the run was recorded.** `last_used_at` is the run's `created_at`
   however much later the row is written, so retention (S5) counts from the run.
4. **A delayed run keeps its test results** (C-143). An outbox entry gains `units`, as the run's
   body carries them, left out when there are none. A run's request that doesn't reach the server,
   or that it fails with a 5xx or 408 after L-4's retries, is kept with them, as a result alone
   is. A flush sends such an entry as the run would have, `POST {base}/v0/runs/{key}` with its
   units, on its first 2 tries; an answer other than 2xx, 5xx, 408 or 429 (404 or 405 from a
   server without test results, an older server's limits), and every try after those 2, sends the
   result alone. A server from before decision 1 can take longer than a flush's budget for a
   large run, and its result is never held back by its units for more than 2 tries.

## Consequences

- A run's record costs the server about the same whatever its units: from the Mac above, a run
  of 3,930 units should take about what a result alone takes plus its upload, about 0.5 s, where
  it took 7 to 13 s. Measured on the database's work, not yet on hushrun's server: it is deployed
  with this.
- A large run's units answer lookups up to a minute after its answer, usually at once. A lookup
  in between finds the key's earlier results, as it would have a moment before the run.
- The contract is unchanged for clients: an older CLI gets the same answers sooner. A newer CLI
  against an older server records as before; its delayed runs keep their units, and send them
  for 2 tries.
- An outbox entry can be as large as its run's body, up to 8 MiB. An older CLI reading one
  ignores `units` and sends the result alone, as it did.
- `run_unit_batches` keeps one small row per run that sent units after they are written: the state
  and when it was written.
