# 0190. What came of a result, told where a person looks

- **Status:** proposed; built
- **Date:** 2026-12-04
- **Rules:** C-173 changed (telling what came of a result, a refusal for the org's plan), C-143
  (relies on), C-22 (a note per result that waits)
- **Amends:** [0173](0173-a-run-that-ends-before-its-record.md) (what came of a result is told by
  the next run of the same check)

## Context

A run that leaves its record for after it (ADR 0173) ends before the server answers. When the
server then refused the record, or the files changed under the run, ADR 0173 told it only to the
next run of the same check, command, directory and scope that could leave a process behind. In an
agent's session that run may never come: the agent runs another check, pushes, or stops. `hushrun
flush` and the stop hook, which an agent runs at the end, said `1 result refused by the backend`
with no check and no reason. `hushrun ready` said nothing of what still waited on the machine.

The telling itself was a write before the print: `tell` marked the entries told under the lock and
then returned them, so a run that crashed before printing had told nobody, for good.

A refusal for the org's plan (402) is the case that matters most: every later run's record is
refused the same way, but each left its record for after it, so each run said "it is recorded after
this run" and nobody saw the refusal until a later run read it back.

## Decision

1. **Any run tells.** The next `hushrun run` in the same repository, for that server, of any check,
   says what came of each result nobody was told, by its check's name, whether or not it leaves a
   process itself. `hushrun ready` says it in a note. A `hushrun flush` or `hushrun hook stop`
   names each result it settled without the server taking it, and any left untold: `hushrun:
   lint: its last run here passed, and acme didn't record it: <why>`.
2. **Told after it is printed.** Reading what is untold marks nothing. Whoever printed it then
   marks each told, under the outbox's lock, and only an entry that is still the one printed (the
   same body, state and time): a newer result of the same key kept meanwhile stays to tell, and a
   crash between the print and the mark tells it again rather than never.
3. **Given up counts too.** A result that waited 7 days and expired is told like a refused one.
4. **`ready` says what waits.** After its flush, a note per pass or fail of the repository the
   outbox still holds: `unit: its last result here waits on this machine to be sent to acme
   (<last error>)`.
5. **A refusal for the org's plan holds for a while.** A 402 `quota_exceeded` to a record, in a run
   or a flush, leaves a stamp beside the outbox, written whole under its lock, with until when it
   holds: the period's end the server states, or an hour when it states none or one already past.
   One function reads it and says whether it holds now; nothing stores that verdict. While it
   holds, a run records its result itself instead of leaving it, so its own last line says the
   refusal. The next record a server takes removes the stamp.

## Consequences

- An agent hears what came of a check's result in the first run, `ready`, flush or stop hook after
  it, whichever comes first, once.
- A run after a 402 is as slow as one before ADR 0173 while the plan refuses: it waits for its
  record. That is the run that has something to say.
- `hushrun.flush/v1` gains `outcomes`.
