# 0189. An audit drawn unit by unit

- **Status:** proposed; built
- **Date:** 2026-12-04
- **Rules:** C-34 changed (audit runs), C-39 changed (audits of tests)
- **Amends:** [0069](0069-test-files-reused.md) (decision 6),
  [0080](0080-a-test-as-the-unit.md) (decision 6)

## Context

With `tests: reuse`, a run audits some of the units it could reuse: it runs them anyway, so that
what an adapter can't see (a file outside the scope, the environment, the clock) is caught now and
then. ADR 0069 ran 2% of them, rounded up and at least one, those whose SHA-256 of their key and
the run's start was lowest.

The floor of one is the whole audit for a small set, and it isn't 2% of anything. A check with two
units it could reuse re-ran one of them on every run: half its saving, every time. Measured on a
Rust workspace whose core edit left two cheap binaries to reuse, the audit's one wiped out the
saving; on a leaf edit, one run in five drew a slow binary and lost all of it (ADR 0180).

## Decision

1. **Each unit is drawn on its own.** A unit that could be reused runs anyway when its draw falls
   under 2%: the draw is the SHA-256 of `<key hex>\n<the run's start, RFC 3339>`, as before, and it
   falls under 2% when its first eight bytes, read as a big-endian number, are below a fiftieth of
   2⁶⁴ − 1. Nobody picks: the key holds what the unit read, and the start is the run's own. About
   2% of the units run anyway, and a run with few units often runs none.
2. **The same for tests** (C-39): each test the plan could leave out is drawn the same way, a test
   of a file reused whole with the SHA-256 of `<its file's key hex>\n<its id>` as its key, and a
   test file whose tests aren't known is drawn whole beside them.
3. **One function decides,** `units::audited`, which the plan, the second tier and `hushrun
   ready`'s preview call. `hushrun why` says the chance, not a count: `each test file that could be
   reused runs anyway in 2% of runs`.
4. **hushrun's own tests keep the old rule on request.** About a hundred assertions in thirty test
   files count what a run runs, and the old rule made that count known. They ask for it with
   `HUSHRUN_TEST_AUDIT=at-least-one`, which the binary reads in a debug build only, and the
   in-process harness passes it as the plan's `audit`. A release build always draws unit by unit,
   whatever the variable says. The rule itself is tested on its own: over 1,000 starts with two
   units, about 2% of the draws audit.

## Consequences

- A check with a few units it could reuse keeps the saving of all of them on most runs.
- A wrong reuse on a small check is caught less often: a check with one unit that could be reused
  audits it on one run in fifty, where it used to audit it on every run, and so never reused it.
  The audit's purpose (C-34's limits) is met by every check's runs over time, not by each run.
- The count `hushrun ready` previews for a run's audit is now one draw at the time of `ready`, not
  the count the run will make.
