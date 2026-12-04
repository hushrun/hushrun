# 0183. `ready` asks for its checks' results at once

- **Status:** proposed; built
- **Date:** 2026-12-04
- **Rules:** C-12 changed (`POST {base}/v0/lookup`; `POST {base}/v0/results:batch`'s fallback),
  C-22 (relies on)
- **Relies on:** [0172](0172-what-a-run-leaves-for-after-it.md) (results sent several at once)

## Context

`hushrun ready` looks up one key per wrapped check, and so do the pre-push hook, session start
and `hushrun fetch`, which call the same evaluation. Each lookup is a round trip: on a repository
with 16 wrapped checks, a `ready` waited for 16 answers one after another, while the server redid
the caller's checks for every key.

The server now answers `POST {base}/v0/lookup` with `{"keys": [...]}`, 1 to 100 keys, each with
exactly what the `GET` answers that caller, plus its `key`.

## Decision

1. **One request for every check.** `ready` computes every check's key first, asks for all of them
   in `POST {base}/v0/lookup`, in requests of 100 distinct keys, then decides each check in the
   order it always did. No line it prints changes.
2. **One reading of an answer.** Each key's answer in a batch is put in the `GET`'s shape (the
   item without `key`, with the batch's `ciOnly` and `forJob`) and read by the same function that
   reads a `GET`'s answer: the schema, skips answering nothing, `recordedBy`, this machine's own
   pass (C-171), a fetched answer kept (C-144), and what this machine keeps when the server is out
   of reach (C-143). The two can't drift apart.
3. **An older server.** 404 or 405 to the batch, and the process asks each key alone from then on.
   Nothing is said: the answers are the same. Nothing is kept between processes, so a server that
   gains the request is used by the next `ready`.
4. **Where it doesn't batch.** No credential (ADR 0052: the server's limits for those are per key,
   and it refuses the batch), a results directory, and one key: each is asked alone, as before.
5. **Failure.** A batch that fails as a whole (out of reach, 5xx after L-4's retries, 401) fails
   each of its keys as a `GET` that failed so would, with the same words. An answer that doesn't
   name the keys asked, once each and in order, fails each of them.
6. **Sending several results.** Checking the outbox's `POST {base}/v0/results:batch` against the
   server found two rough edges. A batch past the first hundred that the server didn't take (413
   past its limit, or an answer that doesn't read) sent every result alone, the ones the earlier
   requests had settled too; and a server from before the request was asked again by every flush.
   Now only that request's results go alone, and 404 or 405 stops batches for the process.

## Consequences

- `ready`, the pre-push hook, session start and `hushrun fetch` make one request for up to 100
  checks, where they made one per check.
- An older or self-hosted server costs one more request per process, the 404.
- Session start's own lookups, and `hushrun run`'s, still ask one key: a run has one.
