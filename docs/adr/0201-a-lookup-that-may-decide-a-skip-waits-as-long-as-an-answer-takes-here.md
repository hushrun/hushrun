# 0201. A lookup that may decide a skip waits as long as an answer takes here

- **Status:** proposed; the CLI built, the server's `checkTimes` changed with it
- **Date:** 2026-12-05
- **Rules:** C-201 new; C-174 changed (the least a lookup that may decide a skip waits); C-194
  changed (the longest figure of one lookup); C-12 changed (`checkTimes` says the longest pass);
  B-25 read (a lookup given up says nothing of sharing: `open` says, as
  [0202](0202-reads-from-a-sandbox-whose-network-adds-the-credential.md) decides)
- **Amends:** [0194](0194-a-check-never-run-here-waits-by-its-time-elsewhere.md) (decisions 1, 3
  and 4), [0174](0174-a-run-waits-for-its-lookup-only-within-its-budget.md) (decision 2)

## Context

hushrun 0.25.1 shipped ADR 0194: a check this machine never ran waits for its lookup 100 ms and a
twentieth of how long a server said it takes, at least a second where another machine may hold a
pass. Measured the same day in cloud sandboxes on mdBook, from one image (sha256:a3581e08…, baked
by 0.25.1), with only the checks' CLI changing:

| | 0.25.0 checks | 0.25.1 checks |
|---|---|---|
| Claude, a task already green | fmt, clippy skip | fmt ran 8.8 s, clippy ran 50.9 s: `didn't answer within 945 ms` / `949 ms` |
| Cursor, a task's clippy | waited ~1 s | `didn't answer within 114 ms`; no `build:` line at all (0.25.0: 253 of 328 crates reused) |
| Cursor, a task's test build | 234 of 296 reused | 176 of 296, 120 built |
| Antigravity, a task's test build | 244 of 296 reused, 130 s | 215 of 296, 193 s |

Two causes.

**The figure was the wrong machine's.** The server's figure, and the `durationMs` of the pass a
lookup answers, were the last passes recorded on a Mac with a warm cargo cache: fmt 0.2 s, clippy
1 s, test 6 to 12 s. The same checks run here for the first time take 0.9 to 8.8 s (fmt), 9.7 to
64 s (clippy) and 35 to 217 s (test): 40 to 50 times longer. A machine that never ran a check is
cold for it, so the warmest run anywhere is the worst estimate of its time here. ADR 0194 also
let a check never run here wait under a second on code no remote has (clippy's 114 ms: 100 ms and
a twentieth of 1 s, less 6 ms spent and 30), on the reasoning that nobody else can hold a pass of
that code. In a bench, and among agents, that isn't so: two sandboxes given the same task make the
same edit.

**The floor was a guess at the network.** ADR 0174's second was "what a server across the
internet usually answers within". Claude's 945 ms was that second less what the run had spent: the
code was pushed, and the floor held, and the answer still came later. A new process pays the name,
the TCP connection, TLS, and in Claude Code on the web an egress proxy, before the server reads a
byte. Measured from a Mac with curl, five fresh requests to the backend: name 4 to 112 ms,
connection +60 to 80 ms, TLS +70 to 100 ms, first byte at 270 to 420 ms. `hushrun run`'s own warm
lookup there takes 160 to 220 ms. In the sandboxes the first request of a process takes more than
a second (every 945 to 949 ms wait there was given up; Antigravity gave up 908 ms under 0.25.0).

**And a lookup given up took build reuse with it.** The build layer learns whether the org shares
from the run's lookup answer (`Hushrun-Build: on`, B-25). A lookup given up for its wait has no
answer, so the run counted the org as not sharing: no relay, so no shared store, and the baked
store vouched for by nobody (vouching itself has no time limit, ADR 0144; it was never asked). In
an agent's sandbox no sharing also means no reuse at all (B-25's table: "an agent token in a
sandbox, otherwise: off"), hence Cursor's clippy with no `build:` line; the test builds kept the
image's signed blocks and lost the shared store's (the ~45 build scripts and proc macros Cursor's
glibc keys, and Antigravity's test programs). The coupling is as old as ADR 0174; ADR 0194's
shorter waits made it bite. It isn't ADR 0192's new `profile-dir` root: the 0.25.0 checks, keying
compiles the old way, reused *more* of a store 0.25.1 baked. Reproduced: a person's run whose
lookup is given up at 300 ms built both crates with no `open` request (the new test below).

## Decision

1. **The server says each check's longest recent pass.** `checkTimes`' `durationMs` is the
   longest pass of the last 30 days the caller may read, not the shortest: the same rows, the same
   index (it holds `duration_ms`), the same cost. A first run here is a cold run, and the longest
   pass is the nearest recorded one; the cap below bounds an outlier. Same shape: a released CLI
   reads it as a figure.
2. **The client keeps the longest figure of one lookup.** Where one lookup says a check's time
   twice (the pass it answers and `checkTimes`), the longer is kept, so the server's robust figure
   wins over the warm pass it happens to answer. The newest lookup still replaces an older one.
3. **A lookup that may decide a skip waits at least as long as an answer takes here.** hushrun
   keeps, per server, how long the process's first answered request took, from when it was sent
   until its answer was read (C-201): what the next process will pay for its lookup, the name,
   connection, TLS and proxy included. A lookup that may decide a skip (a check this machine never
   ran, and code another machine may have passed) waits at least 1 s, or twice that time, up to
   3 s. The line says `as long as a check waits by how long its last answer here took` when that
   decided it.
4. **A check never run here never waits under that least, wherever its code is.** ADR 0194's
   sub-second wait on code no remote has is undone: such a check waits as in 0.25.0, or longer.
   A check this machine ran keeps ADR 0174's budget on code only it has.
5. **A lookup given up says nothing of sharing: `open` says.** That is
   [ADR 0202](0202-reads-from-a-sandbox-whose-network-adds-the-credential.md)'s decision 1, made
   the same day for the same coupling, and this ADR relies on it rather than deciding it twice:
   outside CI, a run whose lookup gave no answer by the time its build session begins lets `open`
   say whether the org shares, as a run with no lookup does (B-25). Decisions 3 and 4 make a lookup
   given up rarer; they don't make it impossible (a server slower than 3 s, the first process of a
   sandbox that heard nothing yet), and then `open` answers as the run begins. This ADR keeps no
   word of the server's on sharing (see Alternatives).

Where it lives: `<cache dir>/checks/heard-<id>.json` (`hushrun.server-heard/v1`), the id over the
server's URL, written whole through a temporary file and a rename under `checks.lock`, only when
an answer's time moved a quarter or more or is an hour old; an answer's time counts a day (a laptop
moves, a sandbox lives hours), decided when read. Never in CI.

## The numbers

| Wait for | before (0.25.1) | after |
|---|---|---|
| fmt never run here, laptop (answers 0.3 to 0.42 s) | 1 s pushed, 0.11 s not | 1 s (twice 0.42 s is less) |
| fmt never run here, sandbox answering in 1.2 s | 0.95 s, given up | 2.4 s; skips |
| clippy never run here, unpushed, sandbox | 0.11 s, given up | 2.6 s by the server's 50.9 s, or 2.4 s by the answer; skips |
| test never run here | 10 s (L-4) by 217 s | the same |
| a check ran here, unpushed | 100 ms + 5% | the same |
| server holds every lookup (never answers) | 1 s | 1 s on a laptop, up to 3 s where answers take 1.5 s or more |

- **Twice**: five fresh requests from the Mac spread 270 to 420 ms, 1.55 times; twice covers that
  spread on a network that doesn't change between two processes a minute apart.
- **At most 3 s**: twice a sandbox's 1.2 to 1.5 s first answer. A server slower than 3 s is a cold
  start (seconds after a deploy, as one Antigravity run met), where a long check waits by its own 5% up to
  L-4's 10 s and a short one runs: paying more than 3 s on every short check whenever the server is
  slow, to save a check of a few seconds, isn't the trade.
- **What it costs**: an answer that comes costs what it takes, as before. Only a server that
  doesn't answer within the wait costs the whole wait: up to 3 s instead of 1 s, per check that may
  decide a skip, on a machine whose answers already take 1.5 s or more. On a laptop, nothing
  changes.

## Why the promise still holds

ADR 0174's promise is 100 ms and 5% of the check's time *here*. For a check this machine never ran
nothing measured here says what that is; the run is a first run, cold, and the figures above put
its time at 40 to 50 times the warm Mac's. Waiting 2.4 s for clippy whose cold run is 50 s is
under 5%; for fmt at 8.8 s it is 27%, paid only when the server is that slow, once per sandbox
(the run writes its own time, which outranks the server's from then on). Waiting less there threw
away a skip worth the whole check, the cost the promise exists to keep down.

## Alternatives considered

- **Racing: start COMMAND at once, keep the lookup going, and stop COMMAND if a pass of this exact
  code arrives first.** It would make the wait 0 and keep every skip a lookup answers before the
  check ends. Rejected, as ADR 0174 and 0194 did, now with the cases worked through:
  - Stopping a command midway is sound only if every effect it has is one an interruption
    leaves whole. hushrun can't establish that for any check it wraps. `cargo clippy`, `cargo
    test` and `cargo build` are interruptible for cargo's own state, but they run build scripts
    and proc macros (code generated into `src/` by some, a `.snap.new` written by snapshot tests,
    fixtures a test creates in the checkout and removes at its end), and a toolchain file makes the
    first `cargo fmt` in a sandbox install rustfmt through rustup (part of fmt's 8.8 s there),
    which a stop could leave half done. A file a stopped check leaves in the checkout also changes
    the next check's key.
  - `tests: reuse` records which test files passed (C-32): a stopped run would have to drop what
    its adapter observed, and its plan's requests would race the stop.
  - COMMAND's output is already on the terminal, read by an agent as the check's own; a skip line
    after half a clippy run, exit 0, is a verdict the output contradicts.
  - The build layer's relay, its uploads (B-26) and its manifest (B-63) would end mid-write;
    stopping a process group also needs COMMAND in a group of its own, which takes the terminal's
    Ctrl-C and job control from it.
  - Sound only for a command with no effect outside caches that tolerate a stop and no code of the
    repository's own running in it (`cargo fmt --check` with the toolchain installed, `tsc
    --noEmit`): checks that take a second or two, where the wait above already is the answer's
    time. Where racing would pay (long builds and tests) it is least sound.
- **The server's 90th percentile instead of the longest.** With the few passes a repository
  records of a check in 30 days, it is the longest; with many, it is a warm laptop's. The cap
  bounds an outlier, and the figure is read only until this machine runs the check once.
- **Opening the connection while the digest runs.** It saves the digest's 30 to 60 ms of a
  1 s-plus first request. Still left for later.
- **Counting the wait only once the connection is up.** reqwest doesn't say when TLS completed,
  and a server that accepts and never answers would still cost the whole wait; the time of the last
  first answer here measures the same thing, before the request.
- **Keeping what the server's last lookup answer here said of sharing, and letting it stand when
  a lookup is given up** (this ADR's first draft: a `sharing` word in `heard-<id>.json`, read for
  30 days). It would let a sandbox that heard "shares" in an earlier run start its relay without
  waiting for `open`. Dropped for ADR 0202's decision 1, which asks `open` whenever this run heard
  nothing: `open` is the server's word now, where a kept word can be a month old and outlive the
  org's turning sharing off; the first run in a new sandbox, the case measured above (Cursor's
  clippy), has nothing kept yet; and a run that kept a word asks `open` all the same, which decides.
  What it costs: a run in a sandbox whose lookup was given up waits for `open` before COMMAND, as a
  run with no lookup does there (B-25), for as long as `open` takes to answer or fail; a person's
  run never waits for it.
