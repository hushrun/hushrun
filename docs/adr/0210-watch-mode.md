# 0210. Watch mode: every check runs, and says what it would have skipped

- **Status:** proposed; built
- **Date:** 2026-12-15
- **Rules:** C-210 (new); C-12, C-14, C-19, C-171 changed
- **Read with:** [0032](0032-quota-refusals-fail-open.md),
  [0062](0062-no-stages.md), [0171](0171-a-pass-this-machine-recorded-skips-without-asking.md)

## Context

hushrun's hosted service now prices by team size: each plan is for a number of people, checks are
unlimited, and nothing is ever refused for the plan. A team that is new to hushrun often wants to
see what it would skip before it lets it skip anything. So the server has a **watch mode**, which
an owner or admin turns on for the whole org or for one repository, and which a new paid org
starts with for two weeks. It is the server's, never `hushrun.yaml`'s, so a pull request can't
change it.

While a repository is watched, the server answers a lookup (C-12) with no result:
`{"result": null, "watch": true, "wouldReuse": <the result it would have answered>}`, and
`"watch": true` on a lookup of several keys. Every hushrun runs the check, as for any answer with
no result. A pass or a fail recorded while watched, that a reuse would have skipped, is counted as
time watch mode would have saved.

What older CLIs get wrong, or don't say:

- The run says `no pass yet for this exact code`, which isn't so: a pass is there, and watch mode
  is why it runs.
- The server can tell a run that would have skipped only by looking for a pass itself; the run
  can't say it ran for watch mode.
- **This machine's own pass (C-171) still skips.** A pass this machine records while watched is
  trusted, and for 10 minutes the same code skips without asking: watch mode is never heard.

And `hushrun repository usage` says `limit none` for a plan with no limit, and nothing of the
people the plan counts, what skips saved, or watch mode.

## Decision

1. **A lookup reads `watch` and `wouldReuse`.** `Latest` gains `watch` and `would_reuse`, read
   like `result`. With `watch`, `result` is none whatever the answer holds, so nothing anywhere
   skips on it; `"watch": true` on a lookup of several keys holds for each, as `ciOnly` does.
2. **A run says what it would have skipped.** When the lookup says `watch` and what would have
   been reused is a pass that counts in the job (C-10), the run says
   `<NAME> running: would have skipped: this exact code passed <where> <when> (saves <time>);
   watch mode is on for <repository>` and records `ranAnyway: "watch"`, the result that decided
   the flaky check (C-14) being that pass. Any other answer is said as it is without watch mode.
3. **No own pass skips while watched.** Every lookup's answer read outside CI tells one function,
   `passes::hear`, whether watch mode is on, for the repository the lookup named, else the one of
   what would have been reused. It is kept in `<cache dir>/passes/watch-<server>.json`
   (`hushrun.own-pass-watch/v1`), each repository's newest answer by when its request was sent, so
   an answer that comes back late changes nothing. A server that never says `watch` writes nothing.
   A trusted own pass (C-171) skips only while the newest answer for its repository, and for no
   repository named, didn't say watch mode is on. A watched answer contests an entry too. The pass
   recorded while watched is still this machine's own: once a lookup says watch mode is off, it
   skips again.
4. **`hushrun ready` reads what would have been reused** (C-22): a pass its jobs take is `ci`,
   since CI runs every check while watched and a run here changes nothing there; anything else is
   as without watch mode.
5. **`repository usage` says what a server priced by team size sends** (C-19): `plan Small · 4 of
   5 people (active in the last 30 days)`, and where that leaves the org past the plan's size;
   `saved 41 h 20 min this period; $14.88 of CI at $0.006/min`, and what watch mode says skips
   would have saved; `watch on for <repository> (until <day>): every check runs`. The `limit` line
   is written only when the server sends a limit. It asks with `?repository=`, so watch mode is
   this repository's. The JSON (`hushrun.repository.usage/v1`) gains `people` (without the
   server's list of who), `savings` and `watching`, each left out when the server doesn't send
   it: fields are only ever added.
6. **402 stays.** ADR 0032's handling of a refusal for the org's plan is kept, for servers that
   still send it, and older ones.

## Consequences

- An org's watch mode is heard from the first lookup. A repository's own is heard from a lookup
  that names it (CI's, a scoped agent's) or that finds a result of it. On a laptop, whose lookups
  name no repository, a repository watched on its own is heard once a result of the key exists: a
  check this machine passes for the first time under it may skip once on its own pass, until the
  refresh that skip leaves (C-172) asks, hears it, and contests the pass.
- A record says why it ran: the server counts what watch mode would have saved from it, and from
  its own look at the newest pass for an older CLI.
- One more small file a server in the cache directory. A flush's prune leaves it.
