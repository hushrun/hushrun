# Changelog

All notable changes to the hushrun CLI, whose releases read this file. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the CLI follows [Semantic Versioning](https://semver.org/). Contract changes (JSON outputs, exit
codes, environment variables, event formats, the ledger layout) are listed first in each release.

## [Unreleased]

## [0.28.1] - 2026-12-17

### Fixed

- **`hushrun repeats` no longer counts a skipped step as 2,025 years** (C-211): for some skipped
  steps GitHub writes the start as Go's zero time, `0001-01-01T00:00:00Z`, and each such step
  added its whole span since year 1 to the time not counted. On aya-rs/aya, 52 of them made it
  923 million hours, and coverage 0%. A time of year 1 now reads as no time, for runs, jobs and
  steps, so such a step takes no time.

## [0.28.0] - 2026-12-17

### Contract

- **The skill is revision 6, and says when to run `hushrun repeats`** (C-24, C-28,
  [ADR 0211](docs/adr/0211-hushrun-repeats.md)): when a person asks what hushrun would save, or how
  often CI runs checks again on files that had already passed them. `hushrun guide` says the same,
  with the command's options. `hushrun skill update` rewrites a copy of revision 5 or older.

### Added

- **`hushrun repeats`** ([ADR 0211](docs/adr/0211-hushrun-repeats.md), C-211): from a GitHub
  repository's own CI history, per check, the steps that ran a check again on files that had
  already passed it, with their runner time, billed-equivalent minutes and, at list price, dollars
  (for a public repository, what they would cost if it were private). Apart from that measured
  half, it estimates the same checks run before the push by coding agents, with its assumption in
  words, and adds the two up as a range. It asks GitHub through `gh`, never with a token of its own,
  writes nothing to the repository, and keeps what it read in a cache that `--offline` answers from.
  `--format json` prints `hushrun-repeats/v1` (`docs/schemas/hushrun-repeats.v1.schema.json`).
  `hushrun init`'s line about what CI repeats comes from the same count when it finishes in time.

## [0.27.0] - 2026-12-15

### Contract

- **`repository usage --format json` gains `people`, `savings` and `watching`**
  ([ADR 0210](docs/adr/0210-watch-mode.md), C-19): from a server that prices by team size, the
  people the plan counts (without the server's list of who), what skips saved this period and
  what watch mode says they would have, and whether watch mode is on. Each is left out when the
  server doesn't send it; the schema stays `hushrun.repository.usage/v1`.
- **A record's `ranAnyway` can say `watch`** (C-210): the check ran because watch mode is on,
  though a pass would have skipped it.

### Added

- **Watch mode** ([ADR 0210](docs/adr/0210-watch-mode.md), C-210): while hushrun's server says
  watch mode is on for a repository, every check runs, and a run that would have skipped says so:
  `unit running: would have skipped: this exact code passed in CI 3 min ago (saves 1m 12s); watch
  mode is on for github.com/acme/shop`. Before, it said `no pass yet for this exact code`.
- **`repository usage` says what a plan priced by team size counts**: `plan Small · 4 of 5 people
  (active in the last 30 days)`, `saved 41 h 20 min this period; $14.88 of CI at $0.006/min`, and
  `watch on (until 2026-12-28): every check runs`. It asks about this repository, so watch mode is
  this repository's.
- **A lookup from a laptop names its repository** (`repository=`, C-210), so a repository in
  watch mode on its own is heard from the first run.
- **`hushrun ready` leaves a passed check to CI while watch mode is on** (C-210): CI runs every
  check then, so a run here wouldn't change what it runs, and `ready` says so.

### Changed

- **No pass of this machine's own skips while watch mode is on** (C-171, C-210): an older hushrun
  skipped the same code for up to 10 minutes on a pass it recorded while watched. The pass skips
  again once a lookup says watch mode is off.
- **`repository usage` writes its `limit` line only when the server sends a limit.** A plan
  priced by team size has none, and `limit none` said nothing. A server that sends one, and its
  402 refusals (ADR 0032), are handled as before.

## [0.26.0] - 2026-12-08

### Added

- **A run says when the baked store's linked outputs were linked in another environment**
  ([ADR 0209](docs/adr/0209-a-run-says-when-the-baked-store-was-linked-in-another-environment.md),
  B-64): when build scripts, proc macros or programs compile because none of the baked store's
  of their class was linked with this machine's C driver, linker, start files and C runtime
  (B-37), the run now says so once, after its summary, with what links here: `build: 31 build
  scripts and 12 proc macros compiled here: the baked store's were all linked in another link
  environment (C driver, linker, start files, C runtime) than this machine's, where cc loads
  libclang-cpp.so.18.1, libLLVM.so.18.1, … and runs /usr/bin/ld, with start files in
  /usr/lib/x86_64-linux-gnu and /usr/lib/gcc/x86_64-linux-gnu/14`. Before, the run said only how
  many crates it reused. The line names this machine's side only, since the store's is sealed in
  each block's pack, and a store baked from a backend, whose rows carry no link environment, says
  nothing. No key, reuse, or anything stored or uploaded changes.

### Security

- Update serde_json to 1.0.157 for [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649)
  and [RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650). hushrun doesn't use
  `RawValue` (the first); it does parse JSON from its backend and from files a run reads into
  `Value`, where the second's deep nesting could overflow the stack.

## [0.25.3] - 2026-12-07

### Changed

- **A sandbox whose `TMPDIR` isn't `/tmp` reuses CI's build scripts and proc macros**
  ([ADR 0207](docs/adr/0207-the-folder-gcc-keeps-its-temporary-files-in-is-not-the-link.md),
  B-37): gcc names its temporary files in `TMPDIR` even in the dry run a linked output's link
  environment hashes (`-fresolution=$TMPDIR/ccXXXXXX.res`), so every build script and proc macro
  had another key on a machine whose `TMPDIR` is another folder. That folder is now written `/tmp`
  in the hashed text, whatever it is. Measured over a store baked in CI, mdBook's clippy in a
  container with `TMPDIR=/tmp/agent-tmp` reused 265 of 328 crates before (all 31 build scripts
  and 12 proc macros compiled) and as many as CI's own shape after. Where `TMPDIR` is unset or
  `/tmp`, keys don't change.

- **Clippy's checks are reused from a terminal of any width** ([ADR 0208](docs/adr/0208-the-terminals-width-is-not-an-input-of-clippy.md),
  B-161): `CLIPPY_TERMINAL_WIDTH`, which `cargo-clippy` sets to the width of a terminal on its
  standard streams (`0` with none) and clippy reads only to lay out an error about an unknown
  field in `clippy.toml`, is no longer in a check's key under clippy's driver. A workspace
  member's check stored in CI is now reused at a person's terminal, or in an agent's shell that
  runs commands in a pseudo-terminal. Members' checks stored from a terminal compile once more.

- **A command that compiles nothing no longer waits for the baked store's check** ([ADR 0206](docs/adr/0206-a-baked-stores-word-is-waited-for-by-the-first-compile-that-needs-it.md),
  B-63): with a baked store named and a relay, the relay checks the store with the backend
  (`open`, the lookups of its rows, each part's `open`) while COMMAND runs, instead of before it,
  and the first compile that looks in the store waits for that answer, as long as it takes. So
  `hushrun run fmt -- cargo fmt --all -- --check` in a sandbox no longer pays those round trips
  (20.3 s down to 0.2 s against a backend whose `open` takes 10 s), and a build reuses exactly
  what the backend vouches for, as before. A check that ends after the command did leaves
  nothing behind (no file in the session's folder, no replaced mark, no line); the baked store's
  notes are said only when its check ended within the run, and why its signature isn't evidence
  in every run. Each reader asks the relay for the store through its own client, so a frozen relay
  still costs a C or C++ build one wait.

## [0.25.2] - 2026-12-06

### Changed

- **A block whose outputs hold a variable's value by coincidence goes up after a second compile**
  ([ADR 0203](docs/adr/0203-a-value-in-the-outputs-by-coincidence-is-proved-by-a-second-compile.md),
  B-24): a value no key holds found in a block's outputs, such as `SHELL=/bin/bash` or
  `DEBIAN_FRONTEND=noninteractive` in the doc comments of mdBook's dependencies, no longer keeps
  the block on its machine when the compile, made once more with every variable holding that
  value set to another, writes the same bytes. Other bytes keep it there, as before. The proof
  costs one compile per such crate, once per block, and is made only in a run that uploads, for a
  block nothing else keeps here, never for a name that reads like a secret, and never where a
  crate the compile could load (its dependencies and theirs) holds the value and may not leave
  with it (the value may have come in through it). The block's
  description records the verdict (`"proof": "same"`, `"differed"` or `"through-dependency"`,
  additive).

- **Clippy's checks of a workspace's crates are reused wherever the toolchain lies** ([ADR 0200](docs/adr/0200-clippys-driver-under-one-name.md),
  B-161): in a run with build reuse, `cargo clippy` hands cargo its driver through a link at
  `/tmp/hushrun-clippy-<the driver's digest>/clippy-driver`, the same path on every Unix machine
  with the same toolchain, so a sandbox whose toolchain lies elsewhere than CI's reuses the
  members' checks CI stored. Each member's clippy check compiles once more after the update.

- **A glibc security update no longer rebuilds every build script and proc macro** ([ADR 0199](docs/adr/0199-a-glibc-patch-release-is-the-same-link.md),
  B-37, B-6): a linked output's link environment holds a shared library of the GNU C Library
  (`libc.so.6`, `libm.so.6`, the loader) by its interface and release (its symbols and versions,
  an object's size, `2.39`) instead of its bytes, which a distribution's patch release changes
  without changing what a link writes; and where the link environment is known, the places the C
  runtime could be found in (a static `libc.a` a dynamic link never reads among them) are no
  longer in the key beside it. A store baked on an image with Ubuntu's glibc 2.39-0ubuntu8.12 is
  now reused in one with 8.9: clippy on mdBook reused 285 of 328 crates there, 248 before, and
  every build script and proc macro had the key it had where it was baked. Another glibc
  release, the start files, a static link's `libc.a` and every other library are keyed as
  before. Keys of every linked output whose link environment is known change once (on macOS too,
  where `-lSystem`'s places leave the key), so those compile once more and are stored again.

### Fixed

- **The build store no longer fills the disk** ([ADR 0205](docs/adr/0205-the-store-stays-under-a-cap-and-gives-free-space-back.md),
  B-245, B-14, B-21, B-22): the local store kept every block for 15 days whatever its size, and
  reached 131.8 GB in a day on a 926 GiB Mac, which filled the disk twice. It now stays under a
  cap, a tenth of its disk unless `max_gb` in `build.json` or `HUSHRUN_BUILD_MAX_GB` says
  otherwise (0: none), and gives space back when the disk has less than twice `min_free_gb` free
  (20 GB unless set) until three times is free. The blocks used least recently go first; never
  one used in the last 10 minutes, one waiting to go up while anything else can, or one a build is
  reading, which now holds it with a shared lock (B-14's expiry passes it over too). A trim runs
  after each run and before a block is stored, at most every 10 minutes, every minute while space
  is short. `hushrun build status` names the cap beside the size, and a run that removed blocks
  says once how many and why. A CI job's store has no cap: it goes with the job.

- **A large run's record is no longer delayed by the requests before COMMAND** ([ADR 0204](docs/adr/0204-a-runs-record-has-a-budget-of-its-own.md),
  L-4): `hushrun run` had one 10 s budget for all of its requests, so a test run that planned its
  reuse (the units lookup of about 3,950 keys, the hints) left its record, minutes later, about
  1.2 s, and said `its record is delayed: … took longer than this command's 10 s budget`. The
  budget now starts over when COMMAND ends: the record and what follows have 10 s of their own.
  Measured on this repository's macOS tests: the lookup takes about 0.6 s, the record of 2,005
  tests 6.3 s.

- **A delayed run keeps its test results** ([ADR 0198](docs/adr/0198-a-large-runs-record-answers-before-its-test-results-are-written.md),
  C-143): a run with test files' or tests' results whose record didn't reach hushrun's server, or
  that the server failed after the retries, waits in the outbox with them, and `hushrun ready`,
  `hushrun flush` or the next run sends them with it in the run's request (`POST
  {base}/v0/runs/{key}`) for 2 tries, then the result alone. Before, the result waited without
  them, so a large run whose record took past the 10 s budget (3,780 tests of this repository on a
  Mac) recorded none of its tests, and a run the server failed with a 5xx wasn't kept at all.
  hushrun's server now answers such a run before it writes its test results (7 to 13 s for 3,930
  results before, about what a result alone takes now). The outbox entry's `units` is additive.
- **A check that passed elsewhere skips in a sandbox whose first request is slow** ([ADR 0201](docs/adr/0201-a-lookup-that-may-decide-a-skip-waits-as-long-as-an-answer-takes-here.md),
  C-174, C-194, C-201): 0.25.1 sized the wait of a check never run here by the time it took on
  the warmest machine (fmt 0.2 s, clippy 1 s on a Mac), so a sandbox gave its lookup up after
  114 to 949 ms and ran checks that had passed (clippy 50.9 s). A lookup that may decide a skip
  now waits at least twice as long as the server's last first answer took here, up to 3 s (on a
  laptop, the second it always was); a check never run here never waits under that, wherever its
  code is; and of the times one answer says for a check, the longest is kept. The line says `as
  long as a check waits by how long its last answer here took` when that decided the wait. How
  long the server's first answer took here is kept in `<cache dir>/checks/heard-<id>.json`.
- **A lookup given up for its wait no longer turns build reuse off** ([ADR 0202](docs/adr/0202-reads-from-a-sandbox-whose-network-adds-the-credential.md),
  ADR 0201, B-25, B-63): outside CI, when the check starts before the run's results lookup has
  answered (a sandbox's first request through its network's proxy is slower than the wait for a
  check never run there), `hushrun run NAME -- COMMAND` lets the build layer's `open` say whether
  the org shares instead of taking the silence for "no". Before, the run started no relay: no
  shared store, no vouching for a baked store, and in an agent's sandbox no reuse at all (Cursor's
  clippy printed no `build:` line; its test build reused 176 of 296 crates, against 234 with
  0.25.0). In Claude Code on the web a pulled baked store is vouched for again, and the shared
  store is read. A sandbox's run waits for `open` before COMMAND then, as a run with no lookup does.
- **Packs come through the backend when the store's host is out of reach** ([ADR 0202](docs/adr/0202-reads-from-a-sandbox-whose-network-adds-the-credential.md),
  B-26): a download whose link can't connect, or that a proxy refuses with an answer of its own, is
  asked of the backend (`POST {base}/v0/build/blocks/get`, a backend route deployed with this), and
  every later pack of the run goes there at once; one line names the host to allow for faster
  downloads. A backend without the route leaves the line that names the host to allow, as before.
- **A proxy's refusal of the storage host is taken for out of reach** ([ADR 0202](docs/adr/0202-reads-from-a-sandbox-whose-network-adds-the-credential.md),
  B-240): `hushrun build pull` and `hushrun packages pull` pull through the registry also when the
  network answers the redirect's host with its own 403 (or 407, 451, 502, 503, 504, 511) instead of
  the store's XML error, as they did for a failed connection.
- **No unkeyed-values line from a run that uploads nothing** ([ADR 0202](docs/adr/0202-reads-from-a-sandbox-whose-network-adds-the-credential.md),
  B-24): `build: N crates stay on this machine: their outputs hold the value of …` is said only by a
  run that would upload; a sandbox whose network adds the credential reads only.
- **A `go` command no longer hangs when `close` finds a request still open** (B-40): the Go cache
  program answered the requests a silent handler left open while it held the lock that each answer
  takes, so `close` waited on itself and the `go` command never ended. It happened only when a
  handler showed no life for the whole budget and `close` came before the watchdog answered.
- **Build reuse honours `HUSHRUN_AUTH=bearer` too** ([ADR 0197](docs/adr/0197-a-token-sent-with-no-key-is-a-build-credential-too.md),
  B-25): a token sent with no key is an agent token's that reads only, as with `proxy`, and build
  requests carry it as results lookups do. One function decides both modes for every client.

## [0.25.1] - 2026-12-05

### Changed

- **A large layer comes down in ranges at once** ([ADR 0195](docs/adr/0195-a-large-layer-comes-down-in-ranges-at-once.md),
  B-240, K-15): `hushrun build pull` and `hushrun packages pull` ask a layer of 32 MiB or more as
  up to 8 byte ranges at once, each written at its place and asked again from where it stopped
  when it breaks off, and check the whole layer's digest as before. A registry that answers no
  ranges, or ranges that don't make the layer, get one download of the whole, as before. A 137 MB
  layer that took 46 s from hushrun's registry on a Mac takes about 14 s, the Mac's link.
- **A layer the sandbox can't fetch from storage comes through the registry** ([ADR 0196](docs/adr/0196-a-layer-the-sandbox-cant-fetch-from-storage-comes-through-the-registry.md),
  B-240, K-15): `hushrun build pull` and `hushrun packages pull` follow a registry's redirect to
  object storage themselves, with the same `Range` and without the registry's credential. Where
  the storage host can't be reached, as in a sandbox that allows only some hosts, the layer is
  asked of the registry again with `Hushrun-Layer-Stream: 1`, and so is every later one; one line
  names the host to allow for a faster pull. JSON outputs are unchanged.

### Fixed

- **Build reuse works where the sandbox's network adds the credential** ([ADR 0193](docs/adr/0193-build-reuse-with-a-credential-the-network-adds.md),
  B-25): with `HUSHRUN_AUTH=proxy`, as in Claude Code on the web, `hushrun run NAME -- COMMAND`
  reuses compiled code as an agent's sandbox does, following the org's sharing with no `hushrun
  build on`; its requests to the shared store carry no token, so the network adds it; and a pulled
  baked store is used as the backend vouches for its blocks. Such a run reads only: it holds no
  machine key, so it uploads nothing, and `hushrun build status` says so.

## [0.25.0] - 2026-12-04

### Changed

- **`hushrun ready` asks for every check's result in one request** ([ADR 0183](docs/adr/0183-ready-asks-for-its-checks-at-once.md),
  C-12): `POST {base}/v0/lookup`, 100 keys a request, so the pre-push hook, session start and
  `hushrun fetch` make one round trip where they made one per check. A server from before it
  answers 404 and is asked one key at a time, for the rest of the process. Results sent several at
  once (`POST v0/results:batch`) no longer send again what an earlier request of the batch settled.
- **Per-test reuse audits each unit on its own, 2%, with no floor of one** ([ADR 0189](docs/adr/0189-an-audit-drawn-unit-by-unit.md),
  C-34, C-39): a check with a few test files it could reuse keeps all of them on most runs.
- **What came of a result is told where a person looks** ([ADR 0190](docs/adr/0190-what-came-of-a-result-told-where-a-person-looks.md),
  C-173): the next `hushrun run` of any check in the repository says what came of a result nobody
  was told, `hushrun flush` and the stop hook name each check and why (`outcomes` in
  `hushrun.flush/v1`), and `hushrun ready` notes each result that waits to be sent. After a 402
  for the org's plan, runs record their results themselves until the period ends, so the refusal
  is in their own line.
- **A pull downloads only the layers it lacks** ([ADR 0191](docs/adr/0191-a-pull-downloads-only-the-layers-it-lacks.md),
  B-240, K-15): `hushrun build pull` and `hushrun packages pull` link a layer the folder was
  unpacked from instead of downloading it, and check every byte as before; `layers_on_disk` in
  their JSON.
- **A run starts git five times on a dirty tree, not seven** ([ADR 0184](docs/adr/0184-a-runs-second-digest-from-its-first-index.md),
  D-10): gix says where the index is, and the digest after COMMAND starts from the one before's
  index while the real index is unchanged.

## [0.24.0] - 2026-12-04

### Changed

- Contract: **`hushrun init` leaves the documentation nothing names out of a repository of one
  scope** ([ADR 0181](docs/adr/0181-documentation-init-leaves-out-of-one-scope.md), amending
  [ADR 0170](docs/adr/0170-documentation-a-person-leaves-out-of-one-scope.md), C-15), so that a
  change to only the README skips every check. It writes scope `code` to `hushrun.yaml`, leaving
  out by name the root's Markdown, `.txt`, `.rst` and `.adoc` files, its licence and notice files
  and `docs/**`, unless any file git tracks names them; manifests, lockfiles, tool configurations
  and data files always stay in. A wrapped check that runs a tool that reads every Markdown file,
  such as dprint, Prettier or markdownlint, runs under scope `all`, of every file. Each line init
  wraps names its scope (`--scope code`, `--scope all`). The plan says which files and how to put
  one back; `--keep-docs` leaves every file in. The plan's JSON gives the scopes with `include`,
  `exclude` and `leaveOut`. `hushrun doctor` says `ok  scopes  one scope, every file: …` where init
  would do it.
- **A check that reads Markdown doesn't skip under a scope that leaves it out** (ADR 0181 item 6,
  C-14): a line a person writes, such as `hushrun run --scope code fmt -- dprint check`, skipped
  after a change to only the README. Such a run now runs, asks the server nothing and says
  `fmt running: dprint reads Markdown, which scope code leaves out; run it with --scope all`; it
  records nothing under that scope, and its last line ends `; not recorded: <the same words>`.
  `hushrun ready` asks for no such run (`ci  fmt  it runs every time, and nothing is recorded: …`),
  and `hushrun why fmt` says the same.
- **`hushrun why NAME` and `hushrun ready` name documentation as init does** (ADR 0176 as amended
  by ADR 0181, C-176): the same functions decide what documentation is and which commands read
  it, so a change to only `AUTHORS`, `CONTRIBUTORS*`, `PATENTS*` or a `.txt` file at the root is
  one a scope could leave out, one to `AGENTS.md` isn't, and a check that runs rumdl, proselint,
  hugo or another of init's readers is said to read it.
- **`hushrun init` moves a wrapped script's `pre` and `post` scripts into the check**
  ([ADR 0179](docs/adr/0179-a-script-npm-runs-before-a-wrapped-one.md), C-15): npm ran `prelint`
  before `lint` even when hushrun skipped `lint`. `lint:checked` gets `<prelint> && <lint's
  commands> && <postlint>` and `lint` becomes `hushrun run lint -- npm run lint:checked`, joined by
  `&&`, which `cmd.exe` reads too, only where the package manager runs them (npm unless
  `ignore-scripts`, Yarn 1, Bun, pnpm with `enable-pre-post-scripts` on). `--keep-pre-scripts`
  leaves them. The plan's JSON adds `preScripts` when there is one; `hushrun doctor` warns
  `scripts  <X>: npm runs pre<X> before hushrun can skip it; …`.

- Contract: **outside CI, a run's last line for a pass may read `…; it is recorded after this
  run, and then it won't run again on this code`**
  ([ADR 0173](docs/adr/0173-a-run-that-ends-before-its-record.md), C-173). On a person's machine,
  Linux or macOS, a check with no `counts_from` rule, no `tests` and no build session ends when
  COMMAND does: its result waits in the outbox as `ran`, and a process the run leaves behind sees
  that the files didn't change and records it. `hushrun ready`, `hushrun flush`, the stop hook
  and the next run finish what that process didn't. A result dropped because files changed, or
  refused by the server, is said by the check's next run: `<NAME>: its last run here passed, but
  files changed while it ran or right after, so it wasn't recorded…`. In CI, in a hosted
  sandbox, on Windows and with `HUSHRUN_DETACH=off` a run records before it reports, as before.
- Contract: **outside CI, a pass this machine recorded skips without asking the server**
  ([ADR 0171](docs/adr/0171-a-pass-this-machine-recorded-skips-without-asking.md), C-171), for
  10 minutes after the server last took it or was asked about it; the line ends `; skipped on
  this machine's own pass, without asking <org>`. A fail recorded elsewhere on the same code is
  seen at the refresh the skip leaves behind, at the window's end or at the next `hushrun ready`,
  which always asks, as CI, `--force`, the pre-push hook, `hushrun why` and `hushrun fetch` do.
  `HUSHRUN_OWN_PASS_SECONDS` sets the window, 3,600 at most; 0 turns it off.
  `<cache dir>/passes/` holds the entries (`hushrun.own-pass/v1`).
- Contract: **outside CI, a run waits for its lookup only as long as a skip from elsewhere can
  be worth it** ([ADR 0174](docs/adr/0174-a-run-waits-for-its-lookup-only-within-its-budget.md),
  C-174): for code only this machine has (changes in the scope no commit holds, or a commit no
  remote-tracking branch has), 100 ms and a twentieth of the check's last time here; for pushed
  code, which CI or another machine may have passed, and for a check never run here, 1 s, or that
  budget when it is longer; less what the run already spent. Then COMMAND runs, after `<NAME>
  running: <org> didn't answer within <the wait>, <why it waited that long>`.
  `HUSHRUN_LOOKUP_WAIT_MS` sets the wait; 0 waits as before. Each check's record (below) holds
  its last time, and `<cache dir>/pushed` the last commit found on a remote. Code this machine
  passed itself, whose pass the server took, waits as pushed code does once its own pass's window
  has ended: `<NAME> running: <org> didn't answer within <the wait>, as long as a check waits on
  code this machine passed`.
- Contract: **what this machine remembers of a check**
  ([ADR 0175](docs/adr/0175-what-this-machine-remembers-of-a-check.md), C-175): outside CI,
  `<cache dir>/checks/<id>.json` (`hushrun.check-here/v1`) keeps a check's last 20 runs here of
  the last 30 days, `{key, tree, verdict, at, durationMs}`, written whole under
  `checks/checks.lock`. A fail that finds a check never passed here (3 fails over 2 versions of the
  code, no pass) ends the run's last line, once per version, with `; <NAME> has failed here <n>
  times on <k> versions of the code and never passed here`; `hushrun doctor` warns `checks
  <NAME>: never passed on this machine (<n> runs since <date>)`; `hushrun ready` says `<NAME>
  passes in CI and failed here on the same files (…): this machine differs from CI; hushrun doctor
  says what it knows`. CI and other machines skip as before. `<cache dir>/durations/` is read for
  this release only, and no longer written.
- Contract: **a result that waits on this machine is said as delayed** (ADR 0175, C-143): `<NAME>
  passed in <time>; its record is delayed: the result waits on this machine, and the next run,
  hushrun ready or hushrun flush sends it (<base>: <why>)`, where it said `…, but it couldn't be
  recorded (…)`.
- Contract: **the outbox** ([ADR 0172](docs/adr/0172-what-a-run-leaves-for-after-it.md), C-143,
  C-172): entries have two more states, `ran` and `dropped`, and `files` and `untold`; a flush
  holds `outbox/flush.lock`; a pass or a skip the server took is removed at once, and a lookup
  out of reach reads this machine's own pass instead; a skip waits there and several go in one
  request, `POST {base}/v0/results:batch` (C-12), each alone to a server that answers it 404.
  Where a run leaves a process behind (`hushrun flush --detached`), it sends nothing before
  COMMAND and no longer says `sent <n> results that waited on this machine`. `HUSHRUN_DETACH=on`
  or `off` says whether a run leaves work behind; never in CI or on Windows.
  `hushrun flush --format json` adds `dropped`.

### Fixed

- **A run with `tests: reuse` reads Cargo's build once**
  ([ADR 0180](docs/adr/0180-per-test-reuse-that-pays-for-itself.md), C-180). The reading after
  COMMAND takes the plan's while no file it went by changed and every binary that started is one
  the plan bound: one `cargo metadata` and one `cargo test --no-run` a run, where there were two
  of each. A COMMAND whose build differs from the plan's gets the build read again, as before.
  The toolchain's host and sysroot are asked once a process: one `rustc -vV` and one
  `rustc --print sysroot` a run, where there were up to three and two. Under `-v`, each phase
  of reuse logs what it took: `phase: plan build: 812 ms`, then `metadata`, `dep-info read`,
  `lookup`, `read after COMMAND` and `store write`.
- **With reuse, a run's time holds its plan's build**
  ([ADR 0180](docs/adr/0180-per-test-reuse-that-pays-for-itself.md), C-180): `passed in <time>`
  and the record's `durationMs` start before the plan, whose build is COMMAND's made first, so
  they mean the same with reuse as without; they left it out, and reuse looked faster than it
  was. A run whose reuse cost more than it saved says so at the end of its last line: `; reuse
  saved about 0s and cost about 1.4s`.
- **Doctests run each in its own process again with `tests` on**
  ([ADR 0180](docs/adr/0180-per-test-reuse-that-pays-for-itself.md), C-180). `cargo test` had
  rustdoc start them through hushrun's target runner, so a merged doctest binary ran them all in
  one process and warned `No rustdoc doctest environment variable provided`. The runner now
  gives it `RUSTDOC_DOCTEST_BIN_PATH`, as rustdoc does with no runner, unless it chains to a runner
  of the environment's.
- **A run with reuse decides before its build whether planning pays**
  ([ADR 0180](docs/adr/0180-per-test-reuse-that-pays-for-itself.md), C-180, C-36): from how
  long each test binary took here and what the check's last plan cost, when the binaries whose
  files didn't change would save less than that, it makes no plan and says `<NAME>: every test
  binary runs: reuse would save less than it costs here`; `hushrun why` says the same. Nothing
  is kept that says so: the next small change plans by itself. `HUSHRUN_PLAN_COST_MS` sets the
  cost; 0 always plans. The store gets `unit_duration` and `check_cost`, added in place.
- **`tests` sees through a launcher before the test runner**
  ([ADR 0178](docs/adr/0178-a-launcher-before-the-test-runner.md), C-32). `env -u NAME cargo
  test`, `nice -n 10 cargo test`, `timeout 30m go test ./...` and the like got no adapter and
  `tests: reuse` was silently off. hushrun now reads through `env` (`NAME=value`, `-u NAME`,
  `--unset=NAME`, `--`), `nice`, `time`, `timeout`, `nohup`, `stdbuf`, `command` and `exec`, one
  before another too, and a variable `env -u` unsets is unset for Cargo's plan build and in every
  key. `env -i`, `env -S`, `env -C`, an option hushrun doesn't know, and `env -u` of a variable
  hushrun gives the runner say why test files aren't observed. A run whose runner no adapter knows
  says `<NAME>: test files weren't observed: hushrun doesn't know the test runner <program>
  starts, so tests: reuse reuses nothing here`.

### Added

- **`hushrun why NAME`** ([ADR 0176](docs/adr/0176-hushrun-why-for-a-whole-check.md), C-176): with
  no test file, why the whole check ran or would run, from its record here and one `git
  diff-tree`: `test ran: only README.md changed since it last passed here. Nothing hushrun can read
  says test reads it; a scope that leaves it out would have skipped this run: hushrun init leaves
  documentation out`. `hushrun ready` notes the same of a check it would run when only
  documentation changed since its last pass here.
- Contract: **`hushrun repository move OLD [NEW]`**
  ([ADR 0188](docs/adr/0188-a-repository-that-moves.md), C-179): an owner or admin of the org
  moves a repository on its server after it moved or was renamed on its forge, with the login
  `hushrun login` saved: `POST {base}/v0/repositories:move` `{"from", "to"}`, `NEW` this
  repository's id unless given. It says how long the old id still leads to the new one, or
  `hushrun.repository.move/v1` with `--format json`. 403 exits 6; 404 (no such repository there)
  and 409 (the new id is held already) exit 2.
- **A repository that moved is said as such** (ADR 0188, C-179). hushrun compares
  `hushrun.yaml`'s repository id, the remotes' and the one the server holds. Where the file and
  `origin` name the new id and the server the old one, `hushrun doctor`'s `server protocol` says
  `…: it moved. An owner or admin moves it on the server with hushrun repository move <old>`, and
  `signers` is a warning that points at it, not a second failure. Where the server already
  followed the move, it says there is nothing to move and which line of `hushrun.yaml` to change;
  where the repository was renamed on the forge and the file still names the old id, a
  `repository` warning gives the line. `hushrun ready` adds one note, and `hushrun init` says it
  too and offers to change the line (`--yes`, `--dry-run`). A fork whose `upstream` remote names the
  file's id isn't taken for a rename.
- Contract: **Claude Code on the web's setup script**
  ([ADR 0187](docs/adr/0187-claude-code-on-the-webs-setup-script.md), C-178):
  `recipes/agent-clouds/claude-code-setup.sh` installs hushrun, pulls the baked and package stores
  into the disk the environment's sessions start from (a public repository's; a private one's come
  with the session-start hook, since setup sees no variable and no Network secret), installs
  through the package store, fetches results and records `claude-setup` in the setup record
  (`hushrun hook record claude-setup …`). `hushrun doctor` there expects `claude-setup` and
  `session-start`, and says how old the setup's disk is, which is no fault; doctor's JSON `setup.by`
  may be `claude-setup`. `hushrun init --agent-clouds claude-code` gives the recipe's link.
- **Cursor's pre-push hook from an agent's start** (ADR 0187, C-145): `hushrun init --agent-clouds
  cursor` adds `"start": "hushrun hook install -q || true"` to `.cursor/environment.json`, after a
  `start` already there, so the hook is in the folder Cursor makes as the agent starts before the
  agent's first hushrun command.
- `cargo xtask bench-run` times `hushrun run NAME -- COMMAND` against COMMAND run plainly, for
  `true`, `sleep 0.25` and `sleep 5`, with results on this machine, on a fake server that answers
  after a delay and on one that never answers, and fails when a median is over the plain one by
  more than 100 ms and 5%.
- **Antigravity's Remote Agents are recognised**
  ([ADR 0186](docs/adr/0186-antigravitys-remote-workspace-above-its-repositories.md), C-140,
  C-177): `JULES_SESSION_ID` and `ANTIGRAVITY_APP_DATA_DIR`, both set, make a run that
  platform's sandbox, with no `HUSHRUN_SANDBOX`; one alone doesn't. `hushrun doctor` says
  `Antigravity Remote Agents: a hosted sandbox, as JULES_SESSION_ID and ANTIGRAVITY_APP_DATA_DIR
  say; runs are local`.
- **A command started above its repositories names them** (ADR 0186, C-177): where no git
  repository is at or above the folder, it looks one and two levels below, as a hosted workspace
  in `$HOME` clones them, and says `Repositories below: Owner/repo. Run it in one: cd Owner/repo
  && hushrun ready, or hushrun -C Owner/repo ready`. It goes into none by itself.

### Fixed

- **`hushrun init` reads a `hushrun.yaml` that names no repository** (ADR 0177 amendment 1, C-2):
  it called such a file one that doesn't parse, and left it and CI's files alone. It now reads it
  as `hushrun run` does, and adds the `repository: <id>` line it took when it writes the file.

- **A `hushrun.yaml` that names no repository skips again**
  ([ADR 0177](docs/adr/0177-a-hushrun-yaml-that-names-no-repository.md), C-2, C-14). A file
  with `version` and `checks` alone, as a person or an agent writes one, failed to parse, and
  every run said `can't tell which code this is (… missing field repository)`. `repository` is now
  required only with `repository_url`, `deploy`, `artifacts` or `transparency_log`
  (``repository` is required here``); otherwise the id is the CI provider's, else the origin
  remote's, as with no file at all. With neither, a run says `running without skipping:
  hushrun.yaml names no repository and this clone has no origin remote; add repository:
  <host/owner/name>`. Such a file's `backend:` is read, and `hushrun doctor` says
  `(from the origin remote)` after the id.
- **`hushrun doctor` no longer fails a repository that uses `hushrun run` alone** (C-17,
  C-22): with no `hushrun.yaml` it says `ok  hushrun.yaml  none: one scope, every file` and goes
  on; where nothing names a URL for events and the file records none, `ok  server  none: this
  repository records no events (no repository_url); results: <where they go>`, and it asks no
  server for its protocol, clock, signers or log. A file with `deploy`, `artifacts` or a log key
  and no URL still fails.
- In Claude Code on the web, the credential hushrun names leads with a Network secret for
  `api.hushrun.com` (a bearer token from `hushrun token create --bearer`, with
  `HUSHRUN_AUTH=proxy` and `HUSHRUN_BACKEND`), and keeps the variable `HUSHRUN_AGENT`, which
  everyone who uses the environment can read, as the fallback (C-141); `hushrun doctor` notes it
  when `HUSHRUN_AGENT` is set there.
- In a Cursor agent, `hushrun doctor`'s line for a Build that left no record says first that the
  agent may have started before the Build ended, as the first one after a change to the
  environment does, and that the next agent boots its disk (C-170).
- `hushrun guide` tells an agent how to install hushrun without root (the installer line, or
  `npm install -g --prefix "$HOME/.local" hushrun`), and that Claude Code on the web's
  credential may be a Network secret it can't see. The guides and the agent clouds' recipes say
  the same, and what Cursor's own limits mean: the toolchain first in the install, drafts that
  agents don't boot, and stores at most about a day old.

### Fixed

- **A Cursor cloud agent's ID token is minted as Cursor documents it**
  ([ADR 0185](docs/adr/0185-cursors-id-token-socket-as-documented.md), C-142):
  `POST /v1/tokens/oidc` sends `{"aud": …}`, which Cursor's socket answers, where hushrun sent
  `{"audience": …}`, which it answered 400 `invalid_json`. The cache keeps the token until the
  answer's `expires_at`. An answer that isn't a 2xx is said with its `error` code, as in
  `Cursor's socket answered 400 (invalid_json) for an ID token`; a 429, 503, 500, 502 or 504, or a
  socket not there yet, is asked again twice at most within 10 s, after its `Retry-After`; a 403
  is `Cursor refused to mint an ID token (403)`. Runs started together mint one token and make
  one session (`<cache dir>/cursor-oidc.lock`, and `sessions.json`'s lock held from the read to
  the save). A token that names no team, a personal account's, is sent nowhere, and `whoami`,
  doctor's `credential` line, `login --session` and the run say that such an account can't be
  linked and to set `HUSHRUN_AGENT` in the Cursor environment instead.

## [0.23.0] - 2026-12-01

### Changed

- **`hushrun build fetch --format json` says what it kept of each kind** (B-36): `kinds` lists
  each kind and platform it asked for with the blocks its manifests `named` and the `blocks` and
  `bytes` it kept, and `not_fetched` each kind whose manifest the backend didn't give, with
  `why`. `blocks`, `bytes` and `hints` stay the totals. The fetch's `saved.json` in the store is
  `hushrun.build-prefetched/v2`; a `v1` fetch is still read.
- **`hushrun doctor --format json`'s `toolchain` and `setup` checks hold an object of their own**
  ([ADR 0167](docs/adr/0167-doctor-says-what-a-sandbox-lacks-and-what-its-setup-did.md), C-140,
  C-170): `toolchain: {tool, from, needs, state, found?}` and `setup: {by, state, stale?, at?,
  commit?, steps?}`, in `hushrun.doctor/v1`'s schema. Additive: every other check is as it was.
- **Session-start's stamp is its run in the setup record** (C-168, C-170):
  `<cache dir>/setup.json` (`hushrun.setup/v1`) in place of `session-start.stamp`, which is no
  longer read, so the first start after an upgrade runs its steps again.
- **Cursor's install script records what it did** (C-145, C-170): last, it runs `hushrun hook
  record cursor-build build-pull=<code> fetch=<code>`, and still always exits 0. `hushrun init
  --agent-clouds cursor` replaces 0.22's script, which recorded nothing, when nobody edited it.
  So does `recipes/agent-clouds/antigravity-env-setup.sh`, as `antigravity-setup`.
- **init reads a program CI fills in from its env**
  ([ADR 0169](docs/adr/0169-a-program-ci-fills-in-from-env.md), C-15): a step written
  `${{ env.CARGO }} test --workspace`, where the job's or the workflow's `env` sets `CARGO: cargo`,
  is `cargo test`'s check, wrapped as written. When an earlier step may set the variable to another
  program through `$GITHUB_ENV`, as ripgrep's cross builds set `CARGO=cross`, init lists the line
  under "Could also wrap" with the reason, under the name its program's line would take: a later,
  lesser line such as `cargo +nightly test --benches` no longer takes `test`. A suggestion's `why`
  in the plan's JSON can now say this too.

### Added

- Contract: **`hushrun init` in a hosted agent's sandbox says which, and what adds its files**
  ([ADR 0168](docs/adr/0168-agent-cloud-files-a-pin-and-a-sandbox-can-tell.md), C-145, C-15). Run
  in a platform's sandbox of C-140's table (Claude Code on the web, Cursor's cloud agents,
  Copilot's, Codex cloud, Antigravity's Remote Agents), terminal or not, init's plan names it,
  prints the command that adds that cloud's files unless `--agent-clouds` names it already, and
  lists what only a person can do in the platform's settings: the allowed hosts, the credential and
  the setup script, so an agent can tell them. init still writes a cloud's files only for the
  clouds `--agent-clouds` names. New contract, additive: the JSON plan's `agentCloud`
  (`platform`, `name`, `cloud`, `named`, `command`, `steps`), present only in such a sandbox.
- Contract: **the skill is revision 5, and its "Setting hushrun up" names `--agent-clouds`** (C-24,
  C-28): init writes a hosted platform's hooks only for the platforms the flag names, and the
  platform's settings are the person's. `hushrun guide`'s setup section names each of the flag's
  words and the plan's `agentCloud`. `hushrun skill update` rewrites a copy of revision 4 or older.
- Contract: **the init plan's JSON gives the documentation a person could leave out of one scope**
  ([ADR 0170](docs/adr/0170-documentation-a-person-leaves-out-of-one-scope.md), C-15): the one
  scope's entry of `hushrun.init-plan/v1` gains `leaveOut`, the root's Markdown files and
  `docs/**` that nothing init can read names or runs, as `exclude` patterns. New contract: the
  `leaveOut` field.
- **A sandbox's fetch keeps Go packages and C and C++ objects**
  ([ADR 0166](docs/adr/0166-a-sandboxs-fetch-of-go-packages-and-c-objects.md), B-36): `hushrun
  fetch` and `hushrun build fetch` ask the backend for the newest `go/1` manifest (in a Go
  module) and `cc/1` manifest (for the C compiler's target triple) beside the Rust one, and keep
  what they name for 24 hours, so a sandbox that goes offline after its setup reuses them as it
  reuses Rust's crates, with the same checks as any download. A Go module's run from a fetch gets
  Go's cache program. A kind an older backend refuses is named in one line, and the rest is
  fetched. The backend needs nothing new.
- **`hushrun doctor` names a toolchain older than the repository needs** (C-140), in a sandbox or
  with `--hosts`: `rust-version`, the channel `rust-toolchain(.toml)` pins, `engines.node`,
  `.nvmrc`, `.node-version` and go.mod's `go`, each against the tool here, in `counts_from`'s
  words, such as `needs rust 1.95 or newer (Cargo.toml's rust-version), this is rust 1.94.0`, with
  what fixes it in the environment's setup script. It installs nothing to find out (go is asked
  with `GOTOOLCHAIN=local`, and rustc isn't asked where rustup would install the pinned toolchain),
  and never fails for it.
- **`hushrun doctor` says whether the platform ran hushrun's setup here** (C-170): for each setup
  the sandbox runs (the session-start hook; Cursor's Build of `.cursor/hushrun-install.sh`;
  Antigravity's Environment setup script), when it ran, for which commit, and what each step did
  (`build pull done`, `none published yet`, `failed (exit 1): why`), stale when it ran for another
  commit than HEAD or 24 hours or more ago, decided when doctor reads it; or that it never ran
  here, with what to check (for Cursor: the environment.json location, the default branch, root).
  The new, hidden `hushrun hook record BY STEP=CODE...` is how a setup script records its run.
- **`hushrun init --agent-clouds` raises a pinned hushrun too old for the files it writes**
  (ADR 0168, C-145). The hooks start hushrun through `npx --no-install`, so in a sandbox they run
  the repository's own: a repository pinning `^0.15.0` got hooks for `hook session-start` (0.20.0),
  the package store (0.22.0) or Antigravity's format (0.22.0) that did nothing. init compares
  package.json's range, and the version its lockfile resolved (npm, pnpm, Yarn, Bun), with the
  release each file needs, says so under package.json, and raises the range to this release's,
  `^0.23.0`, and installs it, as it adds hushrun: shown with `--dry-run`, applied with `--yes`.
  One table says which release each command needs, and `hushrun doctor`'s new `agent clouds`
  check reads it too, for the hooks a repository already has. A hook an older hushrun runs still
  ends cleanly: exit 0, and nothing on stdout but Antigravity's `{}`.
- **init proposes leaving documentation out of one scope, and writes none of it** (ADR 0170,
  C-15): where init keeps a repository in one scope, its plan lists those files with the
  `hushrun.yaml` lines of a scope that leaves them out, so that a change to only the README can
  skip every check. A file any tracked file names (`include_str!("../README.md")`, a build script's
  `read_dir("docs/…")`) stays in, and nothing is proposed in a repository that runs a tool that
  reads Markdown without naming it, such as dprint, Prettier, markdownlint, typos, lychee, mdBook
  or pre-commit. init can't see a test that reads every file, so a person decides.

### Fixed

- **`hushrun run` says why it won't skip whatever turned results off** (C-11). An empty
  `HUSHRUN_BACKEND` or an empty `HUSHRUN_CACHE_DIR` ran the command, recorded nothing and never
  skipped without a word, as if results were on. The run now says so once, before the command, as
  it already did in CI with nothing named: `hushrun: fmt running without skipping: results are
  off: HUSHRUN_BACKEND is empty`. `-q`, and a run inside another such as a bake's, stay quiet. An
  empty `HUSHRUN_BACKEND` still means off, not unset: to keep results on this machine only, unset
  it.
- **A run starts git fewer times** (D-10). The worktree digest every `hushrun run` makes, before
  the command and again after it, asked git three times before `git add -A`: for the index, for
  `core.splitIndex`, and for HEAD. It now asks once, `git rev-parse --git-path index
  --shared-index-path`, which also tells an index that is split without `core.splitIndex`, and
  reads HEAD only for a split index. The check after the command no longer asks git for the
  `origin` remote, which only the record needs. That is five fewer git processes for a check
  that runs and two fewer for a skip, about 10 ms each on macOS.
- **init reads a quoted value with spaces written to `$GITHUB_ENV`** (ADR 0169, C-15): `echo
  "FLAGS=--target ${{ matrix.target }}" >> $GITHUB_ENV` sets FLAGS alone, rather than counting as
  a line that may set any variable, so the job's other variables are read exactly.
- **A hosted sandbox with no credential is told its platform's, not to sign in** (C-140, C-141,
  C-142): in a Cursor cloud agent's sandbox, the session hushrun asks for with Cursor's ID token
  is no longer dropped when it fails: `whoami`, `doctor` and `hushrun run` say what was tried and
  what came of it, such as the server's `Cursor team … isn't linked to acme: an owner or admin
  links it on the dashboard's Agents page`, or the socket's error. In any hosted platform's
  sandbox, those lines name that platform's credential (`HUSHRUN_AGENT` for Claude Code on the
  web, the linked Cursor team, Copilot's setup steps, Codex's `HUSHRUN_BEARER`) and never
  `hushrun login` or `HUSHRUN_TOKEN`. doctor's `credential` line is a warning when a named
  backend gets nothing, and `shared` is no longer `ok` when the server refused this sandbox:
  doctor, `whoami`, `ready` and `hook session-start` read one answer to whether results are
  shared, and with results off its `credential` and `shared` lines say why. doctor says `Cursor
  cloud agents' sandbox`. `hushrun init`'s plan in a hosted sandbox names the credential in the
  same words, and says `What only a person can do, in Cursor cloud agents' settings`.
- **The agent cloud probe asks a host under `*.r2.cloudflarestorage.com`**
  (`scripts/agent-cloud-probe.sh`), which the allowlist's wildcard covers, instead of the apex,
  which it doesn't, and says that an HTTP status or a TLS handshake failure from it means the
  storage service was reached.

## [0.22.0] - 2026-11-30

### Changed

- **Exit code 12 for a pull with nothing published** (B-240, K-15, C-168): `hushrun build pull`
  and `hushrun packages pull` exit 12, not 1, when the registry holds nothing under the tag, so a
  repository with no baked store or package store yet can be told from a pull that failed.
  `hushrun hook session-start` says `none published yet` for such a step instead of `failed (exit
  1)`, so a session in a repository that hasn't baked one isn't told a step failed. Other failures
  still exit 1.
- **`hushrun hook session-start` pulls the package store** (C-168): `packages pull -q` runs
  between `build pull` and `fetch`, within the same budget, and the `Setup:` line names it.

### Added

- **`hushrun init --agent-clouds antigravity`** ([ADR 0165](docs/adr/0165-a-session-start-in-antigravitys-format.md),
  C-145): writes a `hushrun` group in Google Antigravity's `.agents/hooks.json`, beside the
  team's own groups, whose `SessionStart` runs `hushrun hook session-start --format antigravity`
  (`timeout` 60) and whose `Stop` runs `hushrun hook stop --format antigravity` (`timeout` 30),
  each printing `{}` if hushrun can't start. A `hushrun` group already there stays as it is. init
  points at `recipes/agent-clouds/antigravity-env-setup.sh` for the remote project's Environment
  setup, which it can't write. New contract: the `--agent-clouds` word `antigravity`.
- **Recipes for Google Antigravity Remote Agents** (ADR 0163): `recipes/agent-clouds/antigravity-env-setup.sh`,
  the remote project's Environment setup script, installs hushrun if it is missing, pulls the
  baked store and the package store (as root, through `sudo -n` and then given to the agent's
  user, or into folders under `$HOME` that `~/.profile` names), runs the install command through
  `hushrun packages exec`, writes `hushrun packages env`'s variables to the profile, and fetches
  the newest results; it always exits 0. `recipes/github/packages-bake.yml` publishes the package
  store on each push to the default branch into hushrun's registry (`--oci hushrun`, with the job's
  ID token), or, as its comments show, into a registry of the team's own.
- **Antigravity's Remote Agents as a hosted sandbox** (C-140, C-23). `HUSHRUN_SANDBOX=antigravity-remote`
  makes a run the sandbox of Google Antigravity's Remote Agents: local, beside `CI=true` too, with
  Antigravity as the agent the pre-push hook refuses, and `hushrun hook session-start` acting
  there. No variable of its own is known yet, so nothing else names it; `ANTIGRAVITY_AGENT` alone
  stays Antigravity on a person's machine. `hushrun doctor` names the platform and the hosts its
  network settings need to allow, with the registry of the image `HUSHRUN_PACKAGES_IMAGE` names
  when it's set.
- **Antigravity's hooks** ([ADR 0165](docs/adr/0165-a-session-start-in-antigravitys-format.md),
  C-168, C-169): `hushrun hook session-start --format antigravity` prints its lines as Google
  Antigravity's `injectSteps` JSON, one system message, and `{}` where it has nothing to say.
  Plain text stays the default. The new, hidden `hushrun hook stop` sends what waits on this machine
  once the agent is idle (`fullyIdle` true or absent), prints nothing on stdout (`{}` with
  `--format antigravity`) and always exits 0. New contract: the `--format` value `antigravity`,
  which only those two commands take.
- **`hushrun hook session-start` reads the hook's payload, and runs its steps once per commit**
  (C-168): it reads stdin (at most 1 MiB, never logged) for the workspace's folder when it starts
  outside the checkout. A second start on the same commit within 10 minutes, such as a subagent's,
  skips the steps and says what the first said (`<cache dir>/session-start.stamp`). A lock keeps
  two starts, or a start and a pull an earlier one left running, from pulling at once.
- **`hushrun packages pull`** ([ADR 0163](docs/adr/0163-a-package-store-pulled-into-a-sandbox.md),
  K-15): puts the repository's newest package store at `/hushrun-packages` (or
  `HUSHRUN_PACKAGES_LOWER`, or `--to`) from its registry, for a sandbox with no Dockerfile, such as
  Claude Code on the web. It works like `hushrun build pull` and shares its code: the same image
  and credential rules (`HUSHRUN_REGISTRY_TOKEN`, the backend's own token only to its own registry,
  or none), the same download beside the destination, and the same swap once the store checks out.
  It checks every file's bytes and K-7's trust: a signature must verify when `hushrun.yaml` names
  signers, and a store whose every part a lockfile checks is taken unsigned. It keeps files'
  run bits and the links that stay inside their part. When the folder holds that store already, it
  downloads nothing. It has `--image`, `--tag`, `--platform`, `--resolve`, `--force`,
  `--require-signed` and `-q`. New contract: `hushrun.packages-pull/v1`
  (`docs/schemas/packages-pull.v1.schema.json`), the step outputs `hushrun-image-digest` and
  `hushrun-packages-identity`, the variable `HUSHRUN_PACKAGES_IMAGE`, which names the image
  when `--image` doesn't, and the variable `HUSHRUN_PACKAGES_REGISTRY_TOKEN`, a pull token for the
  package store's registry alone, read before `HUSHRUN_REGISTRY_TOKEN`, so a package store on a
  registry of your own and a baked store on hushrun's each get their own token.
- **`hushrun packages bake --oci REPOSITORY | --oci-dir DIR`** (K-14): also publishes the store as
  an image of one layer, the archive `--tar` writes byte for byte, so the same store uploads
  nothing again. It is tagged `hushrun-packages-<platform>-<identity>` and, from CI on the default
  branch, `hushrun-packages-<platform>-latest`. The signature is the store's own. The bake's JSON
  gains `image`.
- **`hushrun packages bake --oci hushrun` publishes into hushrun's own registry** (K-14,
  [ADR 0163](docs/adr/0163-a-package-store-pulled-into-a-sandbox.md)), as does `--oci` naming a
  repository on the backend's registry host. From CI on the default branch, the job's own ID token
  (settled before the fetch, ADR 0102) asks the backend for a push grant
  (`POST v0/packages/images/grant`): a password for the repository's image and its two tags. The
  layer and config go up in chunks of at most the grant's `chunk_bytes` (16 MiB), each unless the
  registry holds it; then the fixed tag, then the moving one. A fixed tag that names another image
  stays, with a line; a moving tag a newer run holds stays too, and the bake still exits 0.
  Without a CI job's credential the bake stops before it fetches (exit 2) and says why; a refused
  grant (403 `not_publisher`, 404, 409 `name_taken`, 429) exits 1 with `build bake --oci
  hushrun`'s words. Sandboxes pull it with no variable: `HUSHRUN_PACKAGES_IMAGE` is only for a
  store on another registry. `hushrun-artifact` gains chunked blob uploads for that registry;
  every other registry still gets one streamed PUT per blob.
- **Cursor's Build starts with the baked store and the newest results**
  ([ADR 0164](docs/adr/0164-a-cursor-build-that-starts-warm.md), C-145).
  `hushrun init --agent-clouds cursor` writes `.cursor/hushrun-install.sh` and points
  `.cursor/environment.json`'s `install` at it, after the command already there. Cursor runs that
  script while it builds the environment, so a new agent boots with `/hushrun` and fetched results
  on disk. The pull needs root or passwordless sudo. The Dockerfile recipe no longer pulls: a pull
  in a layer would stay until the Dockerfile changed. The `stop` hook is unchanged.

## [0.21.1] - 2026-11-28

### Fixed

- **`hushrun why` takes a path from the repository's root in any folder** (C-37,
  [ADR 0073 amendment 1](docs/adr/0073-hushrun-why.md)). In `back/`,
  `hushrun why test back/tests/api.rs` asked about `back/back/tests/api.rs` and said it isn't a
  file of the check's scope, though the help says the path is from here or from the root. A path
  is read from here when something is at it, else from the root when something is at it there. A
  path that names a file both ways is the one from here.

## [0.21.0] - 2026-11-28

### Changed

- **Rust tests one by one on a fresh machine** ([ADR 0162](docs/adr/0162-rust-tests-listed-before-the-run.md),
  C-146, C-39). Under `cargo nextest run` with `tests.unit: test`, the plan lists each test
  binary's tests (`--list --format terse`, as nextest does) and keys every one the static map can
  map, so a CI runner with no store of its own reuses the tests that passed before from the
  results alone. It used to know a test only once it had run on the same machine, so CI ran every
  test of each binary that changed. A binary whose list can't be read keeps the tests this
  machine ran, and the run says so once.

### Fixed

- **An audited test of a binary that passed whole runs** (C-34, C-39). With `tests.unit: test`,
  when the audit drew a test of a Rust test binary the plan could reuse whole, the binary stayed in
  the list the target runner skips, so the test never ran though the run said it did.
- **A test binary with no tests no longer hides the count of tests.** A binary reused whole that
  lists no test counts as one with none, so the plan's line and the last line count tests
  (`reusing 2,049 tests saved about …`) instead of test binaries.
- **Rust tests one by one** ([ADR 0145 amendment 1](docs/adr/0145-rust-tests-by-a-static-map.md)):
  a test that reads a source at compile time (`include_str!`, `include_bytes!`, `include!`) runs
  again when that file changes. It was reused, since the map reached nothing of the file it read
  as text. A path the map can't tell makes the test keep its binary's reads.

## [0.20.1] - 2026-11-27

0.20.0 was tagged but never published: its Windows builds failed. This is the first release with
0.20.0's changes, listed under it below.

### Fixed

- The CLI builds for Windows again: the Xcode service's socket code is built on Unix only.

## [0.20.0] - 2026-11-27

hushrun in agent clouds ([ADR 0140](docs/adr/0140-hosted-agents-sandboxes-are-local.md)): a
hosted agent's sandbox is local, whatever CI it sets, and `hushrun doctor` says what it needs.

Gradle's tasks shared between machines ([ADR 0104](docs/adr/0104-gradle-build-blocks.md)): in a
run that shares, hushrun is the remote build cache of a Gradle build, so an Android or JVM
project's new branch starts from what main's CI already ran.

### Changed

- **A unit result says what it is, and what hushrun saw of it** ([ADR 0147](docs/adr/0147-flaky-tests-from-evidence.md),
  C-160 to C-163). Contract changes, all additive, in the body of `POST {base}/v0/runs/{key}`
  and in this machine's `hushrun.unit-run/v0` files:
  - each unit result may carry `level` (`test`, or `file` for a test file none of whose tests
    recorded a fail of its own), so a failure is said once, by the smallest unit that holds it;
  - `"again": "pass"` on a fail whose second run in the same run passed (the run already said
    `it may be flaky`); the fail is still what is recorded;
  - `"retried": true` when the runner retried a test and its tries didn't end the same: Cargo
    under `cargo nextest run`, Gradle's test-retry plugin, Maven's `rerunFailingTestsCount` and
    `meson test --repeat`. Their result stays a fail;
  - a run's result gains `units.audited`, how many of those that ran the plan's audit ran
    (`run-result.v0.schema.json`);
  - the facts an adapter writes (`hushrun.unit-facts/v1`) gain a test's `retried`.

  A server from before these fields ignores them. No name or path is sent.
- **A failed test says how often it failed and passed on the same files** (C-164 to C-166). The
  answer to the request that records a run may name its fails the organization saw fail and pass
  on the same files in the last 30 days; hushrun reads at most 64 KiB of it. Today's
  `… failed, then passed when it ran again: it may be flaky` line gains `; that makes <n> times in
  the last 30 days`, another such fail gets `… failed; it has failed and passed on the same files
  <n> times in the last 30 days, so it may be flaky: run it again before you change code for it`,
  at most five lines and a count of the rest, and on GitHub the step summary lists them under
  `### <NAME>: tests that may be flaky`. The `it may be flaky` line of a second run now comes
  after the record's lines, so it can carry the history. `hushrun why NAME UNIT` adds `it has
  failed and passed on the same files <n> times in the last 30 days, last on <date>` from one
  `GET {base}/v0/units/flaky` (C-167); a server without it adds nothing.
- **The agent's guide and skill say what to do with a test that may be flaky:** run it once more
  before changing code for it, don't delete, skip or rewrite it, and name it when reporting back.
  The skill is revision 4: `hushrun skill update` writes it, and `hushrun ready` says a copy of
  revision 3 is older.
- **No time limit decides what a build reuses** ([ADR 0144](docs/adr/0144-no-time-limit-decides-what-a-build-reuses.md)):
  what one machine reuses of another's no longer depends on how loaded either was.
  - **Uploads:** the end of a `hushrun run` waits for every upload the run built, on a person's
    machine, in a sandbox and in CI alike, then closes its manifest. On a terminal it says
    `uploading N blocks before the run ends`, and Ctrl-C leaves the rest for the next run. This
    replaces the 5 seconds on a person's machine, and the 20 seconds or 2 minutes (at most a
    quarter of the compiles' cost) in CI.
  - **Downloads** are waited for to their end, whatever the link or the compile they save. A
    Go, Gradle, C, C++ or Xcode fetch waits for the check's `open` and its manifest, and a rustc
    question that comes before `open` answers waits for it.
  - **CI's `open` and other checks:** a CI job waits for `open` however long it takes, and so do
    vouches, a baked store's check, a sandbox's check of what cargo can't see (B-23) and
    `hushrun build fetch`.
  - **Only silence ends a wait:** the relay writes a heartbeat while it works, Gradle's and
    Maven's caches an interim `102 Processing`, and every wait ends only on 30 seconds of silence:
    a frozen relay or a backend that stopped answering.
  - The line for a CI job whose backend fails is now `build reuse is off for this run: the
    backend didn't answer`.
- **`hushrun.whoami/v1`'s `credential`** adds `session`, `bearer` and `proxy`.
- **A hosted platform's own variable makes a sandbox** (C-140): `CLAUDE_CODE_REMOTE` (Claude Code on
  the web), `CURSOR_AGENT_SOCKET` (Cursor's cloud agents), `COPILOT_AGENT_SESSION_ID` (Copilot's
  cloud agent, unconfirmed) and `CODEX_PROXY_CERT` (Codex cloud, unconfirmed) make a run local
  beside `CI=true` and beside a named CI's variable, such as `GITHUB_ACTIONS`. An explicit
  `HUSHRUN_PROVIDER` still wins. A coding agent's own variable, such as `CLAUDECODE`, makes a run
  local beside a bare `CI=true` only. In such a sandbox, GitHub's ID-token variables read as unset:
  a sandbox never records as CI.

### Added

- **`hushrun hook session-start`: a cloud session starts warm, and Claude knows what passed**
  ([ADR 0161](docs/adr/0161-a-session-start-that-warms-and-tells.md), C-168). In a hosted
  agent's sandbox (C-140's platforms), it runs `hushrun build pull`, then `hushrun fetch` when
  the sandbox has a credential. Then it prints at most 10 lines on stdout: how many checks this
  exact code already passed, which are left to run here and which to CI, whether results stay on
  this machine (with a pointer to `hushrun doctor`), and to run what `hushrun ready` lists before
  pushing. Claude Code adds those lines to Claude's context. It always exits 0, within `--budget`
  (45 s by default). A step still running then goes on in the background, with its output in
  `session-start.log` in hushrun's cache directory. Elsewhere it does nothing.
- **`hushrun init --agent-clouds claude-code` writes the new hook** (C-145): `SessionStart` runs
  `[ "$CLAUDE_CODE_REMOTE" != true ] || hushrun hook session-start || true` with `"timeout": 60`.
  An earlier init's `build pull` hook is replaced in place, and every other entry stays. Run init
  again to move to it. The old hook still works. Contract change, additive: a `timeout` field in
  the hook init writes.

- **Bun in the package store** ([ADR 0151](docs/adr/0151-baked-packages-bun-yarn.md), K-20):
  `hushrun packages bake --out DIR` downloads the tarballs `bun.lock` names, each checked against
  its `integrity`, with no tool run, and `hushrun packages exec -- bun install --frozen-lockfile`
  unpacks each one the lockfile still names into Bun's cache, so a sandbox installs with no
  registry to reach. The lockfile is the evidence, so an unsigned store is read.
- **Yarn in the package store** ([ADR 0151](docs/adr/0151-baked-packages-bun-yarn.md)): `hushrun
  packages bake --out DIR -- yarn install` keeps Yarn 4's cache zips, or Yarn 1's offline mirror,
  and `hushrun packages exec -- yarn install` copies in each file `yarn.lock` still hashes, into
  Yarn 4's cache or into a mirror beside Yarn 1's cache that the install is pointed at. A Yarn 2 or
  3 lockfile isn't read.
- **pnpm in the package store** ([ADR 0150](docs/adr/0150-baked-packages-pnpm.md), K-18): `hushrun
  packages bake --out DIR -- pnpm fetch` keeps pnpm's store as a part, and `hushrun packages exec --
  pnpm install --frozen-lockfile` copies it into the store pnpm uses before the install, every file
  checked as it is copied, so a sandbox installs with no registry to reach. `hushrun packages
  restore` does the copy alone. `hushrun run` gives a check nothing for it: no key changes.
- **npm in the package store** ([ADR 0150](docs/adr/0150-baked-packages-pnpm.md), K-19): `hushrun
  packages bake --out DIR -- npm ci --ignore-scripts` keeps the tarballs of npm's cache, and
  `hushrun packages exec -- npm ci` copies into npm's cache each tarball the lockfile names now,
  checked against its `integrity`. The lockfile is the evidence, so an unsigned store is read.
- **Bundler in the package store** ([ADR 0156](docs/adr/0156-baked-packages-bundler.md), K-45):
  `hushrun packages bake` keeps the `.gem` files a Gemfile.lock names as a part, fetched by
  `bundle cache --no-install`, which runs no gem's install script. `hushrun packages exec --
  bundle install` copies each gem the lockfile names into the gem cache Bundler already uses, so
  it installs without downloading it, to the same paths; `hushrun packages restore` does the copy
  alone. hushrun sets no variable for it. Where the Gemfile.lock has `CHECKSUMS`, each gem is
  checked against it and the part needs no signature; otherwise it is read as a signed part is.
- **Composer in the package store** ([ADR 0155](docs/adr/0155-baked-packages-composer.md)):
  `hushrun packages bake --out DIR -- composer install --download-only --no-scripts --no-plugins`
  keeps the archives of Composer's cache, and `hushrun packages exec -- composer install` copies
  into Composer's cache each archive `composer.lock` names now, so `vendor/` installs with no
  registry to reach, the same `vendor/` a network install writes. Read on a signature, since a
  lock's `shasum` is usually empty. `hushrun run` gives a check nothing for it: no key changes.
- **Baked packages, the format** ([ADR 0149](docs/adr/0149-baked-packages.md)): a package store,
  a folder beside the baked store that holds a repository's downloaded packages, one part per
  package manager in the tool's own cache layout, every file listed with its SHA-256 (K-1 to
  K-3), its state for a run and what lets a run read it: a signature by a signer `hushrun.yaml`
  names, or `HUSHRUN_PACKAGES_LOWER_UNTRUSTED=1` outside CI (K-7, K-8, K-11, K-12). A run finds
  it at `HUSHRUN_PACKAGES_LOWER` or `/hushrun-packages`; `HUSHRUN_PACKAGES=off` turns it off.
  - **`hushrun packages bake --out DIR -- COMMAND`** runs the check's own build with Gradle's user
    home and Maven's local repository at folders of its own and keeps what they downloaded;
    `--harvest gradle=FOLDER` or `--harvest maven=FOLDER` takes a cache the job already filled.
    It signs as `hushrun build bake` does (`--signing-key`, or a CI job's ID token), and a run
    reads a store signed by a signer `hushrun.yaml` names under `build: baked: signers:`, in CI
    too.
  - **Readers:** Gradle reads its part in place through `GRADLE_RO_DEP_CACHE`, Maven through
    `-Dmaven.repo.local.tail=` in `MAVEN_OPTS`, in `hushrun run` (build reuse on or off) and in
    `hushrun packages exec -- COMMAND`; `hushrun packages env` prints them. A tool finds what
    the store lacks online, as before: hushrun sets no offline switch.
  - `hushrun packages status`, `verify` (every file against its row) and `restore`.
  - `bake --tar FILE` writes the store as one archive for `tar -x -C /`, the same bytes for the
    same store; `--no-build` runs no build and takes only `--harvest`'s caches; a bake whose
    `--out` already holds these parts for these build files changes nothing, unless `--force`.
  - **pip and Poetry** ([ADR 0153](docs/adr/0153-baked-python-packages.md)): a `pip` part holds
    the files a requirements file with hashes names, fetched by `pip download` with no build to
    name, and pip reads it through `PIP_FIND_LINKS` when it can't reach its index. A `poetry`
    part holds Poetry's downloads, fetched by the bake's COMMAND; `hushrun packages exec`, `env`
    and `restore` copy each file `poetry.lock` still names, after checking its hash, into
    Poetry's own cache, and Poetry then downloads none of them. Both are checked against their lockfile, so an unsigned store's pip
    and Poetry parts are read by any run, in CI too. `uv` has no part: nothing uv reads can come
    from a store without rewriting `uv.lock`.
  - **vcpkg** ([ADR 0159](docs/adr/0159-baked-packages-vcpkg-conan.md)): a `vcpkg` part holds
    vcpkg's asset cache, which `hushrun packages bake -- vcpkg install --only-downloads` fills,
    and vcpkg reads it as one more asset source through `X_VCPKG_ASSET_SOURCES`. vcpkg checks
    every file against its portfile's SHA-512, so any run reads the part, signed or not. An asset
    source of the person's leaves it alone, with a line, since vcpkg reads only one. There is no
    Conan part: `conan cache restore` writes what its archive says, outside the cache too.
- **Baked packages for NuGet** ([ADR 0154](docs/adr/0154-baked-packages-nuget.md)): a `nuget`
  part, a global packages folder that `dotnet restore` reads in place as a fallback folder
  through `NUGET_FALLBACK_PACKAGES`. A bake's build fetches into a `NUGET_PACKAGES` of its own;
  `--harvest nuget=FOLDER` takes a filled global packages folder. Folders the person already
  names in `NUGET_FALLBACK_PACKAGES`, or a NuGet.Config's fallback folders, which the variable
  replaces, come first.
- **Baked packages for SwiftPM** ([ADR 0158](docs/adr/0158-swiftpm-packages.md)): a package
  store's `swiftpm` part holds the bare clones of SwiftPM's cache, and `hushrun packages
  restore`, `exec` and `env` copy each one a `Package.resolved` pins into the user's SwiftPM
  cache, hashing every file as they copy it, so that SwiftPM resolves the pinned revisions
  offline. A file the cache holds is left as it is. `hushrun packages bake` runs `swift package
  resolve` itself, no command needed; `--harvest swiftpm=FOLDER` takes a filled cache. The part
  needs a signature, since git checks no file of a clone it copies from a folder.
- **Baked packages for Cargo and Go** ([ADR 0152](docs/adr/0152-cargo-and-go-packages.md)): a
  package store's `cargo` part holds `.crate` files, and `hushrun run` copies each one the run's
  cargo home lacks into it before COMMAND, only when its SHA-256 is the checksum `Cargo.lock`
  pins (cargo checks none for a file already in its cache); `hushrun packages restore` does the
  same for a setup script. Its `go` part is Go's first proxy: `GOPROXY=file://…,` then the proxies
  Go would use, and Go checks each module against `go.sum`. It is left alone where Go would take
  a module `go.sum` lacks unchecked (`GOPRIVATE`, `GONOSUMDB`, `GOSUMDB=off`). Both are checked
  against the lockfile, so any run reads them unsigned, CI included. `bake -- COMMAND` runs the
  fetch with `CARGO_HOME` and `GOMODCACHE` at its own folders; `--harvest cargo=FOLDER` and
  `--harvest go=FOLDER` take a filled cargo home or module cache.
- **Baked packages for Hex** ([ADR 0157](docs/adr/0157-baked-hex-packages.md)): a package store's
  `hex` part holds Hex's tarballs, baked by `hushrun packages bake --out DIR -- mix deps.get` with
  Hex's cache, `deps` and `_build` at the bake's own folders, so the checkout's are left as they
  were. `hushrun packages exec`, `env` and `restore` put each tarball whose SHA-256 is `mix.lock`'s
  outer checksum into the run's Hex cache, and `mix deps.get` then unpacks `deps/` with no tarball
  downloaded; `mix deps.compile` runs as before. Checked against the lockfile, the part is read
  unsigned by any run, CI included. A `mix.lock` in a form hushrun doesn't read leaves the part
  out, with a line. The seed is pnpm's and npm's, which may now link a part's files where the part
  allows it (Hex's) instead of copying them.
- **Rust tests one by one** ([ADR 0145](docs/adr/0145-rust-tests-by-a-static-map.md)): with
  `tests.unit: test` and `cargo nextest run`, a Rust test that already passed is left out when
  nothing it can reach changed, by a static map of the workspace's sources made with
  rust-analyzer's index (C-146 to C-152). No coverage and no tracing are used.
  - What the map can't show counts on the safe side. A call to a trait method counts every
    implementation, a type counts the `impl` blocks that name it, and a macro counts its
    definition and every name its body can resolve to. A procedural macro of the workspace makes
    the test keep its binary's reads.
  - A test that can start a binary of the workspace (`CARGO_BIN_EXE_…`, `Command::new` of a path)
    keeps its binary's reads, as does every test when rust-analyzer is missing or fails. The run
    says why once, with `rustup component add rust-analyzer` for a missing one.
  - rust-analyzer's index is kept in hushrun's cache by the files it was made from.
  - The target runner leaves the reused tests out of the list it passes on to nextest. The plan
    names their binaries in `hushrun.json`'s `testBinaries`, and the runner's facts name the tests
    left out in `leftOut`.
  - `cargo test` keeps reusing whole test binaries, and a check with `unit: test` says why once.

- **Maven's modules shared through Apache's build cache extension, kind `maven/1`** (B-170 to
  B-177, ADR 0113, a draft). In a run with a relay, in a Maven build whose `.mvn/extensions.xml`
  loads `maven-build-cache-extension`, `hushrun run` serves the extension's remote cache on the
  loopback, under a token made for the run, and gives Maven its URL in `MAVEN_OPTS` (merged with
  the Maven test adapter's). A module's `buildinfo.xml` and the files it names are one block,
  checked whole, `buildinfo.xml` kept in a canonical form; it is searched for the machine's folders
  before it may leave, fetched only where the check's `maven/1` manifest names it, and never
  audited or compared. Its blocks go up as class `other`, so two builds whose jars differ in a
  date never suspend the module's key ([ADR 0146](docs/adr/0146-tool-keyed-blocks-go-up-as-other.md)).
  A run whose Maven skips tests shares nothing it builds. The summary says
  `build: maven: N modules: …`. A build without the extension, or with a remote of its own, is
  said in one line. Not yet in baked stores or `hushrun build fetch`.
- **Svelte's tests reuse** (C-62 to C-65, ADR 0109). With Vitest, `.svelte` components are
  sources, vite-plugin-svelte's, SvelteKit's and Testing Library's `svelteTesting()` plugins are
  known, what a Svelte preprocessor reads (its `dependencies`) is read by whoever runs the
  component, the Svelte config and what it imports are config files, and SvelteKit's env entry and
  `.env` files are too, so SvelteKit 2's `$env/*` and `__sveltekit/*` modules no longer make a test
  file `not observed`. Before, every test file of a Svelte project was `not observed`. Fixed on
  the way, for every framework: a Vitest test in jsdom or happy-dom failed to load hushrun's setup
  file (`Cannot find module '/@fs/…'`), which Vite now serves (`server.fs.allow`, as ADR 0108
  has it).
- **C and C++ without CMake, and `meson test`** (B-230 to B-238, C-102 to C-105, ADR 0119). Inside
  `hushrun run`, GNU Make's commands (plain Makefiles and autotools ones) find hushrun's compiler
  programs first on `PATH` through `MAKEFILES`, a `ninja` COMMAND on a handwritten `build.ninja`
  gets them too, and `meson setup` in a Meson repository names its compilers through CMake's
  launcher indirection: their objects are reused and shared as `cc/1` blocks. `cmake` and `meson`
  started from make's commands, and the Rust linker, never see the programs; autoconf's and
  Meson's configure checks aren't stored. With `tests: reuse`, `meson test` reuses test programs
  and tests one by one, as CTest does. New variables COMMAND gets: `MAKEFILES` (the hook first,
  the person's after it) and, in a Meson repository, `PATH` with hushrun's `meson` first.
- **`xcodebuild test`'s test targets and tests** (C-110 to C-113, ADR 0121): with `tests: mode:
  reuse` on macOS, an Xcode project's unit-test and UI-test bundles are units, read from
  `project.pbxproj` (build phases, synchronized folders, local packages, the targets they depend on
  and the app that hosts them), and with `unit: test` each XCTest and Swift Testing test is reused
  on its own. hushrun's `xcodebuild` on `PATH` adds `-skip-testing:` and a result bundle, and reads
  outcomes with `xcresulttool` (Xcode 16 and later). `xcrun xcodebuild`, `test-without-building`,
  `-xctestrun` and repeated runs are refused, said once. SwiftPM's compiles outside Xcode aren't
  reused yet: the ADR says how they will be.
- **C++ test programs started directly, test by test** (C-106 to C-108, ADR 0120). `hushrun run
  NAME -- build/tests/t_calc` with a GoogleTest or Catch2 3 program of a CMake build directory
  reuses each test that passed on the files the program is built from, leaving tests out through
  `GTEST_FILTER` or Catch2's `TESTBRIDGE_TEST_ONLY` and reading GoogleTest's XML or Catch2's
  JUnit file, with COMMAND as written. doctest and Catch2 2 programs are said not to be observed.
  C++20 sources that import no module are now stored and reused with clang (an empty CMake module
  map adds nothing, B-241), clang's precompiled header is counted as `pch` (B-242), and clang 15
  to 18, whose compiles all failed through the launcher, get no include-graph variables (B-243).
- **`hushrun build pull`** (B-240, [ADR 0143](docs/adr/0143-a-baked-store-pulled-into-a-fixed-sandbox.md)):
  the repository's newest baked store from the backend's registry, checked (and its signature, when
  `hushrun.yaml` names signers) before it replaces `/hushrun` or `HUSHRUN_BUILD_LOWER`
  ([ADR 0148](docs/adr/0148-a-pull-that-says-what-it-pulled.md)): a pull into a
  folder that holds the store the image names already downloads nothing (`--force` pulls anyway);
  each layer goes to disk as it arrives, never into memory whole; `--resolve` prints
  `<image>@<digest>` only; `--format json` gives `hushrun.build-pull/v1`; `--require-signed`
  refuses a store no named signer signed; the line names the whole digest; an image on another
  registry is pulled with docker's credentials; a session the registry refuses is told which token
  to set. Tested against Distribution and zot.
- **`hushrun build bake`'s step outputs** (B-244): `hushrun-image`, `hushrun-image-digest`,
  `hushrun-image-tag`, `hushrun-image-published` and `hushrun-manifest`, on GitHub Actions and, with
  `HUSHRUN_BAKE_ENV`, in a GitLab dotenv file; `init --bake` wires both up. `build pull` writes
  `hushrun-image-digest` and `hushrun-manifest`.
- **Recipes per agent cloud** in `recipes/agent-clouds/`, and a Dev Container Feature in
  `features/src/hushrun`, to publish as `ghcr.io/hushrun/features/hushrun`.
- **A results outbox** (C-143, [ADR 0142](docs/adr/0142-results-that-wait-and-what-a-sandbox-fetches.md)):
  outside CI, a result whose backend couldn't be reached waits in `<cache dir>/outbox/` for 7 days,
  and the next run, `hushrun ready` or the new `hushrun flush` sends it. While the backend is out of
  reach, lookups read it, so a check this machine passed still skips.
- **`hushrun fetch`** (C-144): for a setup script, the newest result of every check of the tree, kept
  for 24 hours, and the compiled code `hushrun build fetch` fetches.
- **`hushrun init --agent-clouds`** (C-145): end-of-session hooks that run `hushrun flush` for Claude
  Code, Cursor and Copilot, Copilot's setup steps and a dev container's feature, for the clouds the
  team uses. The AGENTS.md block says to run `hushrun flush` before finishing.
- **Sessions** (C-142, [ADR 0141](docs/adr/0141-credentials-a-sandboxs-network-adds-and-sessions.md)):
  `hushrun login --session` swaps an agent token, a Cursor cloud agent's ID token (minted over
  `CURSOR_AGENT_SOCKET`) or a GitHub Actions job's ID token for a session of one repository, saved
  in `sessions.json` beside the credentials, which runs then use. A Cursor cloud agent's run gets
  one by itself.
- **`HUSHRUN_AUTH=proxy` and `HUSHRUN_AUTH=bearer`** (C-141): a sandbox whose network adds the
  credential, and a bearer agent token with no key. `hushrun token create --bearer` makes one. In a
  hosted sandbox, a placeholder in `HUSHRUN_TOKEN` is sent as it is.
- **`hushrun doctor` in a sandbox** (C-140), or with `--hosts`: the platform, where the credential
  comes from, whether each host answers over TLS, the allowlist's exact entry and what is shared.
- **`scripts/agent-cloud-probe.sh`**: what a sandbox looks like to hushrun, with variable names only.
- **unittest and Django's `manage.py test`, reused by test module and by test** (C-66 to C-69,
  [ADR 0110](docs/adr/0110-unittest.md)). `python -m unittest …`, `manage.py test …`,
  `django-admin test` and `python -m django test`, also after `uv run`, `poetry run` and the like
  and through `coverage run`, get an observed adapter of their own instead of pytest's, which saw
  nothing of them. It loads through a `sitecustomize.py` first on `PYTHONPATH`, which runs the one
  it hides first, keeps COMMAND as written, and drives the observer pytest's adapter drives, now
  `hushrun_observe.py` beside pytest's plugin. A unit is a test module by the pattern discovery
  uses (`discover -p`, Django's `--pattern`, `test*.py`); a test's id is `Class.method`;
  `setUpModule` and `setUpClass` are shared setups; a failing `tearDownClass` keeps no pass for
  the tests it served. A Python started with `-I`, `-E` or `-S`, COMMAND's own `env PYTHONPATH=…`
  and Django's `--parallel` are said once, and everything runs. Needs Python 3.10 or later; 3.12
  or later to watch each test. Two fixes reach pytest's adapter too: the observer's import hook no
  longer fails an import C makes with no Python frame, and an SQLite `mode=memory` URI (Django's
  and pytest-django's test database) is no file read. Python's C extensions get no build blocks:
  setuptools takes its compiler only from `CC`, which hushrun doesn't set, and pip's isolated
  builds replace `PYTHONPATH` (ADR 0110).
- **Kotlin Multiplatform's test tasks are test files** (C-94 to C-97, B-210, ADR 0117): the
  Gradle adapter follows Kotlin/JS, Kotlin/Wasm and Kotlin/Native test tasks (`jsNodeTest`,
  `wasmJsNodeTest`, `linuxX64Test`…) as it follows `Test` tasks, each class named by the file
  that declares it and left out, whole or test by test, through Gradle's filter, so a
  `commonTest` class is one test file on every platform. Kotest's specs are pinned as units left
  out whole. `hushrun init` takes `allTests`, `jvmTest`, `jsTest`, `testDebugUnitTest` and `testReleaseUnitTest` as
  test checks. The Gradle cache's line of tasks that stay on the machine names them, such as
  kapt's `kaptGenerateStubsKotlin`, whose stubs hold their sources' paths.
- **Node's test runner and Mocha reuse test files and tests** (C-54 to C-57, ADR 0107): with
  `tests: reuse`, `node --test` (Node 22.15 or later) and Mocha 10 and 11 skip the test files, and
  with `unit: test` the single tests, that already passed on the files they read, loaded through
  `NODE_OPTIONS` with no file of the repository changed. Node's runner is watched per test file's
  process and chooses its files by its own patterns; Mocha loads every spec file as usual and has
  the reused tests taken out of their suites before any hook runs, a spec file with a root hook
  being read by all. `--watch`, `--test-isolation=none`, Mocha's `--parallel` and `--dry-run` run
  as written and say why. Plain JavaScript has no compile step to reuse: no build-block kind.
- **`mix test` reuses ExUnit's test files** (C-114 to C-117, ADR 0122). With `tests` on, an
  Elixir project's `mix test`, an umbrella's included, loads hushrun's ExUnit adapter through
  `ERL_LIBS` and `ELIXIR_ERL_OPTIONS`, with nothing of the repository changed: each test file read
  what its code references to the end (Elixir's lexical tracker and Mix's compile manifests), what
  its own processes called (call counters by process), and the project's configuration, and the
  test files that already passed on those files are left out through ExUnit's own `exclude`
  filter. By test file only; `mix compile` shares nothing yet.
- **TypeScript compiles reused and shared, kind `tsc/1`** (B-100 to B-109, ADR 0106, a draft):
  inside `hushrun run`, in a checkout with a `package.json`, `NODE_OPTIONS` gets a hook
  (`--require`, added to what it had) and `HUSHRUN_TSC` the helper `hushrun-tsc`. A `tsc`,
  `tsc -p`, `tsc --build` or `tsc --noEmit` of TypeScript 4 to 6 is keyed by what it read through
  Node's `fs` (every file by its bytes, every path it looked at, folder it listed and link it
  resolved, the names it looked for above the checkout), and what it wrote, printed and exited
  with is put in place in another worktree, or downloaded where the org shares, without the
  compiler starting. `--watch`, `--extendedDiagnostics`, traces and `tsc -b --verbose` run as
  usual; `--build` over earlier `.tsbuildinfo` files isn't stored; TypeScript 7's native `tsc`
  gets nothing yet. The summary says `build: typescript: N compiles: …`.
- **Test reuse with TypeScript** (C-50, C-51): a Jest or Vitest adapter's `NODE_OPTIONS` goes
  after the build's hook instead of over it; the folders TypeScript lists for tsconfig's
  `include` while ts-jest resolves it are no longer read by the first test file of each Jest
  process, which ran every test file again with `isolatedModules`.
- **PHPUnit and Pest test files and tests reused** (C-90 to C-93, ADR 0116). With `tests:
  reuse`, a check that runs PHPUnit 10, 11 or 12 or Pest 3 or 4 (by name or path, through `php`,
  or as a `composer` script that runs one of them) is observed with no file of the repository
  changed: hushrun adds its directory to `PHP_INI_SCAN_DIR`, whose ini file prepends a file that,
  in PHPUnit's or Pest's own process only, adds a bootstrap of hushrun's ahead of the one PHPUnit
  would have loaded. A test file read what the process had included or opened by the end of its
  last test, but other test files it doesn't name; with `unit: test`, each test (its class, method
  and data set; for Pest, its name) is reused on its own. Leaving out removes tests from the suite
  PHPUnit is about to run, after its filters and before any hook, so a run all of whose tests are
  left out passes on PHPUnit 12 too. Not offered, said once: `php -n`, Pest's `--parallel`,
  listing and watching flags, and other majors. PHP has no compile step, so it has no build
  blocks.
- **Rust: doctests as units, and `cargo check` and `cargo clippy` as build blocks** ([ADR
  0112](docs/adr/0112-rust-doctests-checks-and-clippy.md), C-74 to C-77, B-160, B-161). `cargo test
  --doc` with `tests: reuse` runs only the doctests of the libraries whose files changed: hushrun
  stands in for rustdoc (`RUSTDOC`), and a library whose doctests already passed on what they read
  isn't handed to it. A compile that links nothing (`cargo check`, `--all-targets`'s tests,
  programs and proc macros) is stored as a library's check, where it was `built, not stored`; and
  `cargo clippy`'s workspace compiles, through clippy's driver, are blocks of their own, keyed by
  the driver's bytes, its `CLIPPY_` variables and where it looks for `clippy.toml`, their lints
  replayed. `cargo nextest run --archive-file`, and a `--partition` other than `hash:`, now say why
  their test files aren't observed instead of building the workspace or shifting tests between
  jobs.
- **`dotnet test` reuses test projects, and test methods one by one** (C-98 to C-101,
  [ADR 0118](docs/adr/0118-dotnet-test.md)). With `tests: reuse`, a C#, F# or Visual Basic test
  project (xUnit, NUnit, MSTest, through VSTest) that already passed on the files it and the
  projects it references compile is neither built nor tested again, and with `unit: test` only its
  tests that didn't pass run. hushrun names its own VSTest targets through `VSTestTargets`, so
  COMMAND, its `--filter` and its loggers stay as written. Microsoft.Testing.Platform projects and
  `dotnet test` of an assembly run unobserved, and the run says so. Compiles aren't reused: the
  SDK writes the commit into every assembly (ADR 0118, decision 11).
- **Gradle's remote build cache, kind `gradle/1`** (B-77 to B-83, draft). In a run with a relay,
  in a Gradle build whose settings file has ADR 0087's line, `hushrun run` serves Gradle's
  `HttpBuildCache` protocol on the loopback, at a port and with a token the store keeps from run to
  run so Gradle's configuration cache holds, and sets `HUSHRUN_GRADLE_CACHE`,
  `HUSHRUN_GRADLE_CACHE_TOKEN` and, unless a test adapter sets it, `HUSHRUN_GRADLE`. The script
  gives the build that remote unless the build set one. Entries are kept in a canonical form, so
  the same outputs have the same digest on every machine; they are checked whole, searched for the
  machine's folders before they may leave, fetched only where the check's `gradle/1` manifest
  names them, and never audited or compared, since Gradle's outputs needn't repeat. Its blocks go up
  as class `other`, so two executions whose outputs differ never suspend the task's key
  ([ADR 0146](docs/adr/0146-tool-keyed-blocks-go-up-as-other.md)). The summary
  says `build: gradle: N tasks: …`. A settings file without the line, a build whose build cache is
  off, and a port another run holds are each said in one line. Not yet in baked stores or `hushrun
  build fetch`.
- **Xcode's compilation cache, served by hushrun** (B-84 to B-92, ADR 0105, a draft): inside
  `hushrun run`, `xcodebuild` in a checkout with an Xcode project, workspace or Swift package gets
  Xcode 27's compilation cache through a service of the run (`XCODE_XCCONFIG_FILE`, with prefix
  maps for the checkout), kept on the Mac across checkouts and branches, and shared as blocks of
  kind `xcode/1` through the backend when the org shares compiled code, one manifest per Xcode
  build. `hushrun build xcode on|off|status` does the same for the Xcode app's builds with a
  LaunchAgent. `HUSHRUN_BUILD_XCODE=0` turns it off for a run. Not yet run against a real Xcode:
  the ADR lists what the first build on a Mac checks.
- **Bats test files and tests reused** (C-86 to C-89, [ADR 0115](docs/adr/0115-bats.md)): with
  `tests: reuse`, `hushrun run NAME -- bats …` (by name, a path or `npx`) leaves out the `.bats`
  files, or with `unit: test` the tests, that already passed on the files they read. A hook that
  `BASH_ENV` loads into every bash process notes the files each test's commands ran from: helpers
  it loaded, libraries it sourced, scripts it ran and what they sourced, so `reads: test` works. A
  reused test shows as `# skip reused by hushrun`, and bats' output is otherwise unchanged. bats-core
  1.10 or later, on Linux and macOS. `hushrun init` knows `bats` and `shellcheck`. Shell has no
  compile step, so there are no build blocks for it.
- **RSpec's and Minitest's test files and tests reused** (C-82 to C-85, [ADR 0114](docs/adr/0114-ruby.md)):
  with `tests: reuse`, `rspec`, `bin/rails test`, `rake test` and `ruby` (alone or after
  `bundle exec`) load hushrun's Ruby adapter through `RUBYLIB` and `RUBYOPT`, and a spec or test
  file that already passed on the files it read doesn't run again. What it read is the code of the
  repository that ran for it (one TracePoint per file, armed once per test), what that code
  requires and opens, to the end, and what code outside the repository loaded or opened while it
  or an earlier test file ran (Zeitwerk, Rails' initializers and fixtures). With `unit: test`,
  each RSpec example (`spec/cart_spec.rb::[1:2]`) and Minitest test (`CartTest#test_total`) is
  reused on its own, RSpec's left out by an exclusion filter before any of its hooks runs. Ruby
  3.1 or later, CRuby; Minitest 5 and 6, RSpec 3. Ruby has no compile step to reuse.
- **Go: coverage runs whole, files no test binary is built from rerun only what read them, and
  `runtime` is shared before Go 1.27** (C-70, C-71, B-150, ADR 0111). A `go test` with `-cover`, `-coverprofile`, `-coverpkg` or
  `-covermode` (in COMMAND, after `-args` or in `GOFLAGS`) now runs every package, as Jest and
  Vitest do with coverage: a reused package wrote nothing to the profile, which then read as a
  drop. And every `.go` file that isn't a tested package's test file is a source: editing another
  package's tests, an unimported package, a file the tags leave out or another module of a
  `go.work` no longer reruns every package. The first run of each Go check after upgrading
  reruns every package once. With Go 1.24 to 1.26, whose assembler doesn't mark the standard
  library's objects, `runtime` and the other standard packages with assembly now leave the machine
  as build blocks, as they did with Go 1.27: they are known by their own package's compiled object.
  A Go fetch that comes while the check's `open`s are still under way now waits for them, within
  B-45's bound, so a slow server no longer makes Go's first packages compile on a machine that
  could have downloaded them.
- **Vue's components in test reuse** (C-58 to C-61, ADR 0108). `.vue` is a source of the Vitest and
  Jest adapters, so a change to one component runs only the test files that mounted it. Under
  Vitest, the files a component's `<script setup>` macros took their types from are read with it,
  through the compiler `@vitejs/plugin-vue` holds, and plugin-vue's helper module no longer makes
  every component's test file `not observed`; under Jest, a component's `src=` files are read with
  it even when Jest's cache holds it.

### Fixed

- **A stopped `hushrun run` hung up on macOS by its own Go builds** (B-40, [ADR 0160](docs/adr/0160-go-cache-program-process-group.md)):
  Go never waits for its cache program, which then often ends under launchd. On macOS that ended
  the run's process group whenever `hushrun run` was stopped: a job a terminal stopped, a
  debugger, a test freezing its relay. The run, COMMAND and the `go` commands still to come got
  SIGHUP. The program now leads a process group of its own.
- **Vitest in `jsdom` and `happy-dom`** (C-60): every test file failed under hushrun with `Cannot
  find module '/@fs/…/hushrun-vitest-setup.mjs'`, since Vite serves only what `server.fs.allow`
  holds; the plugin now adds its own directory there.
- **A Go or Gradle package the manifest named, compiled anyway** (B-45, B-82): a fetch that came
  just as another took the check's manifest found it taken and no prefetch under way, and missed.
  The manifest is taken and its prefetch marked under one lock.
- **Uploads left for the next run by a command that ended early** (B-29): an end that came before
  the upload loop first ran found no loop and waited for none. The loop is marked as running when
  it is started.

## [0.19.1] - 2026-11-23

What the first real bake found ([ADR 0103](docs/adr/0103-what-the-first-real-bake-found.md)): a
bake of unchanged code repeats (its dependencies layer, store identity and fixed tag), one answer
to "in CI" decides what signs a bake, and a CI job with no backend says why it keeps nothing.

### Changed

- **A manifest's identity is its set of pairs** (B-63, ADR 0103): the SHA-256 of
  `hushrun.block-manifest/v2`, the kind and each distinct pair sorted, never the order cargo's
  parallel build ended its compiles in, so a store's identity and its image's fixed tag
  `hushrun-<platform>-<16 hex>` repeat for the same build. Every identity, and so every fixed tag,
  changes once with this version. `baked.json` holds its rows sorted by kind, then address.
- **A bake outside CI signs with an ID token at hand only where `HUSHRUN_SIGNING=sigstore` asks**
  (B-67): a job told it runs outside CI (`HUSHRUN_PROVIDER=local`) said it did and signed as the
  workflow all the same. The key file and the key variables sign anywhere, as before.

### Fixed

- **A bake of unchanged code uploads no dependencies layer again** (B-37, B-65): a build script's
  or a proc macro's hint named the folder rustc linked it in (`rustcXXXXXX`, new at every link),
  so the hints, and the dependencies layer that holds them, had new bytes at every bake. The hint
  names that folder `rustcXXXXXX`, as the link environment always read it.
- **A CI job with no backend says why it keeps no compiled code** (B-2, B-63): a run whose job
  asks for reuse (`HUSHRUN_BUILD=on`) says it in one line, `hushrun build status` says it on its
  `ci` line, and `hushrun build bake --from store` and `hushrun build manifest` there refuse with
  it (exit 2) and name `--deps-only -- COMMAND`, where they said to run the build through
  `hushrun run` first, which the job had just done.
- **The keyless cosign commands in the spec work after ten minutes** (B-67): they take
  `--use-signed-timestamps`, or cosign checks the Fulcio certificate against the time now.
- **A dependencies-only bake says nothing of a workspace layer** (B-72): its image has none.
- **The vendored Sigstore TUF root is current again** (T-12): version 15, which
  `hushrun sigstore refresh` starts from, expired on 2026-11-20; the binary now carries version 16,
  which version 15 signed and which expires on 2027-04-22. A refresh walked to it already when
  Sigstore's repository could be reached; `targets.json` (version 14) and the trust root itself
  are unchanged, so verification reads the same certificate and timestamp authorities.
- **Build reuse works with cargo 1.100's build folder layout** (B-6, B-8). Cargo 1.100 lays
  out each unit in a folder of its own by default (`build/PKG/HASH/`), which broke two things:
  a build script's saved stdout is `HASH/run/stdout` beside `OUT_DIR` (`HASH/out`), which
  hushrun didn't look for, so every crate with a build script was `built, not stored:
  script-output-missing` and a test binary that read one always ran; and each dependency gets
  its own `-L dependency=` folder, so a crate with more than 256 of them (434 for one GPUI
  application) was passed through as `roots`. hushrun now finds `run/stdout`, and numbers up to
  65536 dependency and search folders.

## [0.19.0] - 2026-11-23

Baked stores ([ADR 0098](docs/adr/0098-baked-stores.md), B-63 and B-64): a repository's compiled
crates, Go packages and C and C++ objects, written once into a folder an image or a read-only
volume carries, and read underneath a run's own store, so a sandbox starts with them on its own
disk.

Baked images ([ADR 0099](docs/adr/0099-baked-images.md), B-65 to B-70): a baked store published
as a layered, signed OCI image that a Dockerfile takes with one line, its tags as the change
signal, the CI job that bakes it, and publishing into a backend's registry built from the blocks it
holds.

Baked archives and disk images ([ADR 0100](docs/adr/0100-baked-archives-and-disk-images.md),
B-71): the same store as one tar, for a sandbox snapshotted while it runs, or as one read-only
EROFS disk image, for a volume mounted read-only.

Images over time ([ADR 0101](docs/adr/0101-images-over-time.md), B-72 to B-74): a weekly
compaction, a re-bake limit for a fast-moving main, branch bakes, a first image of the dependencies
alone, and a measured report of what a store saves.

What a bake builds, and the job that signs it ([ADR 0102](docs/adr/0102-what-a-bake-builds-and-the-job-that-signs.md),
B-75 and B-76): a bake builds a skipped merge as CI's own file runs it, closes only whole builds,
hands the build no credential, and carries the blocks bound to CI's folders.

### Added

- **`hushrun build bake --deps-only -- COMMAND`** (B-72) bakes a repository's third-party code
  before any build of its own: the check's cargo command runs in a store and target folder of the
  bake's own with the repository's own crates compiled as empty stubs, so every third-party crate
  is compiled with the key the real build computes, and a Go module's third-party packages are
  built. Its image takes its fixed tag, moves its tags only over nothing or another
  dependencies-only image (checked before it builds), and a full bake replaces it.
- **`hushrun build bake --report -- COMMAND`** (B-74) times COMMAND on this machine cold and from
  the store just baked, as a sandbox started from the image runs it, and says both times and how
  many compiles the store served.
- **The re-bake limit** (B-73): a bake publishes nothing while the image its tag names is younger
  than `build: baked: rebake_every` (an hour) and fewer than `rebake_blocks` (50) blocks changed,
  by that image's signed baking time; it exits 0 and says why. `--force` publishes anyway.
- **A weekly compaction** (B-65): the image's workspace layer is written again once it is older
  than `build: baked: compact_every` (a week), by the time the image's label records
  (`compacted_ms`).
- **A bake builds what a skipped merge left unbuilt** (B-75, [ADR 0102](docs/adr/0102-what-a-bake-builds-and-the-job-that-signs.md)):
  in CI on the default branch, when the backend's newest build of a check is of a commit the one
  checked out comes after (CI skipped the checks a pull request passed), the bake builds each check
  as CI's own file runs it (the command of its `hushrun run NAME -- COMMAND`, its folder, its job's
  variables and primary matrix entry, read at each bake; a check hushrun.yaml gives a `run` that CI
  doesn't run is built from it), through hushrun as the job, in one target folder as CI's steps
  share, compiling only what no trusted store holds, within 30 minutes, then bakes the merged
  code's blocks. It closes a manifest only for a whole build (succeeded, every block uploaded), never
  builds an older commit, records no result, and hands the build none of the job's credentials.
  `--no-build` opts out. The job `init --bake` writes takes the build job's toolchain (its actions,
  pinned, filled in with the job's values, on GitHub; its image and `before_script` on GitLab).
- **Blocks bound to CI's folders are baked** (B-76): a bake in CI from the backend's trusted scope
  records the job's folders in `baked.json` (`paths`); a run at other folders says which folders
  those blocks need, and `init --bake` prints them.
- **Branch bakes** (B-69): `hushrun init --bake` bakes the branches `build: baked: branches:` names
  into their own tags, each by a run on that branch, so its signature names the branch's workflow.

- **`hushrun build bake --tar FILE`** (B-71) writes the store as one tar whose files are under
  `hushrun/`, so `tar -x -C /` puts it where a run reads it with no variable; a name ending in
  `.zst` compresses it with zstd, and `-` writes it to stdout (what bake says then goes to stderr),
  for `curl … | tar -x -C /` in a live snapshot step. **`--erofs FILE`** writes it as a read-only
  EROFS disk image whose root is the store, made by hushrun with no `mkfs.erofs` and no root, for a
  volume mounted read-only (at `/hushrun`, or anywhere with `HUSHRUN_BUILD_LOWER`). Both hold the
  folder's signature, `baked.sigstore.json`, so a run trusts the extracted or mounted store on the
  same signature as an image's; both are the same bytes for the same store on any machine, and are
  written whole (temporary file and rename). A bake that signs nothing takes the time in
  `baked.json` from `SOURCE_DATE_EPOCH` when it is set, so two such bakes are byte for byte the
  same. `--format json` lists them under `archives`. A partial store exits 11.
- **`hushrun build bake --oci REPOSITORY`** (B-65) publishes the store as an OCI image to any
  registry, built by hushrun with no `docker build` (`--oci-dir DIR` writes an OCI image layout
  instead): a deps layer of third-party crates, a workspace layer of the repository's own, and a
  recent layer of what changed since, so a code change uploads the recent layer alone. Layers are
  uncompressed tars whose bytes are a pure function of their files (the byte layout is in the
  spec). The image holds the store at `/hushrun`, and a run reads a store there when
  `HUSHRUN_BUILD_LOWER` is unset: `COPY --from=REPOSITORY:hushrun-linux-x64-latest /hushrun /hushrun`
  is all an image needs. Credentials are docker's, or a CI job's own `GITHUB_TOKEN` for GHCR or
  GitLab's registry variables.
- **Tags** (B-66): `hushrun-<platform>-<manifest>` names one complete store and never moves (a
  partial store takes none); `hushrun-<platform>-latest` moves only from CI on the default branch;
  **`--branch-tag`** moves `hushrun-<platform>-branch-<name>-latest`, whose name never collides with
  another branch's. A bake builds on a previous image only when a signer hushrun.yaml names signed
  it, and carries the blocks its workspace layer keeps unused only as the backend vouches for them
  now; otherwise it writes the workspace layer again.
- **Signatures** (B-67): a bake signs keylessly with a CI job's ID token, or with `--signing-key
  FILE`, writing `baked.sigstore.json` beside `baked.json` and a Sigstore bundle as a referrer of
  the image that `cosign verify-attestation` checks. A run trusts a signed store, with no backend
  and in CI too, when hushrun.yaml names the signer under **`build: baked: signers:`** (a keyless
  `issuer` and `subject` from a run a push, a schedule, a run by hand or the bake job started, or
  a `key`), for the very `baked.json` and hints signed. **`build: baked: not_before`** (a time)
  retires stores signed before it. What `build: baked:` names is part of every check's key, so a
  pull request that adds a signer has results of its own. `hushrun build status` says why a
  signature isn't evidence.
- **`hushrun build manifest [--json]`** (B-68) prints the store identity a bake would write, its
  checks and their parts, the platform and the tags an image of it gets
  (`hushrun.build-manifest/v1`), for a program that watches for new images.
- **`hushrun init --bake`** (B-69) adds the bake job: on GitHub a workflow of its own that runs
  after the build's workflow passes for a push to the default branch of this repository, and by
  hand on the default branch, with `packages: write` and `id-token: write`; on GitLab a `.post`
  job. It bakes every check. The plan prints the Dockerfile line and the signer lines for
  hushrun.yaml. A repository on hushrun's hosted backend bakes into
  `registry.hushrun.com/<org>/<name>` (B-70), with no `packages: write` and no registry token.
- **Publishing into a backend's registry** (B-70): `hushrun build bake --from backend --trusted
  --oci hushrun`, or `--oci` with a repository on the backend's registry host
  (`registry.hushrun.com` for hushrun's hosted backend, the backend's own host otherwise), sends
  one request, `POST v0/build/images`, that describes the image (each layer's files in order, a
  pack by its block, any other file by its bytes, the manifest, config and signature, the moving
  tag's digest it read, and the commit) instead of pushing blobs: the backend makes each layer from
  the blocks it already holds, so no block is stored twice. Only CI on the default branch
  publishes there. The backend computes every layer's digest itself, and a digest other than the
  bake's fails the bake loudly. A publish that may pass (503, a duplicate, no answer) is sent again
  as the same bytes; one whose moving tag moved meanwhile reads it again and plans again, once; one
  a newer run beat publishes nothing and exits 0 with a line. A partial store isn't published there
  (exit 11): its image would take the fixed tag for good. The wire types are
  `hushrun_core::blocks::PublishRequest` and `PublishResponse`.

- **`hushrun build bake --out DIR`** (B-63) writes sealed packs, sealed hints and `baked.json`, and
  refuses to leave anything else in the folder: every check's compiled code, each pack once, with
  one part per check, kind and platform this machine builds (Rust's target triple, Go's
  `GOOS_GOARCH`, each C and C++ target triple). `--from store` (the default) bakes what the last
  run of each check here compiled or reused, with no network, only what may leave any machine,
  and marks the store untrusted; `--from backend` bakes the org's newest build of each check
  hushrun.yaml names, as `hushrun build fetch` downloads it. `--check NAME`, repeatable, narrows
  it; `--trusted` keeps only what came from the repository's trusted scope. One bake of a folder
  at a time; a bake replaces a store in one step and puts right what a bake that died left. A
  store missing blocks says how many and exits 0, or **11** (a new exit code) when published for
  others. `--format json` prints what it wrote. No folder of the machine that baked it is in it,
  in plain text or as a digest.
- **`HUSHRUN_BUILD_LOWER`** (B-64) names a baked store a run reads underneath its own store: the
  wrapper, Go's cache program and the C and C++ launcher look in this machine's store, then the
  baked store, then the relay; a block found underneath is opened with its key into this
  machine's store. The baked folder is never written, dated or swept, so it works read-only.
- A run trusts a baked store's blocks only on evidence of its own, for the very `baked.json` bytes
  it read: the backend it was baked from vouching for each row's outputs, pack SHA-256 and size in the repository's own
  trusted scope as the run begins (within 5 seconds, block by block), a signature (above), or
  **`HUSHRUN_BUILD_LOWER_UNTRUSTED=1`**, in a run that writes nothing others trust (not CI, not a
  run whose backend lets it write the trusted scope). What `baked.json` says is a claim; a pack
  named twice is refused. The rows a run may open are written once into its session, and no
  wrapper reads `baked.json` again. Its blocks' first reuse here is never audited when the store is
  current and the server vouched for the block in this run in the repository's trusted scope, or
  a signer hushrun.yaml names signed the store (and passes `not_before`) and the run has no
  backend that could say otherwise; one time in ten when the person only accepted it, or when a
  signed store's backend didn't answer or isn't its source; later reuses are one in fifty, as any. `HUSHRUN_BUILD_AUDIT=every` still audits
  them all.
- A baked store stays current, with no clock, until its source names a newer manifest for any of
  its checks; the run learns it as it begins and marks it replaced for good, after which its
  blocks are reused as downloads. One of another repository, with no part for this machine's
  platforms, or with no evidence is ignored with one line; a GNU and a musl hushrun read the same
  store, and a block bound to other folders is only a miss. `/hushrun`, which no variable named, is
  read only when root or the run's user owns it, its `baked.json` and the folders of its packs and
  hints, and no other user, nor its group, may write them. A hint file is read only when its bytes
  are its name.
- `hushrun build status` shows the baked store's state and evidence (`baked` in its JSON; a store
  from a backend is `server-decides`, since only a run asks that backend), and a
  run's summary counts what came from it: `build: 41 of 43 crates reused (41 from the baked
  store), 2 built`, and the same in the Go and C/C++ lines.
- Every run of a check with build reuse on leaves its manifests in the store
  (`manifests/<digest>.json`, one per repository, check and platform, saved under a lock, swept
  after the kept days; a pair whose block is unused for the kept days goes, and a file that can't
  be read is set aside and said), which `bake` reads.

### Changed

- **The bake job `init --bake` writes** (B-69, B-73, B-75): runs daily on a schedule too (GitLab:
  the plan says to add a pipeline schedule), and a scheduled bake publishes whatever the re-bake
  limit; checks out the whole history; on GitHub copies only setup actions pinned to a commit (or
  GitHub's own, or the repository's), filled in with the build job's matrix entry and variables,
  else writes `--no-build` and says how to pin them; one `concurrency` group per branch, on the
  bake job alone; a dispatch to a branch without the workflow says to merge the default branch
  into it. A `build: baked: branches` name with `* ? [ ] ! +` is refused.
- **`build: baked: not_before` compares a keyless signature's timestamp** (B-67), never the baking
  time it claims; a key's signature keeps its signed `baked_ms`.
- **A repository's programs go in the image's recent layer** (B-65) and don't count against its
  bound, so a merge that relinks them no longer rewrites the workspace layer.
- **A dependencies-only `cargo test` compiles its tests and runs none** (B-72); a Go module's
  `go` COMMAND gives its build flags to the third-party build. A full bake is never held by the
  re-bake limit over a dependencies-only image, and a dependencies-only bake asks again before its
  moving tags move.
- A bake's or `build manifest`'s `--from store` in a CI job whose commands each have a store of
  their own (GitLab CI) is refused, naming `--from backend`. The workspace layer's recorded time
  counts as old more than ten minutes past the bake's clock (it was a day).
- `/hushrun` refused because another user owns it, or its group or anyone may write it, now says
  how to fix it (`chmod -R g-w /hushrun`, `chmod -R go-w /hushrun`, or extracting it as root or as
  the user who runs builds).
- A bake that publishes signs its folder once, before any image, archive or disk image is made of
  it, and decides its signer before it bakes (a `workflow_run` job that may not sign stops before
  baking); `--signing-key` and `--no-sign` apply to archives and disk images too. The "published
  unsigned" line now says "the store".
- **Go's cache program also runs where a run reads a baked store** (B-39, B-42), not only in one
  that shares, and keeps portable archives in the store there, so they can be baked and read back.
  A Go module's run that neither shares nor reads a baked store is as in 0.18.0.

### Fixed

- **A build script or a test program that came from the shared store can start** (B-12, B-28):
  a pack keeps no file mode, so a build script's or a program's block downloaded from the shared
  store was stored without its run bits and put in place without them, and cargo failed with
  "failed to run custom build command … Permission denied". The reader now makes the linked
  output of a program, a build script or a proc macro executable wherever it is readable, as
  rustc writes it under the umask, and a reuse gives that output its run bits whatever mode the
  store holds, so a block 0.18.0 downloaded starts too. A target folder where 0.18.0 already put
  such a file in place needs one `cargo clean -p <package>`: cargo takes the file for up to date,
  so a build script keeps failing and a test program or a binary keeps refusing to start. Packs
  are unchanged: 0.18.0 opens the ones this version writes, and this version opens 0.18.0's.
- **A GitLab bake that builds keeps its store** (B-31, B-75): the first check's session removed
  the command's own store mid-bake.
- **A check's close names no crate that stays on the machine** (B-30): one neither portable nor
  bound to folders alone was named and never uploaded, so every bake of the check was partial
  (nushell's nu-command).
- **A bake from the backend downloads programs** (B-30, B-63): the prefetch leaves programs to be
  asked for, and a bake asked for none, so any repository whose CI built a program baked a
  "partial" store, exited 11 and published nothing. A bake's relay now downloads every block the
  manifests name, programs last.
- **A run's manifest names only blocks the server holds** (B-30): a CI job's uploads are cut off at
  the end of its command, yet its `close` named every compile, so a bake of a fast-compiling
  repository found blocks the server never stored. A block whose upload is still waiting or was
  cut off is left out; its marker stays for the next run in that store.
- **A bake runs in GitLab CI** (B-31): with no `RUNNER_TEMP` a bake said "there is no store here",
  so the job `init --bake` writes for GitLab always failed. A CI command other than `hushrun run`
  uses a store of its own there, removed when it ends.
- **A key-signed bake contacts no timestamp authority unless `HUSHRUN_TSA` names one** (B-67): it
  asked Sigstore's public one by default. Keyless signing keeps its authorities.
- **A publish into a backend's registry says when a stale answer made it plan again** (B-70), with
  how many requests it sent and all their bytes (`requests`, `sent_total_bytes`, `replanned`).
- **`/hushrun` on a read-only mount is read whoever owns it** (B-65): a user-namespaced container
  (rootless podman, Kubernetes' `hostUsers: false`) sees a root-owned EROFS mount or read-only
  extract as owned by nobody, and the check refused it with advice (`chown`) no read-only mount
  takes. The line for another owner now names `HUSHRUN_BUILD_LOWER`.
- **A bake holds its folder's lock until it is done** (B-63): it let go before signing the folder
  and writing its archives, so another bake could replace the folder they read.
- **Archives** (B-71): a file that grew while copied fails the archive; `--tar` and `--erofs`
  naming one file through `..` or a link are refused; a huge `SOURCE_DATE_EPOCH` no longer
  panics; `-` to a terminal is refused; the folder is synced after each rename and the
  signature written whole; a failed archive after a publish still names the image and its tags;
  a partial store is refused for a backend's registry before anything is signed.
- **A short cargo home no longer keeps every registry crate on its machine** (B-9, B-10): with
  `CARGO_HOME=/cargo`, the search of a crate's outputs and records found `/cargo` inside the
  stand-in `/hushrun/cargo` that rustc writes for it, so registry crates were marked
  `cargo-home-in-output` and never shared or baked (35 of ripgrep's 38). A folder's text found
  only inside a stand-in, as part of the stand-in's own text, is now the stand-in. The same held
  for a root inside a build script output's stand-in, such as a checkout `/work` inside
  `/hushrun/out/work-0.1.0`. A short root that starts a longer name in a path rustc wrote under a
  stand-in, such as a checkout `/app` in `/hushrun/cargo/registry/src/…/approx-0.5.1/…`, is that
  path too; the root's own contents (`/app/…`) and the root alone still count everywhere.

## [0.18.0] - 2026-11-19

C and C++ build blocks ([ADR 0097](docs/adr/0097-c-and-c++-build-blocks.md), phases 1 to 3):
`hushrun run NAME -- COMMAND` and each check of hushrun.yaml that runs here, with build reuse on,
reuse the objects a CMake build compiled in another worktree on this machine, and in an org that
shares build blocks, the objects another machine with the same compiler compiled.

### Added

- **CMake builds get a compiler launcher** (B-50): `hushrun run` sets
  `CMAKE_C_COMPILER_LAUNCHER` and `CMAKE_CXX_COMPILER_LAUNCHER` to
  `/bin/sh;-c;exec ${HUSHRUN_CC:+"$HUSHRUN_CC"} "$0" "$@"`, each unless the person set it, and
  `HUSHRUN_CC` to `hushrun-cc`, a link to the hushrun binary beside the wrapper's. CMake caches
  the line in a build folder it configures inside the run; outside a run, where `HUSHRUN_CC` is
  unset, the shell is the compiler, so a plain build compiles as before and Ninja rebuilds
  nothing for the move. A launcher already in a folder's cache (ccache, sccache) is CMake's to
  use. A folder COMMAND names that was configured before is said once. A run in a CMake project
  with `RUSTC_WRAPPER` set still gets the launcher, as a Go module's gets Go's cache program.
- **One compile of one source to one object is reused** (B-51 to B-57): keyed by the compiler's
  identity by content (`xcrun`'s trampolines and GCC's `cc1`, `cc1plus` and `as` included), the
  arguments with the checkout's folder as `{root}`, and each file the compile read with every
  place a header would have been found first and every name `__has_include` asked about, so a
  header created where the search looks first, or a file a probe asked about appearing, is a
  compile. A restored object is dated now and its depfile names this checkout's files, so Ninja
  and CTest's stale-program rule see it as freshly built. Precompiled headers, modules, coverage,
  profiles, Objective-C, assembly, CUDA, MSVC, response files and calls that write a second file
  compile exactly as asked; so does any call when anything in the launcher fails, with the
  compiler's own output and status.
- **Prefix maps** (B-55): compiles inside a run get `-ffile-prefix-map=<checkout>=.`, so
  `__FILE__` and debug info name files from the repository's root and an object is the same bytes
  in every worktree. `build: cc: maps: off` in hushrun.yaml, or `"cc_maps": false` in the build
  settings, keeps absolute paths; then an object that holds its path is reused only in its own
  checkout.
- **The run's summary has a C and C++ line** (B-61): objects reused and built, the time saved,
  and the compiles run as asked or not stored, by reason.
- **`hushrun build status` says** when `CMAKE_C_COMPILER_LAUNCHER` or
  `CMAKE_CXX_COMPILER_LAUNCHER` is set in the shell (JSON: `cmake_launchers_set`, `cc_maps`).
- **C and C++ objects are shared between machines** (B-59, B-60): kind `cc/1`, through the run's
  relay, records, vouches, outbox and withdrawals, as Rust's and Go's blocks. The relay asks the
  check's `cc/1` manifest for the compiler's target triple when the first compile for it asks, and
  looks up only first keys that manifest names, so a cold build asks the network nothing per
  compile. A downloaded object is served only when its size and SHA-256 are its record's and its
  bytes are a relocatable object of the target's machine (or LLVM bitcode for clang's `-flto`); one
  that isn't is reported, its key suspended for the kept days, and the call compiles. The audit
  compiles a download's first reuse one time in ten and reports a difference. A downloaded
  object's messages keep their colour and lose every other control character, and its depfile is
  written from the files this machine hashed. A relay that doesn't answer once is left alone for
  the rest of the run. The summary says how many objects came from the shared store, and which
  objects compiled here stay on this machine, and why.

### Changed

- Contract: **`hushrun guide` says what `hushrun build` does, and whether it is on here; the skill
  is revision 3.** The guide describes build reuse: its modes, that only the builds `hushrun run`
  runs use the store, where the store is and that a block stays 15 days after its last use, what
  it does to disk space, and its lines; and test files reused one by one, `whoami`, `doctor`,
  `logout` and `token`. Its `## Here` says this machine's build mode and store as `hushrun build
  status` does, and `--format json` has them as `build`. The skill says that `hushrun build`
  exists, is off on a person's machine until they turn it on, and is theirs, so an agent doesn't
  turn it on, off or clean without being asked; `hushrun skill update` rewrites a copy of revision
  2 or older. `hushrun build`'s help names C and C++ objects, and says when compiled code leaves
  the machine. A test fails when `hushrun --help` lists a command the guide doesn't name, but the
  commands of deploys.

- **A C or C++ compiler's identity leaves out the temporary files its driver names** (B-52): GCC's
  `-###` named a new one each time, so the same GCC had another identity in every store. Objects
  stored before compile once more. A block's messages hold the assembler's temporary file, which
  GNU as names when it warns, as `{temp}`, and a reuse shows it so.
- **Headers under the SDK, the toolchain and the system folders are answered by their stat** for
  the length of a run, so a reused object costs about 22 ms on macOS (abseil-cpp with its tests,
  433 objects reused in a second worktree), against 69 ms when every header is hashed.

## [0.17.1] - 2026-11-18

### Changed

- **A Cargo test binary's key holds `env`** (C-31,
  [ADR 0095](docs/adr/0095-cargo-unit-keys-hold-the-variables-a-build-read.md)): the digest of the
  variables its build read, beside `reads`, `rest` and `shape`; the schema stays
  `hushrun.unit-key/v0`. The Cargo adapter asks `cargo metadata` for the dependency graph after
  the build (offline, for the triples COMMAND builds for alone, so it fetches nothing) and
  `rustc --print sysroot`, twice a run. Every Cargo key is new, so the first run
  of each Cargo check with `tests` on reuses nothing, here and in CI. pytest's, Vitest's, Jest's and every other adapter's keys are
  byte for byte as before.
- **This machine's store gains a table** (C-36): `unit_env`, what each Cargo test binary's key held,
  which `hushrun why` keys it by; a row without it keys nothing, and `why` says the binary runs
  until a run here records it. A store of schema 2 an earlier CLI made gets it on the next run
  that writes, every row kept. An older CLI sets aside a store that has it, so don't alternate an
  older and a newer CLI in one repository.
- **A Cargo test binary's key holds `scripts`, and a Go package's holds `env`** (C-31,
  [ADR 0096](docs/adr/0096-unit-keys-hold-what-build-scripts-gave-and-what-go-tests-read-of-the-environment.md)):
  `scripts` is what the build scripts of the binary's closure gave its build (the lines of each
  script's output that reach the compiler or the linker, the values of the variables each declares
  with `rerun-if-env-changed`, and the files they generated or a git-ignored source the build
  read, by content); a Go package's `env` is the variables its tests read, with their values. A Go
  test's key holds its package's `env` too. Every Cargo and Go key is new, so the first run of
  each Cargo and Go check with `tests` on reuses nothing, here and in CI. Every other adapter's
  keys are byte for byte as before.
- **`build.rs` is a source a binary reads** (C-30): a build script's own dep-info is found now, so
  editing a build script reruns the binaries of its package and of those that link it, not the
  whole workspace. A file it watches with `rerun-if-changed` that is a source counts as theirs too;
  any other file it watches is in the rest set as before, and editing it still reruns every binary.
- **This machine's store gains two tables** (C-36): `unit_scripts`, beside `unit_env`, and
  `unit_getenv`, the names (never the values) of the variables a Go package's tests read; `hushrun
  why` says when a Go row an older CLI wrote names none. They are
  added in place on the next run that writes, every row kept, as `unit_env` is.
- **A fresh machine reuses no Go package whose tests read a variable** (ADR 0096): hints hold no
  variable names yet. A package that calls `t.TempDir` reads `GOTMPDIR` and `TMPDIR`. A CI job
  that restores this machine's store (`units/*.sqlite`) still reuses them.

### Fixed

- **A test binary built with other values of the variables it read runs again** (C-31): rustc's
  `# env-dep:` lines, which name what a crate read with `env!` and `option_env!` (variables a
  person or CI exports, ones a build script sets with `cargo:rustc-env`, and Cargo's own), were
  skipped, so a pass recorded with one value was reused for a binary Cargo rebuilt with another.
  They're keyed now, for the binary's own dep-info, each workspace library it may link, every
  library outside the workspace its dependency graph holds (registry, git and path crates) and,
  for an integration test, every target of its package. Values that name the checkout, Cargo's
  target and build folders, the toolchain, the rustup home, the cargo home or the home folder are
  keyed with those folders replaced, as build blocks replace roots (B-8), so two checkouts at
  different paths, CI's and a laptop's, still compute the same keys, whether or not one of them
  sets Cargo's build folder. Not keyed: a variable a proc macro reads with `std::env`.
- **A test binary whose build script gave it another build runs again** (C-31, ADR 0096): a
  variable a build script turned into `cargo:rustc-cfg`, a link argument, a file it generated
  under `OUT_DIR` or a native library it compiled there rebuilt the binary with the same key, so a
  pass recorded before was reused. What the build scripts of its closure (its package's, the
  workspace libraries' it may link, and the crates' outside the workspace its graph holds) gave the
  build, and the variables they declare, are keyed now, and so is a git-ignored source the build
  read of a path package (a member's or a path crate's in the repository), with the machine's
  folders replaced and each build script's run named by its package, never by Cargo's hash of it.
  A registry or git crate's sources aren't keyed, since `Cargo.lock` pins what it ships: CI with
  `CARGO_INCREMENTAL=0` or other profile settings, a cargo home inside the checkout, crates
  vendored into a git-ignored `vendor/`, and a path crate outside the repository at another path
  compute a laptop's keys, unless what that path crate gives names its own folder (a link search
  path under it), which keys per checkout path. Not keyed: what a script made from what it doesn't
  declare (a variable, a tool on `PATH`, a file outside the repository), including a file a test
  reads at run time, and a file a registry or git crate's build script writes into its own folder.
  `hushrun why` says when a variable a build script declares has another value than at the last
  build.
- **An integration test of a package with a build script is observed** (C-31): the build script's
  dep-info wasn't found, so such a test was never recorded and never reused.
- **A Go package whose tests read another value of a variable runs again** (C-31, C-35, ADR 0096):
  the `getenv` lines of Go's test log were skipped, so a package was reused after a variable its
  tests read with `os.Getenv` or `os.LookupEnv` changed, was set or was unset. They're keyed now,
  as Go's own test cache keys them, `GODEBUG` included, with the repository's root and the home
  folder replaced in each value. Not keyed: a variable read while the package initializes (a
  package-level `var`, `init`), which Go's log never names and Go's own cache misses too; and what
  `-ldflags` in `GOFLAGS`, `CGO_*` or `GOEXPERIMENT` change of the test binary, which Go's own
  cache keys through the build ID and hushrun doesn't yet. `hushrun why` keys them with the values
  in its own environment, and names them when only they can have changed.
- **A dep-info that can't be read** makes its test binary not observed, rather than one that read
  nothing.

## [0.17.0] - 2026-11-18

GitLab CI shares build blocks through its ID tokens
([ADR 0094](docs/adr/0094-gitlab-ci-shares-build-blocks-through-its-id-tokens.md)): a gitlab.com
job that declares `id_tokens: {HUSHRUN_ID_TOKEN: {aud: <the org's URL>}}` reads and writes the
shared store as its project's CI, and an agent token in GitLab CI reads nothing of it any more.

### Added

- **GitLab CI's ID token for build blocks** (B-48): in GitLab CI the relay's requests carry the
  job's ID token from `HUSHRUN_ID_TOKEN`, and nothing else. It is sent only to the backend its
  audience names, only while it hasn't expired, and only when it is gitlab.com's and its audience
  is exactly one string equal to the backend's URL; otherwise the run says why in one line, with the `id_tokens:` block to declare,
  and shares nothing. The results lookup carries it in `Hushrun-Id-Token` beside the agent token,
  so a job of an org that doesn't share, or of a project nobody confirmed, makes no build
  request; a job with no agent token asks `open` once instead.
- **A GitLab job proves it is the job** (B-49): every build request carries `Hushrun-Job-Key`
  and `Hushrun-Job-Signature`, by an Ed25519 key derived from the job's `CI_JOB_TOKEN` (HKDF-SHA256,
  bound to the ID token's `job_id` and `jti`) and stored nowhere, so every step of the job has the
  same key wherever it runs; without `CI_JOB_TOKEN` the run shares nothing and says why. Every run
  whose `open` answered sends `close` when COMMAND ends, whatever its exit code, since the backend
  serves a GitLab job's trusted blocks only after it; a stop signal (GitLab's SIGTERM on cancel or
  timeout) goes to COMMAND, and the run then closes within 2 seconds and removes its store. No
  upload begins with less than 2 minutes left of the token. A withdrawn job is said in plain
  words, with that its later runs are refused too.
- Contract: `hushrun_core::blocks` gains `JOB_KEY_HEADER`, `JOB_SIGNATURE_HEADER`,
  `ID_TOKEN_HEADER` and `job_message`, and `open`'s `untrusted` the words `job`, `token`, `fork`,
  `source`, `unprotected`, `config` and `user`, each said in one line. A GitLab job's `event`
  says what gitlab.com trusts on a listed branch: "its pipeline isn't a push, nor a schedule, web
  or API run the project trusts (Trust pipelines started by a person)". GitHub's words are
  unchanged.

### Changed

- **In GitLab CI an agent token reads nothing of the shared store** (B-31, B-48): before, it read
  the org's blocks, as in any CI outside GitHub Actions. `hushrun build status` says so, and how
  to declare the job's ID token.
- **A CI run's store with no job folder is its own** (B-31): `hushrun-build-<CI_JOB_ID or process
  id>-<random>` under the system's temporary folder, made exclusively (0700) and locked for the
  run's life. A folder already at that path is never adopted or removed (before, one at
  `hushrun-build-<process id>` was removed as a dead run's, which on a shared `/tmp` could be a
  live job's of the same process id in another container). A dead run's store, whose lock is free
  and over an hour old, goes at the next run's start.

Linked outputs between machines ([ADR 0091](docs/adr/0091-linked-outputs-between-machines.md)):
programs, proc macros and build-script binaries are shared between machines whose link
environment is the same by content, and a block that holds a machine's folder between CI jobs
where that folder is the same. Every linked output's key changes once.

Go build blocks ([ADR 0093](docs/adr/0093-go-build-blocks.md)): `hushrun run NAME -- COMMAND` in
a Go module, in a run that shares, reuses the pure-Go package archives another machine compiled,
through Go's own cache program, beside the person's own Go cache.

### Added

- **`GOCACHEPROG` for a Go module** (B-39): where the run shares (B-25) and the folder COMMAND
  runs in is a Go module's whose `go` is 1.24 to 1.27, `hushrun run NAME -- COMMAND` sets
  `GOCACHEPROG` to `hushrun-gocache`, a link to the hushrun binary beside the wrapper's (its path
  quoted when it holds a space). A cache program the person set, in the environment, in Go's env
  file or in `$GOROOT/go.env`, is left alone, and every other Go gets nothing.
- **Go's own cache stays the local side** (B-41): the program reads and writes `GOCACHE` in Go's
  format, so plain `go` and `go` inside `hushrun run` share one cache and `go clean -cache` clears
  it. Only package archives of pure Go, from a `go` command that wasn't altered (`-toolexec`,
  `-overlay`, flags naming files) and whose compile printed nothing, become blocks of kind `go/1`
  (B-42), keyed by Go's action id and the toolchain's tools and headers by content (B-43), and
  checked byte for byte (build ID, content id, SHA-256) before they are stored or served (B-44).
  cgo, assembly outside the standard library, test results and Go's package index stay Go's.
- **The relay shares `go/1` beside `rustc/1`** (B-45): its own `open` and `close` for a check's
  Go command, its manifest's archives prefetched at the first Go fetch, and a Go fetch looked up
  only when that manifest names it. No server change.
- **The run's summary has a Go line** (B-46): packages from Go's own cache, reused (from the
  shared store) and built, and the compiled ones kept on this machine, by reason.
- **Go's own cache is trimmed inside `hushrun run`** (B-41) as Go trims it, once a day, at the
  program's `close`.
- **A run in a Go module with `RUSTC_WRAPPER` set** (sccache) still shares Go (B-39): only
  hushrun's Rust wrapper stays out, said once where the folder is a cargo project's too.

### Changed

- **On macOS, programs are tied unless the run shares**
  ([ADR 0092](docs/adr/0092-programs-follow-sharing.md), B-9, B-21). A program (a test binary, a
  `bin`) got a debug bundle by default, which costs a `dsymutil` run per program: a first build of
  this repository took 76.3 s against 49.9 s with no cache. Now a program gets the bundle only in
  a run that shares build blocks (or would, its backend out of reach), where it is what lets the
  block reach another machine. In a run that shares nothing it is compiled as asked and reused
  only in the target folder that built it: the same first build takes 52.4 s, and three worktrees
  take less time and less disk than before. `programs: tied` in `build.json` still ties programs
  in every run.
- Contract: **`programs` in `build.json`** is written only when it is `tied`. A written
  `movable` is read as not chosen (every earlier version wrote it on each save, whoever chose or
  didn't), and the next save drops it. The file's version is unchanged. `hushrun build status`
  shows `programs  follow sharing: …` or `programs  tied: …`, and its JSON has `"programs":
  "follow"` in place of `"movable"`.

- **A program, a proc macro or a build-script binary is keyed by its link environment by
  content** (B-37): the C driver's dry run of the link, the programs it runs and what they load,
  the start files, the C runtime as `ld` finds it, the toolchain's own linker tools and, on macOS,
  the SDK, computed again at every link and lookup. It takes the place of the driver's, `ld`'s,
  `dsymutil`'s and the SDK's size and date in the key; where it can't be told (another driver
  than gcc or clang, a loader variable, link-time optimization in the link, a sysroot other than
  `/`), those stay and the block is reused only on this machine. The list of which file answered
  which request is kept in the block's description. Every linked output's key changes once.

- **A program, a proc macro or a build-script binary may leave the machine** when its link
  environment is known and none of its outputs holds a machine's folder (B-24): the reason
  `linked` is gone, replaced by `link-environment-unknown` (with why) and `toolchain-in-output`,
  for a linked output that holds the toolchain's own folder (B-10). A program that bakes its
  checkout stays `tied`.

- **The audit compares every class** (B-16): a program, a proc macro or a build-script binary that
  could be reused is compiled one time in fifty (every time with `HUSHRUN_BUILD_AUDIT=every`, in
  `observe` whenever found) and compared byte for byte, each file of a program's debug bundle
  included; a difference suspends its key as for a library. A downloaded block's first reuse on a
  person's machine is audited one time in ten whatever its class, and a compile that finds its
  block already stored is a second opinion for every class.

- **On macOS, proc macros, build scripts and programs no longer hold where the toolchain is
  installed** (B-9), so they are the same bytes on two Macs. In a run that shares (the shared
  mode is `observe` or `on`), proc macros and build scripts are linked without their debug map
  (`-Wl,-S`): a panic inside one keeps its message, its location and its frames' function
  names, and loses the file and line of each frame, and a debugger has nothing to step through.
  A run that shares nothing links them as before, with the map. A program that
  gets a debug bundle is compiled with `--sysroot` naming a link beside its outputs
  (`<output folder>/.hushrun/sysroot-…`, one per toolchain). A program whose target folder lies
  outside its workspace (`CARGO_TARGET_DIR` elsewhere) is now keyed by that folder and `tied`:
  its UUID holds the folder's path, and before, two target folders shared one block whose bytes
  were only the first one's. Every macOS proc macro's, build script's and program's key changes
  once.

- **A machine whose linker disagrees with a downloaded program, proc macro or build script keeps
  its own** (B-34): where an audit, a comparison or a compile finds one different from a copy
  that was only downloaded, or `begin` refuses one built here with `differs`, the machine's own
  block stays (in the downloaded one's place), nothing is suspended, and that first key is kept
  to the machine for `keep_days`: not asked of the shared store, not fetched, not uploaded. One
  line says so, and the report to the scope is the new word `link_differs`, which a server that
  doesn't know it records nothing for. A library that differs is treated as before.

- **The prefetch fetches by class** (B-30): proc macros and build-script binaries first, then
  libraries in the manifest's order; programs only when a compile asks for one.

- **A downloaded build script or program is checked before it is reused, and nothing is run to
  check it** (B-38): its headers are read. Its CPU is this machine's; the file is whole; on
  Linux its loader is a file in one of the system's own folders (never one of the workspace or
  the store), each library it needs is found in its run paths or the system's folders, with
  the symbol versions it needs; on macOS each library it loads is a file where dyld looks or an
  image of this system's shared cache. One that fails is a miss: it is compiled here, that
  block takes its place, and the run's log says why. Before, cargo would have run a build
  script that can't start, and failed every build until the target folder was cleaned.

- **A block that holds a machine's folder travels to machines where that folder is the same**
  (B-24): such a block's keys already hold the folder's value (`tied`, the `…-in-output` and
  `…-in-record` reasons, `toolchain-in-output`, `variable-names-base`, `read-in-shared-folder`),
  so another machine
  computes them only where the folder is the same text. A CI job now offers such a block for
  upload, and only a CI job does: every job of a repository has the same paths, and they name
  nobody. This is what shares CI's programs, its test binaries and the libraries that bundle C
  code between jobs. The wrapper tells the relay `bound` beside `portable`; a block whose
  outputs can't be searched has the new reason `unsearchable` and never travels.

- **The link environment names the linker that really runs** (B-18, B-37): it takes the `ld`
  from the one rule that says which `ld` a driver runs (the one `collect2` finds; a gcc 15
  driver's own answer only where that rule believes it) and searches for none itself, and where
  that `ld` is rustc's own `gcc-ld` program (x86-64 Linux) the toolchain's `rust-lld` behind it
  is in the key by content. Before, a `rust-lld` replaced under an unchanged `rustc` kept every
  linked output's key. Where the link environment is unknown, `rust-lld` is named by its size,
  dates and inode.

- A file of 8 MiB or more that a run hashes for the first time (a linker, the toolchain's
  `rust-lld`) is hashed by one wrapper while the others that want it at once wait and read its
  digest, so a cold build pays for it once (B-37).

- **On macOS the C driver is in the link environment by content, as on Linux** (B-37). Before,
  on Apple's targets a driver was keyed by its name and its dry run only, so a changed script
  named with `-C linker`, or another `cc` first on `PATH`, reused the block the old driver
  linked. Every macOS linked output's key changes once more. A list the link line names (an
  order file, a symbol list, a linker script) was and stays in the key by content, and a link
  with a response file (`@file`) is never stored.

- **A program, proc macro or build script compiled with `-C rpath` is reused only where its
  folders are the same** (B-9): rustc writes the way from the output folder to the toolchain
  into it, relative to itself, so two checkouts at another depth link other bytes. Before, the
  second checkout reused the first one's program. Its first key now holds the output folder,
  the dependency folders and the toolchain's folder, and the block is `tied`: it travels only
  from CI, to jobs with the same paths.

- **The check before a downloaded program is reused no longer runs the loader the file names**
  (B-38). It asked an ELF file's own loader (`PT_INTERP`) to list its libraries, and that path
  came from the downloaded bytes: a crafted file could name any program and have it run. On
  macOS a program cut short, built for the other CPU, or loading a `/usr/lib/` library this
  system doesn't have passed the check. All of these are now misses, told from the headers.

- **A checkout whose path holds a space shares its linked outputs again** (B-37): the dry run's
  text was cut at spaces before the checkout's folder was replaced by its name, so the folder
  stayed in the link environment and no program, proc macro or build script was found in
  another checkout. The dry run's command line is also kept with one way of quoting, since gcc
  quotes a folder with a space and not the same folder without one.

- **On macOS a proc macro's and a build script's debug map is dropped only in a run that
  shares** (B-9). It was dropped in every run, also with sharing off or nobody signed in, where
  nothing is gained by it: a build script compiled with debug info
  (`[profile.dev.build-override] debug = true`) lost the file and line of every backtrace frame.
  **To keep file and line while your org shares**: turn sharing off on your machine
  (`hushrun build share off`), or name the package under `never_store` in the build settings.
  The two ways of linking have different keys.

- **A block bound to a machine's folders is offered for upload only by a run whose credential
  is a CI job's ID token** (B-24, B-29). The relay asked whether the run was "in CI", which is
  decided from the environment; it now asks its credential. A token in a job, or on a machine
  where a CI variable is set, offers no bound block.

- **On macOS a folder found where a program's sysroot link belongs is replaced by the link**
  (B-9). Before, every movable program of that output folder passed through, at every build,
  until someone removed the folder by hand. A temporary link a crashed compile left is removed.

## [0.16.0] - 2026-11-14

A test as the unit ([ADR 0080](docs/adr/0080-a-test-as-the-unit.md)): with `tests.unit: test`, a
check reuses each test of a test file on its own, beside its test files, for pytest, Vitest,
Jest, Go, Gradle, Maven, `swift test` and CTest. New, and off unless a check asks.

### Added

- Contract: **`checks.<name>.tests.unit`** (`file`, the default, or `test`) and **`tests.reads`**
  (`file`, the default, or `test`, which needs `unit: test`). With `unit: test`, a test file whose
  own key didn't pass has its tests reused one by one, each under a key of its own
  (`hushrun.unit-key/v1`); a test that starts a process costs only itself; and an audited test
  that fails runs once more alone. pytest, Vitest, Jest, Go, Gradle, Maven, `swift test` and CTest
  know tests; Cargo reuses by test binary and says so once. With `reads: test`, pytest on Python
  3.12 or later, Vitest and Jest watch each test, and a test is keyed by what it read alone
  ([ADR 0081](docs/adr/0081-what-a-test-read.md),
  [ADR 0083](docs/adr/0083-pytest-watches-a-test.md)); below 3.12, and for the other adapters, it
  runs as `reads: file`, and says so once.
- Contract: **`units.tests`** in a run's result, `{total, ran, reused}`, for a run with
  `unit: test`. A run sends its results failures first, up to 50,000 and 8 MiB; an older server's
  5,000 gets the first 5,000 once more, said once, and one that refuses a `savedMs` with no test
  file reused gets the run without it. `HUSHRUN_UNITS`'s `hushrun.json` gains `unit`, `reads` and
  `reuseTests`, and an adapter's file may be `hushrun.unit-facts/v1`, with each unit's tests.
- Contract: an adapter's facts may send each unit's `everyTest`, the file's `opens` and
  `reexports` (followed to the end on a test's own list), `settings.watch`, and each test's
  `neverLeftOut`.
- Hints hold tests ([ADR 0082](docs/adr/0082-hints-with-tests.md)): `hushrun.unit-hints/v1`
  carries a check's tests, their ids sealed with XChaCha20-Poly1305 under a key the server never
  has, so a machine with an empty cache reuses single tests on its first run. A hint with no tests
  is version 0, as before.
- `hushrun why NAME UNIT::TEST` explains one test; its JSON gains `test`. `hushrun ready` counts
  tests where tests are the unit.
- **Vitest** ([ADR 0084](docs/adr/0084-vitest-tests-one-by-one.md)): with `unit: test`, each test,
  named by its suites' names and its own, is reused on its own, and with `reads: test` watched
  through V8's coverage.
- **Jest** ([ADR 0085](docs/adr/0085-jest.md)): Jest 29 and 30 are observed through
  `NODE_OPTIONS`, test files and, with `unit: test`, each test.
- **Go** ([ADR 0086](docs/adr/0086-go-tests-one-by-one.md)): with `unit: test`, a package's tests
  are listed, left out with `-test.skip` and read from the binary's own output; with COMMAND's own
  `-run` or `-skip`, by package.
- **Gradle** ([ADR 0087](docs/adr/0087-gradle.md)): test classes and, with `unit: test`, their
  methods, for Java, Kotlin and Android's local unit tests, on Gradle 8.14 and 9, after one line
  in the settings file that `hushrun init` proposes.
- **Maven** ([ADR 0088](docs/adr/0088-maven.md)): `mvn` and `./mvnw` reuse test classes and, with
  `unit: test`, single tests, through `MAVEN_OPTS`, with no file of the repository changed.
- **`swift test`** ([ADR 0089](docs/adr/0089-swift-test.md)): test targets and, with `unit: test`,
  XCTest and Swift Testing tests, through hushrun's `swift` on COMMAND's `PATH`.
- **CTest** ([ADR 0090](docs/adr/0090-ctest.md)): C and C++ test programs built with CMake and,
  with `unit: test`, each CTest test, through hushrun's `ctest` on COMMAND's `PATH`.

### Changed

- Contract: this machine's store of what test files read is now
  `<cache directory>/units/<id>.v2.sqlite`, with each test file's tests. When only the older
  `<id>.v1.sqlite` is there, a run imports it once and leaves it as it was, for an older hushrun.
  A CI cache step should name `units/*.sqlite`: one that names `units/*.v1.sqlite` restores a file
  no run updates, and a run that imported one in CI says so. The step `hushrun init` proposes now
  names `units/*.sqlite`.
- A skipped test in a run whose command failed records nothing, and its test file records no
  pass: a suite setup that failed, or a runner that stopped, can skip what it hides. In a run that
  passed, a skip is a pass, as before. An adapter's facts may say `skipped`; pytest does.
- A test file that failed while none of its tests failed, such as a failing `afterAll`, records
  no pass for any of its tests: the next run runs them, and what failed runs again.
- When an adapter finds after the command that its runner left out something the plan didn't
  list, `hushrun run` says so in one line and runs the command once more with nothing left out,
  going by that run alone; if that can't be done, or it happens again, nothing is recorded and the
  run fails, saying why. An adapter's facts may say `leftOutUnlisted`.
- With `tests.unit: test`, the audit runs tests, not test files: 2% of every test the plan could
  leave out, at least one, drawn across test files reused whole and tests reused one by one. A
  test file reused whole that holds an audited test runs that test alone, its other tests left
  out; one whose tests this machine doesn't know is still audited whole. One audited test file
  could be most of a run (67% of gin's tests; 717 of the 802 tests click ran after a one-line
  change). With `unit: file`, and past 50,000 tests, the audit still runs test files.

### Fixed

- With tests as the unit, a Gradle JUnit 4 task's plan counts only the tests the task will leave
  out (250 at most, by id): a class of 300 tests that passed said "7 of 301 tests run" while 51 ran.
- After a Gradle run whose test tasks were all up to date, the next plan no longer says `all 5
  test classes run: none had passed here yet`: it says none of them is left out, and that the last
  run here executed none of them. Such a run no longer bounds what reuse can save.
- A report an earlier run wrote in the two seconds before COMMAND started, and COMMAND left as it
  was, no longer gives the run's last line its counts: only a report the run changed is its own.
- A Maven run that failed with a test or failure no class could be told for says once why it
  keeps no pass (`hushrun couldn't tell which test class 1 of its tests or failures belong to,
  …`); only `hushrun why` said it before.
- The plan's line, `observe`'s and `hushrun ready` no longer call a file gone when it is on disk
  and only moved between the sets (a source that is a test file now, a file `tests.ignore` names
  now): they say what it is now, as `hushrun why` does, by the same function.
- Two starts of a test runner in one command, such as two pytests or `ctest -L a; ctest -L b`,
  no longer add up to a test file that ran whole: a test file's tests are counted within each
  start, and one of whose tests never ran records no pass. An adapter's facts may say `start`;
  pytest sends it. A test told by id finished only when every process that ran it finished it.
- A pytest test that `pytest.exit` or an interrupt cut short no longer counts as finished: it
  records nothing, and its test file, which didn't run whole, records no pass. Before, with
  `tests: reuse`, the file could be recorded as passed when that test was its last.
- A pytest fixture of a wider scope whose teardown fails keeps every test it served from a pass,
  in every file it served: pytest reports the error on whichever test ran last, and the test that
  caused it no longer keeps its pass.
- A pytest test file skipped whole as it loads (`pytest.skip(allow_module_level=True)`,
  `pytest.importorskip`) counts as skipped, so in a run whose command failed it records no pass.
- A run whose adapter knows it ran a stale build, such as `ctest` on programs built before the
  last change, is no longer recorded as the check's pass: it says it passed and isn't recorded,
  and the next run runs it. Contract: an adapter's facts may say `staleBuild`.
- A start of a test runner that dies before it says what it saw, such as a second pytest that
  crashes, keeps every test file and test of the run from a pass. Contract: an adapter's process
  may make `<anything>.started` in `HUSHRUN_UNITS` as it begins and remove it once its facts are
  written; pytest's does.
- This machine's record of what test files read is set aside and made anew only when it is damaged
  or of another build: a read-only file, a full disk or an I/O error no longer replaces a healthy
  one, and two runs never set aside each other's.
- A pytest that a test of the run starts and stops no longer keeps every pass of the check out for
  good: only a start of the runner by COMMAND says it began.
- `hushrun why` no longer says a test file or test that just ran "has never been seen run" when
  the run kept nothing of it (a start that died, a module skipped as it loads, a second start of
  Jest, a failed Vitest run with an error no test owns, a stale build, what was left out twice):
  every one the run decided keeps a row with why. Contract: an adapter's facts file may say
  `notKept`, why no pass of a failed run whose failures aren't told by unit is kept.
- `observe`'s count of tests it couldn't follow counts every test of a test file not followed, no
  longer 0 when each was kept from a pass for another reason first.
- What reuse saved is never said to be more than the check took here when it ran everything: a
  runner with workers no longer saves many times the suite's own time.
- `observe` and a plan count the same test files: a data file pytest's doctest plugin collects
  (`test*.txt`) and a file only Vitest's typecheck runs are no longer counted by a run.
- When every test file runs, the plan's line, `observe`'s and `hushrun ready` give the true
  reason: a file every one reads changed, none was followed last time, or none kept a pass last
  time and why; "none had passed here yet" only when that is so.
- `hushrun ready` counts each adapter's units in its own word, as a run's lines do: `CI would run
  all 5 test programs`.
- The plan's line says an audit's runs plainly: `…, and 1 more that already passed runs anyway, as
  a check`, where it said `and 1 more that did runs as a check`.
- `hushrun why` of a test file kept out by one of its tests says which test and why, such as the
  wider fixture whose end failed, rather than pointing at a start of the runner.
- `hushrun why` of a test its test file doesn't have says this machine doesn't know it, rather than
  that it would be reused with its test file.
- `hushrun why` finds a unit no file of the scope names, such as a CTest program, by the name its
  adapter gives it, after a run that reused it: this machine's store no longer forgets it, and a
  Gradle or Maven class of no file (`<project directory>::<class>`) is found whole.
- `hushrun why` says why a test or a test file kept no result the last time it ran here, as the
  run decided it: a skip in a run that failed (such as a Go test that skips because another
  failed), a failure no test explains, a start that died, a stale build, a test its adapter never
  leaves out. Before, it said nothing had changed and no pass counted. A stale build in a run that
  failed no longer records the passes of test files and tests either.
- A run's results of test files and tests fit a server's 8 MiB body, cut from the last as past
  50,000, and any 413, an older server's or a proxy's in front of a server, sends the first 5,000
  again, once; a second is said as a refusal.
- With `reads: test`, pytest's adapter follows what Python modules re-export: a package's
  `__init__.py` that binds names from another module, `from X import *`, and a module's `__all__`.
- pytest's adapter takes a SQLite database a test connects to as read, as it does a file it opens.
- A pytest fixture of a wider scope whose end fails keeps the pass of a test that asked for it at
  run time (`request.getfixturevalue`), and no longer of a test served another fixture of its name.
- pytest's adapter no longer takes a relative path opened after a `chdir` for the file of that
  name it saw before: a test that read `sub/data.py` as `data.py` from `sub/` now has it on its
  list, and runs when it changes.
- With `reads: test`, pytest's adapter takes a test to have read what a fixture it asked for at
  run time (`request.getfixturevalue`) read as it set up, and what a shared setup that started
  inside its window read; and what ran while no test's window was open, such as a
  `pytest_configure` of a `conftest.py`, is every test's.
- A process a pytest fixture of a wider scope starts as it ends, when it switches its parameter
  inside the next test's setup, is its test file's, not that one test's.
- pytest's adapter watches a test only while no other tool uses `sys.monitoring` (a debugger,
  coverage.py's sysmon core, a repository's own tool): with one there it watches nothing, and when
  one appears it stops, gives back its tool id and says why once; each test then reads its test
  file's list.
- `reads: test`'s known misses name a third: a value an earlier test computed and a cache kept,
  such as a `functools.cache` wrapper, which a later test reads without its code running. The
  audit's second run catches it, as it does the other two.
- A `ctest`, `swift test` or wrapper COMMAND that CTest's or `swift test`'s adapter now takes,
  which pytest's adapter took before, stays pytest's where this machine's store says pytest
  reported its test files. Where it doesn't, such as on a CI runner whose cache doesn't hold the
  check, CTest or `swift test` observes it, and what pytest ran under it is no longer observed.
  A run so kept forgets pytest only after two passing runs in a row in which pytest reported
  nothing: one that failed before pytest started, such as `ctest` without its build directory, or
  a single one that found no test, such as `ctest` with an empty build directory, keeps it.
- Jest's adapter fails every test under a failing `afterAll`, which jest-circus doesn't, so a file
  with another failing test no longer keeps those tests' passes and leaves them out next time,
  their `afterAll` with them. After an uncaught exception or an unhandled rejection, which Jest 29
  charges to whatever test is running, no test of its file passes.
- With `reads: test`, Jest's adapter keeps a file opened with every repository file on the stack,
  the test file included: a cache one module above the one that read it, or in the test file,
  reaches each later test that reads it.
- With `reads: test`, a test that reads through a chain of barrels (`export * from`, a CommonJS
  `module.exports = require(…)`) lists every barrel of it, for Jest and Vitest: their adapters send
  `reexports`.
- With `unit: test`, the Go runner passes a test binary's output on until every program the test
  left running lets it go, as `go test` does, instead of stopping 5 seconds after the binary
  exited; such a package's tests still record no pass.
- Jest, Vitest and Go say which tests were skipped (`test.skip`, `describe.skip`, `test.todo`,
  `test.skipIf`, `ctx.skip()`, and Go's `t.Skip()` under `-v` or `-json`) and which start of the
  runner wrote each file, so a skip in a run that failed records nothing. A Jest test file that
  two projects ran ran whole only when each of them finished it.
- Jest and Vitest started more than once in one COMMAND, as a script's `jest a && jest b` does,
  no longer keep the first start's passes when the second fails: the second start leaves a
  `.started` file, no test file or test of that run records a pass, and the run says why once. A
  `.started` file whose content is a JSON object with a `why` gives the reason the run says.
- The line `hushrun init` proposes for Vitest's config is now `plugins:
  [process.env.HUSHRUN_VITEST ? import(process.env.HUSHRUN_VITEST).then((m) => m.default()) :
  undefined]`: the `&&` form it proposed before failed a config that type-checks itself
  (`typecheck.enabled`), with every test passed. For Jest's config it is now `if
  (process.env.HUSHRUN_JEST) require(process.env.HUSHRUN_JEST);`, or a `createRequire` form for a
  TypeScript config that compiles to CommonJS, which a lint's `no-unused-expressions` and
  `no-require-imports` accept. A config with the line in its old form still loads the adapter.
- `hushrun why` for a Go check decides from the same files the run does: a `_test.go` file the
  build tags leave out of every package (testify's `dumpcgo_test.go`, `cgo && testcgo`) is no
  longer called gone, nor does it make every test file run where the run reused them. `why` never
  calls a file on disk gone.
- Where a Vitest config turns on `typecheck`, sets `isolate: false` or runs in a browser, `hushrun
  init` proposes no line for it and says that hushrun can't look at its test files there.
- A script that starts Jest or Vitest for something that runs no test file and then for the tests
  (`jest --clearCache && jest`, `vitest list && vitest run`) is one start again, and keeps its
  passes: a start that ran no test file gives up its claim on the run as it ends, and a start only
  counts as a second one once it runs test files.
- `hushrun why` says what happened when a Jest or Vitest test kept nothing after an error no test
  owns: Jest's error it couldn't charge to a test, or Vitest's error with the file it came from,
  which it says of each Vitest test file of that run too, the files that passed included.
- With `unit: test`, a Go package that failed without `-v` or `-json` keeps no pass of its other
  tests: Go names only what failed, so a test that skipped because another failed looked passed.
  The run says so once, and `hushrun why` says it for such a test; add `-v` to keep them.
- A Jest test that awaits `promisify(exec)` or `promisify(execFile)` gets `{ stdout, stderr }`
  again, `promisify(fs.exists)` resolves to a boolean instead of rejecting with it, and
  `promisify(fs.read)` resolves to `{ bytesRead, buffer }`, on Jest 29 and 30: Jest's adapter
  dropped `util.promisify.custom` from what it wraps. Its wrappers now keep what they wrap
  carries, its name, length and own properties, and add none: `worker_threads.Worker` and
  `vm.Script` have their lengths again, `process.dlopen` its name. A child process the promisified
  form starts is still one hushrun can't follow.
- `hushrun why` gives a test that kept no result the reason its run recorded with it in this
  machine's store, rather than one guessed from COMMAND: a Go test that a panic or a timeout left
  unrun is told so, not to add `-v`, and a `-v` that comes only from `GOFLAGS` is no longer asked
  for. An adapter's facts may say a test's `notKept`; the Go runner sends it.
- Go with `unit: test`: a package whose test leaves a program holding its output past `go test`'s
  own wait now fails with `Test I/O incomplete`, as without hushrun. The runner hands output still
  open after the binary exits to a forwarder and exits, rather than passing it on to its end
  itself, which made `go test` print `ok`.
- Maven and Gradle no longer record as passed a test TestNG skipped because another class's suite
  setup failed: a skipped test, and a class skipped whole, is told skipped, and passes only in a
  run where nothing failed.
- A change to an annotation processor of the build, or to any project a module or project names
  only to its build (`annotationProcessorPaths`, plugin dependencies, `annotationProcessor`,
  `kapt`, `ksp`, `compileOnly`), now runs the tests of the code it generates, under Maven and
  Gradle.
- Gradle: a class whose test JVM died (a crash, `System.exit`, a kill) records no pass. The
  adapter now reads the test-JVM hook's events and the task's failure.
- The test-JVM hook matches a listed test by its whole name: Spock features, parametrized display
  names and Kotest names that differ after a `[` are no longer all left out for one entry; and
  TestNG's interceptor leaves out an inherited test by the subclass it runs in. A test the hook
  left out that its list didn't name makes the run start COMMAND once more with nothing left out.
- Gradle leaves out no JUnit 4 test of a class in the default package by a filter pattern, which
  also left out the test of that name in every class of the same simple name.
- Gradle: a file of a JVM kind that no project of the build compiles, such as a tool beside a
  project's sources that a script builds and publishes to `mavenLocal()`, is now the rest, so a
  change to it runs every test class: a project is read as its source directories, not its whole
  directory. Maven read modules so already.
- Gradle: a test that ends its JVM with `System.exit(0)` under JUnit 4 or TestNG, which Gradle
  calls a success, no longer has its class recorded as passed: the test-JVM hook now also goes on
  each test JVM as a Java agent that says how the JVM ended.
- Maven: a test that reads another module's test classes through a third module's compile-scope
  test-jar dependency now runs when those test classes change.
- Maven: a module another module uses only through a plugin's configuration, such as the
  dependency plugin's `copy` of its jar, is now read by that module's tests.
- Gradle: a test-classpath jar from `mavenLocal()`, or from a file repository in the checkout, is
  no longer dropped silently: one a remote repository supplied is fine, as Gradle's own cache is;
  one a project of the build published reads that project; any other makes its class not
  observed, and `hushrun why` says what to change.
- A Maven run of TestNG no longer counts each test twice in its summary: a report below
  `junitreports/` is left out when Surefire's `TEST-TestSuite.xml` beside it holds every one of
  its cases, and only then, so another tool's reports there are still read; one that holds more,
  or a case renamed, counts the cases it shares with Surefire's once.
- Maven: a module named only in an assembly descriptor (a file the plugin's configuration points
  at, an inline descriptor, or a shared one of another module of the reactor that `descriptorRefs`
  names) is now read by that module's tests.
- Maven: a test class that only an execution the run didn't reach would run (Failsafe's, after
  Surefire failed) is no longer filed as a source, which made the next run at a tree that had
  passed reuse nothing: which files are test classes is one rule, by the test plugins' includes and
  what earlier runs learned, whatever a run reached.
- Maven: after a build that failed and stopped the reactor, the next run no longer says a file of
  a module the build didn't reach "is gone" and runs every test class: such a module keeps what
  the last run that reached it learned.
- Maven: a JUnit 4 class whose static `suite()` runs cases of classes no test file is (Guava's
  testlib) is no longer counted as reused while it runs every time: its cases are its own, it is
  told as never left out, and a failure of one no longer costs every other class of a failed run
  its pass. Under Gradle such a class (with `@RunWith(AllTests.class)`) was no test class at all,
  and its cases were dropped from the counts: now they are its own, in the same way.
- The line that says why every test file runs uses the adapter's word, as the counts do: `every
  test class runs: no run here has read Maven's reactor yet`, `every package runs`.
- Gradle: a test task of which the check's store knows no test class now executes in that run,
  never up to date nor from the build cache, so the first run through hushrun always learns, in
  `observe` and `reuse`; the note for a run that executed no test task no longer advises another
  command (`--rerun-tasks` is another check). `hushrun.json` gains `known`.
- Gradle: a run in which every test task was up to date, or came from the build cache, now says
  so in one line, with what makes Gradle run them, instead of a line that read as if tests ran.
  The report search can tell a report the run didn't write from one it did, however new its
  time (`hushrun_reports::before` and `find_changed`).
- Gradle: each JUnit 4 task's facts now say how many of its tests it leaves out at most
  (`settings.leaveOutAtMost`, 250, by filter patterns), so that a plan can count past them as run
  rather than reused.
- A `gradlew` script that starts Gradle again after a failure no longer has its second start's
  pass replace the first start's failure: each start keeps its own facts.
- `swift test --skip-build` is no longer observed: it runs an earlier build's products, whose
  passes hushrun recorded for the files as they were.
- `swift test`: a target built with a build-tool plugin of another package reads its package
  whole; a console `passed` line counts only after the test's `started` line; a list after the
  run that fails, where tests were left out, runs the command again with nothing left out;
  XCTSkip and Swift Testing's disabled tests are told as skipped (under `--parallel`, in a run
  that failed, an XCTest pass may be one); each hushrun `swift` is a start of its own; and the
  plan's `swift package describe` gets a command's own `env NAME=value` assignments.
- hushrun's `swift` no longer waits for output a program `swift test` left running holds open: it
  returns with `swift test`, a forwarder of its own passes on what that program prints later, and
  that run records no pass.
- `swift test`: an executable target is read by every test target, which may start it; hushrun's
  `swift` stops waiting a second after swift ends whatever output keeps arriving, and keeps at most
  16 MiB of it.
- `swift test`: what reuse saved is no longer a multiple of the run: Swift Testing runs a target's
  tests at once, and each test's time is now its share of the moments it ran, not its wall time
  ("reusing 317 tests saved about 2m 57s" of a 3-second suite).
- `swift test`: hushrun keeps only XCTest's `Test Case` lines of what swift prints, as they go by,
  so a suite that prints more than 16 MiB besides is still recorded; past 16 MiB of those lines,
  or with output still held after swift ended, the run says once why no test is recorded, and
  `hushrun why` says it of each test.
- CTest: a header a program of the project writes (a generator built and run by the build) now
  makes each test program that includes it read what the generator is built from, on Ninja and
  Makefiles, so a change to a header the generator includes runs those programs.
- CTest: a program or file a test names in its arguments or its `ENVIRONMENT`
  (`add_test(NAME x COMMAND driver $<TARGET_FILE:server>)`) is read by its test program; a
  directory of a build named there makes it read every source and not up to date.
- CTest: each `ctest` of a command is a start of its own, so two of them never add up to a test
  program that ran whole.
- CTest: a test preset's `execution.repeat` of `until-pass` no longer records a pass that came
  after a failure, its `filter.include.index` leaves nothing out, and its `execution.showOnly`
  is not observed.
- CTest: hushrun's own listings no longer overwrite a test preset's `outputLogFile` or
  `outputJUnitFile`.
- CTest: an in-source build (`cmake -B .`) is said not to be observed, rather than silently
  reusing nothing.
- CTest: a test whose program isn't built here is marked so whichever test of its unit comes
  first; skipped and disabled tests are told as skipped, so in a run that failed they record no
  pass; and the plan's listing and walk get a command's own `env NAME=value` assignments.
- CTest: a run in which a test of a program older than what it is built from ran (a source
  changed, nothing built) no longer records the check's pass: it says once that the pass isn't
  recorded, naming the program, what changed, and to build before ctest, and the next run on the
  same code runs again.
- CTest: whether a test program is older than what it is built from is decided once, the same on
  Ninja and Makefiles, by the files' own times at their own resolution, and `ninja -n` is no
  longer asked: a target that writes a header on every build (`add_custom_target(… ALL …)`) no
  longer keeps every run from recording, a file system with coarse times no longer looks old, and
  each program the build makes in a directory a test names must be up to date. The line names the
  file and the object, and when make compares whole seconds and a build can't help, says to touch
  the file.
- CTest: a fixture or a test depended on whose program isn't built here (`cmake -E
  make_directory`, `sh -c`) no longer makes every test that needs it read every source: it adds
  only what its command names, a script of the repository included; and a test no longer reads
  the programs of the other tests that require the same fixture. In a project of 21 programs, a
  change to one library ran 6 again rather than 10.
- CTest: the plan's listing is taken once, by the `ctest` COMMAND starts, and never by a later
  start or one under a wrapper, which list for themselves; and a failed test the listing didn't
  name (one discovery added after it) keeps every pass of its `ctest` out.
- CTest: a flag or a link option configured and not built makes the program old, as the build
  sees it: on Makefiles by `flags.make` and `link.txt`, on Ninja by what its log records of each
  command. Before, the old program's pass was recorded.
- CTest: a build tree older than its own configuration (a `CMakeLists.txt`, a test's properties or
  an included `.cmake` file edited, and not configured) records no pass, the check's included,
  and says to configure and build before ctest. Before, the old programs' passes were recorded,
  and later runs left out tests that failed once built.
- CTest: on a stale build the run's line no longer calls a file only a stale program reads new
  ("all 22 test files run: include/fmt/args.h is new"): a stale program's files keep their sets,
  so the line and `hushrun why` say the same.
- CTest and `swift test`: a shell line or script that starts `ctest` or `swift test` by its path
  (`sh -c "/opt/cmake/bin/ctest …"`) says it isn't observed, in the words a COMMAND that does
  says, where it said nothing.
- The run's lines count each adapter's units in its own word: `22 test programs` (CTest),
  `7 test targets` (`swift test`), `test binaries` (Cargo), `packages` (Go), `test classes`
  (Gradle, Maven), where they all said `test files`.
- CTest: a rule that leaves its output as it was when its bytes are the same (`copy_if_different`)
  no longer keeps its program old after every build on Ninja, whose log says the rule ran; on
  Makefiles the line says which file to touch.
- CTest: a custom command's `DEPFILE`, the programs of the fixtures and tests a test depends on, a
  program a test program waits for or has compiled in, and a program a test names by a relative
  path are now read; on Makefiles a source newer than its object makes the program stale; an
  in-source build says so in the run; and for `ctest` as the command the project's discovery runs
  once less, the plan's listing being taken.
- CTest and `swift test`: a file of a source kind that the build's graph gives to no test program
  or test target (a target no test depends on, `cases/*.c` a test reads at run time, a
  `Fixtures/` tree) is in the rest set, so a change to it runs everything. A program whose build
  couldn't be read no longer makes every C and C++ file a source.
- On Windows, hushrun's `ctest` and `swift` end with the real program's exit code whole, where
  one past 255 used to end as 1.
- On Windows, hushrun's test runner ends with a Cargo or Go test binary's exit code whole, as
  its `ctest` and `swift` do, where one past 255 used to end as 1.
- hushrun's `ctest` and `swift` end on a signal sent after the real program ended, rather than
  ignoring it.
- The real `ctest` or `swift` hushrun starts is the one a shell would: an empty `PATH` entry is
  the current directory, a relative one is from it, and a link to one of hushrun's own programs
  is passed over.

## [0.15.0] - 2026-11-14

Sharing build blocks through a backend ([ADR 0078](docs/adr/0078-sharing-build-blocks-through-a-backend.md)):
when an org's backend keeps a shared store of compiled crates and the person lets this machine
take part, `hushrun run NAME -- COMMAND` uploads what it builds, sealed with each block's own key,
and reuses what another machine built. Off unless the org shares. `hushrun run CHECK…` shares
nothing: it reuses this machine's own store, and reads a saved fetch, but never asks the backend.

Sharing build blocks in CI and sandboxes ([ADR 0079](docs/adr/0079-sharing-build-blocks-in-ci-and-sandboxes.md)):
a CI job's `hushrun run NAME -- COMMAND` whose org shares gets the wrapper, in a store that goes
with the job, and asks as itself with its ID token (`hushrun run CHECK…` gets none in CI); an
agent's sandbox shares as the org's mode says, and fetches at setup what its later runs reuse
offline.

### Added

- Contract: **in CI, `hushrun run NAME -- COMMAND` sets `RUSTC_WRAPPER` when the org shares build
  blocks** (`hushrun run CHECK…` never does there): the results lookup carried `Hushrun-Build:
  on`, the job can be asked as itself, and `open` answered within 5 seconds. The store is `hushrun-build-<run>-<attempt>-<digest>` under `RUNNER_TEMP`,
  named by the job (elsewhere a folder of the run's, removed with it), with a 2 GB floor. A backend that didn't answer in time is one line,
  `build reuse is off for this run: the backend didn't answer in time`; an org that doesn't share
  changes nothing.
- Contract: **in GitHub Actions every build request carries the job's ID token**, also beside an
  agent token, minted again near its expiry and after a 401; with none, sharing is off and the
  run says why. Elsewhere in CI an agent token reads and never uploads.
- Contract: **the end of a CI job's command waits for its uploads**: up to 2 minutes for a job
  that writes trusted blocks, 20 seconds for any other, never more than a quarter of what the
  waiting blocks' compiles took, for the whole call.
- Contract: **`hushrun build fetch`**, for a sandbox's setup phase: saves the crates the org's
  newest build of this repository used, sealed, with no token, into the store's `prefetched/`,
  good for 24 hours; a later run with no network or token reuses them and sends nothing.
  `--format json` gives `blocks`, `bytes`, `hints`, `store` and `good_for_hours`.
- Contract: **lookup requests of the build protocol carry `commit`**, the workspace's, when it can
  be read; an older backend ignores it.
- Contract: **`hushrun repository usage` shows the org's shared store** when the backend's usage
  answer carries `shared_store`: `shared     3.2 GB held, of 10 GB`, and, when a smaller allowance
  is coming, `being trimmed to 10 GB from 2026-11-03`. `--format json` passes it on as
  `usage.shared_store`, only when the server sent it; an answer without it reads as before.
- Contract: **`open`'s off reason `contract`** (`OffReason::Contract` in `hushrun_core::blocks`):
  the org's plan sets its shared storage by contract alone, and none is set yet. The run says so
  in one line and to get in touch with hushrun to set it, also in a CI job, which then runs
  unwrapped; an older CLI reads the word as unknown.
- Contract: **`HUSHRUN_BUILD_AUDIT`**, read as `hushrun run` begins: `every` compares every
  compile that could be reused with its block, `none` none (for tests; it removes the check
  that catches two compiles with one key and different bytes, and the run ends with `build: the
  audit is off for this run`), anything else one in fifty. `HUSHRUN_BUILD_KEY_LOG`, an absolute
  file, gets one JSON line per compile with each key's parts, whether it found a block, whether it
  differed, and the run's audit setting.
- **Portable blocks** ([ADR 0077](docs/adr/0077-portable-build-blocks.md)): keys no longer name
  the machine, so the same toolchain and sources give the same keys on two machines, and each
  block records whether it may ever leave the machine and why not. The compiler is known by its
  content (the SHA-256 of `rustc`, its libraries and the standard library, and `rustc -vV`), not
  by its path and dates; the cargo home and the toolchain are named in keys like the workspace,
  and every compile's paths under the cargo home read `/hushrun/cargo`; a proc macro is named by
  what it was built from and by the crate metadata in it. A library's key no longer holds the
  SDK or the linker's variables, nor the bytes of the static libraries beside it when its `.rlib`
  holds only its own objects. Nothing leaves the machine yet. Every local key changes once, so
  blocks stored before are built again and expire.
- A block whose bytes or records hold a folder of the machine (the cargo home, the rustup home,
  the home folder, or a toolchain a variable names) is reused only where that folder has the same
  value. Before, two people sharing one store, or one person who changed `CARGO_HOME`, could get a
  library built with the other cargo home. Each value now compiles once and keeps its own block.
- Where the toolchain has rustup's `rust-src` (or `rustc-dev`), compiles inside `hushrun run`
  are given a view of the toolchain without those sources (`--sysroot`), since with them rustc
  gives some crates another crate hash and one machine's blocks failed to load on another. For
  those compiles, an error that points into the standard library shows `/rustc/<commit>/…` and
  no source line, and debug info names the standard library's files that way. The view is a
  folder of links in the store, made as `hushrun run` begins and swept like unused blocks.
- Contract: **`hushrun build share on|observe|off`**, saved as `share` in `build.json` (`on`
  unless set), and **`HUSHRUN_BUILD_SHARE`** for one command. It lowers the org's shared mode on
  this machine and never raises it. `hushrun build status` shows it, and what sharing does here
  and why (`share` and `sharing` in `--format json`).
- Contract: a top-level **`build: env:`** list in `hushrun.yaml`: every compile of the repository
  is keyed by those variables, on every machine and in both forms of `hushrun run`. It changes no
  check's definition.
- Contract: the run's line says how many reuses came from the shared store (`331 of 372 crates
  reused (212 from the shared store)`), and one more line only when something needs saying: why
  sharing is off or stopped for the run, how many blocks wait to upload, or which variables held
  blocks back.
- Contract: `close`'s counts carry **`comparedDiffered`**, how many of the comparisons differed;
  a server that doesn't know it ignores it.
- The relay: the part of `hushrun run` that talks to the backend for the wrappers over a Unix
  socket in the session's private folder. Cargo never waits for it; a fetch is started only when
  it should arrive within half the crate's compile time, and given up as soon as it can't; three
  failures rest it for 30 seconds; a refusal mid-run stops sharing for the run and keeps what
  waits to upload.
- The store keeps a record beside each block of where it came from: built here (and by which
  host, org and credential), or downloaded (and who vouches for it). Only a block built here goes
  up, in the org that built it; a downloaded block is reused only while a server the run belongs
  to vouched for it within a day, or when no server can be reached.
- The outbox, `incoming/` and the run folders in the store, swept with dead runs; uploads end with
  the command, those in flight getting 5 seconds.
- `zstd` (C, built with `cc`) compresses packs; it is in the binary and in `hushrun-core`'s `pack`
  feature, and listed in the notices.

### Changed

- Contract: **in CI, `hushrun run` no longer always leaves `RUSTC_WRAPPER` alone**: `NAME --
  COMMAND` sets it there when the org shares build blocks (see Added); `hushrun run CHECK…` still
  never does in CI.
- Build blocks, from a review of the relay: a block whose output holds the value, 8 bytes or more,
  of any variable no CI system or build tool set stays on the machine (it was 16 for names that
  don't look like secrets); the prefetch starts at the first compile that asks, so a run that
  compiles nothing downloads nothing; a stale vouch is decided within half the block's compile
  time, so a slow backend never delays cargo; a downloaded block that differs from a compile here
  is suspended as well as replaced; a pack that would unpack past 64 times its size, or past the
  disk's floor, is refused before any file is written.
- A block whose output holds the value of an environment variable that looks like a secret and
  isn't in its key, or that was compiled for `target-cpu=native`, never leaves the machine. On the
  machine, `target-cpu=native` is keyed by what the compiler reports for this host, asked once per
  compiler.
- A key suspended because a downloaded block differed or couldn't be loaded comes back after the
  store's kept days.
- Build blocks: a block that can't be put in place now compiles with the wrapper's remaps
  (storing nothing) rather than as asked, so its dependents keep the keys other machines
  compute; a dependent of a crate compiled as asked stays on the machine; two runs on one store
  that download the same block leave its folder where it is. Before, a reuse could copy from a
  block another run's download was replacing, compile as asked, and give a dozen dependents keys
  no other machine computes.
- Shared `observe` downloads each block it compares once (it fetched each twice, the prefetch's
  copy unused), and its summary says how many blocks it compared and how many differed.

### Fixed

- `hushrun run CHECK…` in an org that shares build blocks says once, when a check compiled Rust,
  that it didn't use the shared store: ``build: only `hushrun run NAME -- COMMAND` uses the org's
  shared store: this run's crates were neither downloaded from it nor uploaded to it``. It still
  shares nothing; it asks the backend whether the org shares with one results lookup, and only
  after a check compiled. In CI, where that form sets no wrapper, it says nothing.
- `hushrun build fetch` says which credentials it takes, in its help and when it finds none: an
  agent token in `HUSHRUN_AGENT`, an agent or a personal token in `HUSHRUN_TOKEN`, a person's
  sign-in, or in GitHub Actions the job's ID token. It already worked with a person's sign-in;
  the error named only `HUSHRUN_AGENT`.
- `hushrun repository usage`: an org whose shared store has no allowance no longer reads
  `0 bytes held, of 0 bytes`. The line says why there is none, from the usage answer's `reason`
  when the backend sends one: `nothing held: the plan sets its storage by contract, and none is
  set yet`, or `the plan includes no shared storage`; with no reason, `no storage is set for it`.
  Contract: `usage.shared_store` in `hushrun.repository.usage/v1` may carry `reason`.
- Build blocks: **on x86-64 Linux, a crate that uses a proc macro is shared like any other.**
  rustc links there with its own lld and hands the C driver the toolchain's folder as
  `-B<folder>`; what a proc macro's block kept of that named the folder as this machine has it,
  so the macro counted as one another machine would name differently, and every crate compiled
  against it stayed on the machine, with no line that said so. The kept flag now names the
  toolchain, as the rest of the block does.
- Build blocks: **with gcc 15, a program or proc macro linked by another `ld` earlier on `PATH`
  is no longer reused.** gcc 15 answers `-print-prog-name=ld` with the `<target>-ld` it finds on
  `PATH` (`/usr/bin/x86_64-linux-gnu-ld` on Ubuntu 26.04), but its `collect2` still runs the
  first `ld` on `PATH`; the key named the first. Now a path from a driver that links through
  `collect2` counts only when the driver says it without any `PATH` too (its own folder, a `-B`
  folder, or an `ld` built in); otherwise the `ld` is looked up as `collect2` does. One more
  question per link in that case, none with rustc's own lld, clang or older gcc.
- Build blocks: a run that passes through because `RUSTC_WRAPPER` is set already (sccache, for
  one) says so where its org shares build blocks: `build reuse is off for this run: another
  compiler wrapper is set (RUSTC_WRAPPER)`. Before, it said nothing, and the shared store was
  silently unused. Where the org doesn't share, or reuse is off here, it still says nothing.
- Build blocks: **an agent's run on a person's machine no longer turns build reuse on by
  itself.** A machine with an agent token and no `build.json` was taken for a sandbox, so on a
  laptop where an agent ran with a token, crates were reused and shared without anyone choosing
  it. A machine is a sandbox for this only when no person is signed in to the backend there and
  the run carries an agent token; where a person is signed in, an agent's run follows that
  person's `hushrun build` settings, off by default.
- Contract: **a person's or an agent's token used in CI says so.** Every build request of such a
  run and its results lookup carry `Hushrun-Ci: 1`, and the lookup names the run's repository
  (`?repository=`). The backend then lets the token read that repository's trusted blocks alone
  and write nothing, and `open` says `"untrusted": "credential"`: the run uploads nothing, makes
  no marker, and says once `build: this job reads the repository's trusted blocks and writes
  none: it uses a person's or an agent's token in CI, not the job's own ID token`. Before, a main
  job and a pull request job holding one token shared that token's scope. Outside CI nothing
  changes, and a job's own ID token is asked as before.
- Build blocks: **a run that is not sharing reuses no block it only downloaded.** After an admin
  turned an org's sharing off or deleted its blocks, after `hushrun build share off`, and signed
  out, a machine went on reusing the blocks it had downloaded for as long as it used them: a run
  with no relay was taken for one that is offline. Now only a run that would share and whose
  backend couldn't be reached counts a download whatever its age. Where sharing is off by a
  decision (the org's, the person's, nobody signed in, `open` saying no, a refused caller, or
  `hushrun run CHECK…`), the crate is compiled, once, and that block is built here from then on.
  A block built here is reused as before. "Couldn't be reached" means no server gave any HTTP
  response: a redirect, a proxy's or captive portal's page, an answer cut on its way, an error
  status or a refused credential request is an answer, and downloads are compiled once then.
- Build blocks: a program, proc macro or build script whose `-l` library is found in a folder
  the C driver or `ld` adds (the system's library folders, `LIBRARY_PATH`'s, on macOS the SDK's)
  no longer reuses one linked against another file there. Such a library was "covered by the SDK
  and the linker" and keyed by nothing, so swapping it kept the key. Now every place it may be
  found in those folders is keyed by SHA-256 or as absent, a GNU linker script found there
  (glibc's `libc.so`) has the files it names keyed the same way, and a script that does more, or
  a sysroot other than `/`, builds without storing. With the `ld` question below, about 5.5 ms
  more per link and 2.5 ms more per lookup on Linux with gcc, nothing more on macOS.
- Build blocks: a program, proc macro or build script no longer reuses one linked by another
  `ld`. The key named the C driver (`cc`) by its size and date, not the `ld` it runs, which
  `collect2` takes from `PATH`: another `ld` earlier on `PATH` linked other bytes under the same
  key. Now the driver is asked which `ld` it runs (`-print-prog-name`, then `collect2`'s search),
  at every link and before every lookup, and that file is keyed by where it lies, size, dates and
  inode; on macOS it is the selected Xcode's `ld`. clang's `--ld-path=` is taken as the linker,
  and a link given a specs or configuration file (`-specs=`, `--config`) builds without storing.
  About 12 ms more per link and per lookup on macOS, where the driver answers slowly, and
  about 1 ms on Linux with gcc.
- Build blocks: a program, proc macro or build script linked with a variable the linker reads
  from its own environment set no longer reuses one linked without it. Apple's `ld` reads
  `RC_UUID_SALT` (every output's UUID) and `LD_APPLICATION_EXTENSION_SAFE` and `LD_NO_ENCRYPT`
  (a dynamic library's header), and the key held none of them. Now every variable whose name
  starts with `LD_`, `RC_` or `COLLECT_`, and `LDEMULATION` and `GNUTARGET`, is keyed for a linked
  output.
- Build blocks: a proc macro in a `target/` folder restored from a cache or copied from
  elsewhere no longer gives its dependents the keys of the macro its record names. The record
  beside it was believed whenever its own SHA-256 matched the file, so a doctored macro with a
  record naming the honest one gave every crate built against it the honest key, and a trusted
  CI job uploaded those crates. Now a record is believed only when the run's own store holds the
  block it names with the same file; any other proc macro is named by its bytes, and nothing
  built against it leaves the machine. In CI the store starts empty, so a job shares only what it
  compiled itself.
- Build blocks: a record beside an output answers for the file's bytes without a read only when
  this store's wrapper wrote it. A record restored with a `target/` folder whose stat matched the
  restored file (size, modification time, inode, device) answered for any bytes it claimed, so a
  library or proc macro could be keyed as other bytes than it held. Records are now sealed with a
  secret the store keeps (`seal` at its root); any other record has its file hashed first, once.
- Build blocks: a dependent that can't load a crate whose record came with a restored `target/`
  no longer suspends, or reports as `rejected` to the shared store, whatever block that record
  names. The record alone decided which first key was suspended and which download was reported,
  so a planted record could get a good shared block reported. Now only a block the run's own
  store confirms is acted on; any other such crate is removed so cargo builds it.
- Build blocks: a lookup of stale vouches that panics no longer holds up its run. Its mark stayed
  set, so the end of the command waited until uploads were cut off, and every later question
  about a stale download waited out its budget and was a miss. Now the mark goes however the
  lookup ends, and the next question starts a lookup of its own.
- Build blocks: an upload that panics in the middle of a run no longer holds up the end of its
  command. The end waited its whole deadline (10 seconds on a person's machine, up to 2 minutes in
  a CI job), then sent no `close`, and no later check in the same process uploaded anything. Now
  the end goes on at once and sends `close`; what the upload held goes back at the next run's
  start, as after a crash.
- Build blocks: when the shared store's host can't be reached while the backend can (a sandbox
  behind an allow-list), the run says once which host to allow, by its name alone, and so does
  `hushrun build fetch`. Before, downloads failed silently, and a line about the backend could
  carry a download's signed link.
- `hushrun build status` in CI says what `hushrun run NAME -- COMMAND` does in the job and why,
  from the same function a run asks: reuse in the job's own store when the org shares (reading
  only with an agent token outside GitHub Actions), or nothing, because there is no backend or the
  job can't mint an ID token. Before, it said `this is CI, where hushrun run reuses nothing`,
  stale since CI reuses when the org shares.
- Build blocks: an agent's sandbox with the network reuses and shares when its org shares. A run
  under an agent token on a machine where no person is signed in now has reuse on, in the store,
  and shares as the org's mode says, as the table of who shares says; `HUSHRUN_BUILD=off` still
  turns it off, and so does an `off` written on the machine (below). Before, only a run from a saved `hushrun build fetch` counted as a sandbox, so a
  sandbox with the network reused nothing unless `HUSHRUN_BUILD=on` was set.
- `hushrun build fetch` with nothing to sign in with says to set `HUSHRUN_AGENT` for the phase,
  the variable the documentation gives an agent's string, and that an agent token in
  `HUSHRUN_TOKEN` works too. Before, it named only `HUSHRUN_TOKEN`.
- Build blocks: `HUSHRUN_BUILD=true` or `false`, which `hushrun plan --format env` and `hushrun
  artifact resolve` print for a shell to evaluate, no longer turns build reuse off. Only `off`,
  `observe` and `on` set the mode for one command; those two values count as unset, silently.
  Before, the next `hushrun run` after `eval "$(hushrun plan --format env)"` said
  `HUSHRUN_BUILD="true" is not valid` and reused nothing, in CI too.
- Nothing from the HTTP client's internals reaches a person's terminal without `-v` or
  `HUSHRUN_LOG`: a `WARN tcp set_nodelay error` line from hyper was printed in the middle of a
  build.
- Build blocks: a backend that stops answering in the middle of a run is said in one line, once,
  and uploads rest as downloads do: a `begin`, PUT or `commit` that errors or times out counts
  toward the three failures that rest the relay, and while it rests no new `begin` goes. Before,
  nothing was said and `begin`s kept going: 138 were dropped in one run.
- Build blocks: a `TMPDIR` too long for a socket's path falls through to `/tmp` for the relay's
  socket, as an unset one does. Before, it turned sharing off for the run.
- Build blocks: in a repository with several scopes in its `hushrun.yaml`, `hushrun run NAME --
  COMMAND` without `--scope` shares build blocks, which belong to the repository, not to a scope.
  It makes no results lookup, so its `open` asks whether the org shares, and an org that doesn't
  says nothing. Before, it never shared and said nothing.
- Build blocks in CI: only a job whose policy says it writes the repository's trusted scope
  (`protected/…`) gets the trusted job's 2 minutes at its end; a pull request's job gets 20
  seconds. Before, any job that wrote with no reason it wasn't trusted counted as trusted, and a
  pull request's job was held about 42 seconds against its 20.
- Build blocks: a `commit` answering `differs`, an upload that arrived broken, keeps the block
  built here and tries it again later; only `begin` refusing `differs` (a trusted copy with other
  bytes) discards it, and the run says in one line how many blocks it discarded. Before, a
  `commit` answering `differs` deleted the machine's own good block, silently: in one run a store
  fell from 360 blocks to 62.
- Build blocks: a fresh machine reuses what its prefetch downloaded. A wrapper that gives up on a
  download that wouldn't arrive within half its compile no longer counts as a failure; only a
  request that errors or times out does, and three of those rest the relay, which then sends
  nothing new but still answers from the hints, packs and vouches it holds. Before, three give-ups
  on small crates at the start of a parallel build rested it for 30 seconds, during which it
  answered no hint request: in one run 232 packs (199 MB) were downloaded and 1 crate reused.
- Build blocks in CI: a job whose tracked files differ from its commit (a version bump or a
  nightly `cargo update` before the build) names no commit in its build requests, so the backend
  doesn't take what it builds for that commit's; it is checked once per run. Before, every job
  named `HEAD`, whatever it built. A file git doesn't track isn't compared.
- Build blocks: a warm build whose downloaded crates were vouched for more than a day ago asks
  about them all in one lookup, sent as `open` answers, which each crate waits for within half
  its compile. Before, each crate waited up to half its compile for `open`, then asked alone:
  6.2 to 6.7 seconds against 1.7 to 2.1 for 83 crates.
- Build blocks: a withdrawn download is no longer reused once its entry is a day old. Only an
  `open` that failed, or didn't answer within half the crate's compile, counts as a server that
  can't be reached; once `open` has answered, a crate whose answer doesn't come in time compiles.
  A server's "no" is kept in the block's record (`origin.json`'s entry says `"word":
  "withdrawn"`), and that block is never reused as a download again, also offline; the downloaded
  blocks a run reused are asked about again at its end, so a machine in daily use never goes
  stale. Before, a question not answered within half a small crate's compile counted as a server
  that can't be reached: 14 of 53 withdrawn blocks two days old were reused.
- Build blocks: everything after a command, the last uploads and `close`, has one deadline. A
  `begin` or `commit` that doesn't answer is cut off at it, as a PUT was, and counts a cut-off;
  `close` goes within it. In CI that is the end's 20 seconds (2 minutes for a job writing trusted
  blocks), never less than `close`'s 5; on a person's machine 5 seconds for uploads and 5 for
  `close`. Before, a stalled `begin` ran out its own 10 seconds and `close` added 5: a job stayed
  29.3 seconds after its command on a 20-second limit.
- Build blocks in GitHub Actions: a slow ID token endpoint no longer slows cargo or holds the job
  after its command. A token near its expiry is renewed in the background and still sent until it
  expires, also when the renewal fails; a request with no token waits for the one mint in flight
  only within its own deadline (5 seconds at most for the mint), and no token is minted once the
  command has ended. Before, every request waited in turn for each mint: with an endpoint taking
  9 seconds, cargo took 96.7 seconds against 37.6, and the job stayed 65 seconds after its
  command.
- Build blocks: a run that uploads nothing (one from a saved fetch, an agent token's in CI)
  leaves no outbox marker for what it builds and says nothing about uploads; before, a sandbox's
  offline run said blocks waited to upload, under a credential no run could have. Shared
  `observe`'s comparison opens a downloaded pack within the room a download gets (64 times its
  size, and the disk's floor), so a pack made to expand costs it no more work than a download.
- `hushrun build fetch [CHECK]...` takes the checks to fetch for, by the names `hushrun run` runs
  them under, and asks the backend for each one's newest manifest; with none, it asks for the
  repository's newest. Before, it named no check, and a backend that matches the check exactly
  answered an empty manifest, so a sandbox fetched nothing. The test fake now answers each
  `open` with the named check's manifest, as the contract says.
- In GitHub Actions, `hushrun build fetch` saves into the job's own store, and a later step of
  the same job whose backend can't be reached reuses what it fetched, read only, as a sandbox's
  later phase does: a coding agent on a GitHub Actions runner behind a firewall is served. Before,
  a CI run never read a fetch, and the fetch went into the cache directory. Elsewhere in CI,
  `hushrun build fetch` now says it has no store that lasts to the next step.
- `hushrun build fetch`: a saved fetch serves only a run of the same backend host, org and
  repository, and only while that backend answers nothing in the run; an answer always wins,
  that the org doesn't share, a 401 or a 403 included. Before, a fetch served another repository,
  another org, and a run whose backend said the org had turned sharing off.
- In GitHub Actions, when the job has an ID token (`permissions: id-token: write`), results
  requests carry it before an agent token or `HUSHRUN_TOKEN` beside it, as the repository's
  ledger already did, so the answer that turns build sharing on is one to the job itself. A job
  without an ID token shares no build blocks, whatever token it holds; before, an agent token
  there read the org's blocks.
- Build blocks in CI: a job never reuses or uploads what another job left on a runner that keeps
  its temporary folder. The job's store and its credential's fingerprint are named by the
  repository, run, attempt, job and the job's own request token; another job's store found at
  the start is removed unread, and only markers of this job and its store go up. Before, every
  GitHub Actions job had the same fingerprint, and a main branch's job uploaded, as trusted, 29
  blocks a pull request's job had built.
- Build blocks: a variable whose name merely starts like a CI system's (`BUILD_ENV`,
  `CI_REGION`, `AGENT_POOL`) is searched for in a block's outputs like any other, so a block
  holding its value stays on the machine. Only the exact names a CI system documents as its own
  are left out, and only in that system; the shell's `_`, `PWD` and `OLDPWD` are left out too.
  Before, any name under a CI prefix was left out, and a 14-byte `BUILD_ENV` reached another
  machine, whose program printed the first machine's value.
- Build blocks: **a written `hushrun build off` wins in a sandbox too.** Where no person is
  signed in and the run carries an agent token, reuse is on by default; a settings file there
  that says `"mode": "off"` now turns it off, for the run and for a saved fetch, and nothing is
  shared. No file, or one that names no mode, leaves reuse on, and `HUSHRUN_BUILD` still sets one
  command's mode over either. A settings file there that can't be read turns reuse off and says
  so. `hushrun build status` says the same.
- Build blocks: **a save of another build setting writes no mode nobody chose.** `build.json`
  names `mode` only once someone chose it with `hushrun build on|observe|off`; `hushrun build
  share …` keeps the mode the file had and writes none where it had none. Before, any save wrote
  `"mode": "off"`, which in a sandbox would have counted as a written off and turned reuse off.
  A file with no `mode` is `off` on a person's machine, as before, and 0.14.0 reads it the same.
- With `tests: observe` or `reuse`, a Vitest test that awaits `promisify(exec)` or
  `promisify(execFile)` gets `{ stdout, stderr }` again, and a rejection carries both, as without
  hushrun: the setup module's wrappers now keep what they wrap carries, `util.promisify.custom`
  among it, and `fs.realpath.native` and `fs.realpathSync.native` are there again. A child
  process the promisified form starts is still recorded as one hushrun can't follow, and a path
  `native` resolves as a file the test file read.
- A blob-less or tree-less partial clone read through the git CLI (`HUSHRUN_GIT_READER=cli`, a
  SHA-256 repository, or one gix can't open) fails with `E_MISSING_OBJECTS` and its advice on git
  2.43, as on newer git. git 2.43 dies on the object it can't fetch from the promisor remote
  instead of saying it is missing, and hushrun said "output ended early". Another early end of
  `git cat-file --batch` now shows git's own error.
- A partial clone never fetches what it lacks while hushrun reads it, on any git: resolving a
  revision no longer reads its tree, `--config-ref` reads its file without fetching, and a git
  older than the 2024-05 security releases, which ignores `GIT_NO_LAZY_FETCH`, finds no transport
  to fetch with (`GIT_ALLOW_PROTOCOL`). A missing tree, subtree or blob is `E_MISSING_OBJECTS`
  naming it on git 2.43 and newer git alike, whichever reader runs, where git 2.54 said "not a
  tree object", "Could not read" or "bad file". git confirms the object is missing before
  hushrun says so, so an object of another type stays git's own error. The advice now says a
  blob-less or tree-less partial clone.

## [0.14.0] - 2026-11-13

Build blocks ([ADR 0076](docs/adr/0076-compiled-crates-are-reused-between-worktrees.md)): a crate
the compiler already built from the same inputs is reused, in this worktree or another on the same
machine, through a rustc wrapper that `hushrun run` sets. New, and off until a person turns it on.

### Added

- Contract: **`hushrun build on|observe|off|status|clean`**. `on`, `observe` and `off` save the
  mode for this user: `observe` compiles everything, stores blocks and says what would have been
  reused, and `on` reuses. `status`, also `hushrun build` alone, shows the mode, the store's
  folder, its size and its blocks by age and by repository. `clean` empties the store and clears
  suspended keys. `--format json` gives each as an object.
- Contract: **`HUSHRUN_BUILD`** (`off`, `observe` or `on`) sets the mode for one command and leaves
  the saved one; **`HUSHRUN_BUILD_KEEP_DAYS`**, at least 1, how long an unused block is kept;
  **`HUSHRUN_BUILD_DIR`**, an absolute folder, the store instead of `<cache directory>/build`. A
  value that can't be used turns reuse off for the run, and `hushrun run` says so in one line.
  **`HUSHRUN_BUILD_SESSION`** is set by `hushrun run` for the wrapper, not for people.
- Contract: **`hushrun run` sets `RUSTC_WRAPPER`** for the command it runs, in both forms, when
  the mode is not `off`: to a link named `hushrun-rustc` that points at the hushrun binary. It
  doesn't when `RUSTC_WRAPPER` is set already, in CI, on Windows, for an isolated check, or with
  no cache directory. A `cargo` outside `hushrun run` is untouched, and cargo's configuration is
  never edited. With `tests: reuse`, the build made before the command and a test file's second
  run compile through it too, in the same session, and the run says once what its compiles came
  to.
- Contract: **`build.json`**, beside the credentials file, holds the mode, `keep_days` (15),
  `never_store` (package names), `env` (more variable names for the key), `min_free_gb` (10) and
  `programs`, written whole under a lock. A file `hushrun run` can't read means it reuses nothing
  and says why; `hushrun build status` exits 2.
- Contract: **`programs` in `build.json`** is `movable`, the default, or `tied`; any other value
  makes the file invalid. `movable`: on macOS a program that links with debug info gets a debug
  bundle, `<program>.dSYM` beside it in `target/`, and keeps no debug map of its own, so it can be
  reused in another checkout and its backtraces keep `file:line`. That costs a `dsymutil` run per
  program and about twice the bytes stored on a first build. `tied`: a program is compiled as
  asked and reused only in the target folder that built it. **`hushrun build status`** shows the
  setting, as `programs` in its text and in its JSON.
- Contract: **`SOURCE_DATE_EPOCH` is part of every compile's key**, since compilers and build tools
  take "now" from it when it is set. hushrun never sets it.
- Contract: **the `build` folder in the cache directory** is the store: `blocks/`, the hints and
  suspensions under `steps/`, `tmp/`, `trash/`, the runs' `sessions/`, the output folders the
  wrapper has written records in under `out-dirs/`, the wrapper's link under `bin/` and the
  sweep's `swept` stamp. One store serves every repository on the machine. In each output folder,
  `.hushrun/` holds the wrapper's records beside the outputs, `units/` among them, and goes with
  `cargo clean`.
- Contract: after its command, `hushrun run` writes one line of what the compiles came to:
  `build: 331 of 372 crates reused, 41 built, saving about 2m 40s`, `build: 41 crates built, none
  reused`, or in `observe`, `build: observing: 2 of 3 crates would have been reused, 1 differed
  from what a reuse would have given`. Then at most three lines for the crates it made cargo
  rebuild, such as `build: app is rebuilt: a file was added to migrations, which cargo doesn't
  watch` or `build: 4 more are rebuilt for changes cargo doesn't watch`; then at most five notes,
  such as a key suspended, and once `build: nothing was stored because the disk has less than 10
  GB free`.
- **`hushrun run` rebuilds a crate that changed in ways cargo can't see.** Before its command,
  with reuse on or in `observe`, it removes the outputs of a crate it has seen compiled in the
  target folders here when a file was added to a folder the crate reads, a file a known macro
  reads changed, a file appeared where a module could also have been, or a file's bytes changed
  under a date older than the last build. Cargo then builds it. A new migration for sqlx's
  `migrate!` used to leave the old library in place; now the run says `build: app is rebuilt: a
  file was added to migrations, which cargo doesn't watch` and the library has it. Nothing is
  asked of the person.
- Inside `hushrun run` with reuse on, debug info names workspace files from the workspace root,
  so a debugger shows source from there, and the first build in an output folder is not
  incremental. Rebuilds after an edit stay incremental.
- `hushrun run` deletes blocks unused for 15 days, at most once a day. There is no size limit.
  Nothing leaves the machine.
- Tested on macOS and on arm64 Linux in a container: 0 differences between a block and a fresh
  compile in 5,564 compiles on Linux. There, proc macros, build-script binaries and programs move
  between checkouts with none of the macOS steps, since ELF has no install name or debug map and
  the debug info linked into each output names workspace files from the workspace root. Where the
  file system can't clone, as on ext4, a reuse is a copy: three checkouts took 38,997 MB of disk
  with reuse on against 35,164 MB without, while a further checkout built in about 23 s against
  74 to 87 s. Not tested: x86-64, other file systems, other linkers, musl.

## [0.13.0] - 2026-11-12

Test by test ([ADR 0068](docs/adr/0068-test-files-observed.md) to
[ADR 0074](docs/adr/0074-test-files-on-the-dashboard-and-milestone-4s-loose-ends.md)): inside a
check that has to run, the test files that already passed on the files they read aren't run again.
It is off unless a check asks for it, with `tests: observe` (every test file runs, and hushrun says
what reuse would have done) or `tests: reuse`. Observed for pytest, Cargo (`cargo nextest`, `cargo
test`), `go test` and Vitest; audited as it goes; and explained, one test file at a time, by
`hushrun why`.

### Added

- Contract: **`checks.<name>.tests`** in `hushrun.yaml`: `off` (the default, as if absent),
  `observe` or `reuse`, or `{mode, ignore, always}`. Not part of the check's definition: turning it
  on keeps every key and every piece of evidence, and with it off nothing changes at all.
- Contract: **`observe`**: every test file runs as before; hushrun records what each read and how it
  ended, and says before its last line ``with `tests: reuse`, 12 of 340 test files would have run;
  328 already passed on the files they read``, or which changed file would have run them all. A
  test file that would have been reused and failed is said, and kept in the audit. Nothing changes
  COMMAND's outcome or exit code.
- Contract: **`reuse`**: before COMMAND, `hushrun: unit: 12 of 340 test files run; 328 already
  passed on the files they read, and 7 more that did run as a check`, or why every test file runs;
  the last line adds `; reusing 328 test files saved about 3m 05s`. A run that passed with reused
  test files is a pass, and the same files skip the whole check next time. COMMAND stays byte for
  byte as written.
- Contract: **audit runs**: 2% of the test files that could be reused, at least one, run anyway. One
  that fails runs once more: passing then, it may be flaky; failing again, the check's reuse is
  suspended for the repository until a person runs **`hushrun tests resume NAME`**, which a coding
  agent can't.
- Contract: **the adapters**, each keeping COMMAND as written: pytest through a plugin hushrun loads
  with `PYTHONPATH` and `PYTEST_ADDOPTS` (xdist included); Cargo through a target runner chained to
  one the environment sets, and the build's dep-info; `go test` through `-exec` added to `GOFLAGS`,
  `go list -deps -test` and Go's own test log, with Go's test cache off for the check; Vitest 4
  through one line in the repository's Vitest config,
  `plugins: [process.env.HUSHRUN_VITEST && import(process.env.HUSHRUN_VITEST).then((m) => m.default())]`,
  which `hushrun init` proposes under "Change by hand" and never writes. A test file whose reads an
  adapter can't follow (a process it started, a fork, native code, a `TestMain`, a worker thread, a
  plugin hushrun doesn't know, …) is `not observed` and always runs. Any other COMMAND gets the
  pytest adapter, which does nothing where pytest never starts, and says nothing of test files
  until pytest has reported them.
- Contract: **`hushrun why NAME UNIT [-- COMMAND]`**: what a run of the check would do with one test
  file, for the files on disk now, and why, in one sentence: `tests/test_cart.py runs: it read
  shop/pricing.py, which changed`, with the imports between them when the adapter saw them; or
  that it would be reused (and that an audit may still run it), was never seen run here, wasn't
  observed, is named by `tests.always`, failed last time, is suspended, or isn't a test file of the
  check. It says when the answer is as far as this machine knows, writes nothing, and has
  `--format json` (`hushrun.why/v1`).
- Contract: **`hushrun ready`** and the pre-push hook add, for a check with `tests: reuse` it would
  run, `unit: CI would run 12 of 340 test files; 328 already passed on the files they read` (with
  results on this machine, what a run here would), or that its reuse is suspended: for pytest and
  Vitest, whose plans read files, with one read-only batch lookup.
- Contract: **`units`** in a run's result, wherever the result goes, a server included:
  `{total, ran, reused}`, `ranAnyway` when nothing could be reused (`force`, `reports`,
  `suspended`, …), and `savedMs`, the time the reused test files took when they last ran.
  **`hushrun-results/v0`** gains `POST {base}/v0/runs/{key}` (a run with its test files' results,
  by key, never a name or a path), `POST {base}/v0/units/lookup` and `POST {base}/v0/units/reuse`.
  A server without them records the run alone, and nothing is reused, said once. A suspension that
  can't reach the server waits on this machine, and nothing is reused until it gets there.
- Contract: **`hushrun repository stats`** counts, beside what skips saved, the test files this
  machine's runs ran and reused and the time reuse saved (`testFiles` in JSON).
- Contract: **`HUSHRUN_UNITS`**, the directory where an adapter writes what it saw
  (`hushrun.units/v0`, `hushrun.unit-facts/v0`): what to deselect, pytest's `pythonFiles`, the
  reused binaries, Vitest's `testFiles`; per process, each test file's outcome, reads, listed
  directories, and the direct edges between files it saw.
- This machine's store of what test files read: one SQLite file per repository in the cache
  directory, `units/<id>.v1.sqlite`, holding each check's map, audit and edges, written in one
  transaction per run and forgotten 30 days after a run last wrote it. One that can't be read costs
  one full run and one line, and is made again. A cache step that keeps it between CI runs saves
  `<cache dir>/units/*.v1.sqlite`. SQLite is built into hushrun (`rusqlite`, bundled).
- The unit key's vectors, `testdata/digest/unit-keys.json`, and `tools/refdigest.py unit-keys`.
- **A machine with an empty cache reuses what a warm one would**
  ([ADR 0075](docs/adr/0075-what-other-machines-saw-test-files-read.md)): a CI runner or an agent's
  sandbox asks the server for what other machines saw its test files read, keys each test file by
  this machine's list and theirs, newest first, three at most, and reuses it when some list's key
  has a pass that counts here and none has a fail. What a run saw goes back to the server once it
  is recorded, in `observe` too, and not again while it is the same. Every file path in it is a
  keyed hash under a key the server never has, derived from the names of the check's sources.
  Lists are kept per system (Linux, macOS, Windows), and a check whose `counts_from` names `os`
  reads those systems'. A test file reused on another machine's list is kept in this machine's
  store as `shared` until it runs here, and `hushrun why` says `another machine saw it read …`.
  Never in local mode, for Cargo, or for a run that recorded nothing. Contract:
  **`hushrun-results/v0`** gains `PUT {base}/v0/units/hints/{sha256}` and `POST
  {base}/v0/units/hints/lookup`; a server without them changes nothing, said once,
  `hushrun: unit: acme doesn't keep what other machines saw its test files read yet, so this
  machine goes by what it saw itself`. One too large to send isn't sent, said once. A check whose
  `counts_from` names this machine's system among others reads this system's lists only, and a
  list borrowed from another system keys nothing once no rule reads it, and is never sent as this
  system's. With a backend that keeps none, `hushrun init` says under "Change by hand" the cache
  step a CI job needs to keep what its test files read between runs, for GitHub Actions and
  GitLab, and edits no CI file for it.

### Changed

- In CI where a later step reads a check's reports, no test file is reused, as no check is
  skipped; a summary of a run with reused test files leaves its coverage out.

## [0.12.0] - 2026-11-11

Results stay on this machine until someone shares them ([ADR 0067](docs/adr/0067-results-stay-on-this-machine-until-someone-shares-them.md)):
hushrun works with no account, and `ready` and the pre-push hook go by what passed here.

### Added

- Contract: **`hushrun init --local`** sets a repository up for this machine only: it wraps the
  checks, writes the agent skill and AGENTS.md, installs the hook and the package, and signs in to
  nothing, names no backend, gives CI's jobs no ID token and makes no machine key. `--dry-run`
  shows that plan. A plain `hushrun init` later signs in and adds what sharing needs, wrapping
  nothing twice.
- Contract: **`hushrun.ready/v2` has `results`**, `shared`, `local` or `off`, and
  **`hushrun.whoami/v1` has `signed_out`**, the backend a repository names that nobody here is
  signed in to. Both are optional.
- At a terminal with no login, `hushrun init` asks first whether to share results with CI and
  teammates, which signs in, or keep them on this machine. `--yes`, `--dry-run` and `--org` share,
  as before.
- `hushrun run` forgets this machine's results and skips 30 days after their run, sweeping its
  cache directory at most once a day.

### Changed

- Contract: **in CI, results never stay on the runner.** With no server named, results are off,
  and `hushrun run` says so in one line: a cached directory of unsigned results shared between
  jobs could be forged. A repository whose files name a backend is unaffected.
- **A repository's backend with no credential here keeps results on this machine.** With no
  login, no token and no ID token, outside CI, a run asks the server nothing, skips what passed
  here, and still says `sign in to share results with <org>: npx hushrun login` at a terminal.
- `hushrun ready` and the pre-push hook work with results on this machine: each check passed here,
  failed here or has no pass here yet, an agent's push waits for them, and a note says that CI
  still runs every check and what shares results with it.
- `hushrun repository stats` counts this machine's results where they stay here and no repository
  URL is set, instead of failing with `no repository URL`.
- The block `hushrun init` writes in AGENTS.md holds with or without shared results: hushrun skips
  a check "on this machine, and in CI once the repository shares its results", where it said "in
  CI". init replaces an older block where it is.
- **The skill is revision 2.** It says that a pass skips here, and in CI once the repository
  shares its results, has a section on results that stay on this machine, tells a repository in
  another language by its `hushrun.yaml` or by CI's `hushrun run` lines, and leaves setting up
  with no account to `hushrun guide`. `hushrun ready` notes a repository's copy of revision 1 as
  older, and `hushrun skill update` or `hushrun init` updates it, to commit.

### Fixed

- A coverage report whose counts don't fit together no longer wraps them, or stops a debug build:
  the statements of a Go coverprofile and a Cobertura report's branches stop at the largest count
  there is. A fuzz run in CI found it.

## [0.11.1] - 2026-11-10

### Fixed

- The skill's marketplace bundle has Cursor's manifest, `.cursor-plugin/plugin.json`, and its
  README gives the privacy policy and a support contact, which Kiro's registry asks for.
- A fix or feature under `recipes/` now counts toward the next release, since the binary embeds
  the skill and the guide, and the marketplace bundle is built from them.

## [0.11.0] - 2026-11-09

Coding agents learn what is out of date ([ADR 0065](docs/adr/0065-agents-learn-what-is-out-of-date.md)):
hushrun itself, and the copy of its skill they read.

### Added

- Contract: **`hushrun guide`**, and `hushrun.guide/v1` with `--format json`: what a coding agent
  needs to know about this hushrun beyond its skill, from the binary, then a newer release the
  daily check learned of and each copy of the skill: `current`, `older`, `newer`, `edited` or
  `absent`. It asks nobody, and changes nothing.
- Contract: **`hushrun skill update`**, which writes this hushrun's skill into the repository, as
  init does, or with `--global` into `~/.claude/skills/hushrun` and `~/.agents/skills/hushrun`. It
  leaves a copy edited by hand, or written by a newer hushrun, unless `--force`.
- Contract: **the skill's revision**, `metadata.hushrun-skill` in its frontmatter, which goes up
  only when its text changes.
- `hushrun ready` notes when the repository's skill is older than this hushrun's, or a newer
  hushrun wrote it, and `hushrun doctor` checks each copy.

### Changed

- Contract: **the newer-release notice reaches coding agents**, without a terminal, and in a
  sandbox that sets `CI` with an agent in it: `hushrun: hushrun <newest> is available, and this
  is <this>: when you report back, tell the person, …`. Once a day, as for people.
- The skill holds what every hushrun does the same way, and points to `hushrun guide` for the
  rest. Its frontmatter no longer says that init wrote it.
- `hushrun init` no longer takes a copy of the skill that a newer hushrun wrote back to its own.
- The `hushrun` npm package carries the skill, at `skills/hushrun/SKILL.md`, where tools that link
  skills from installed packages look.
- Each release writes the skill's bundle for marketplaces to github.com/hushrun/skills
  ([ADR 0066](docs/adr/0066-the-skill-goes-to-marketplaces-from-a-repository-the-release-writes.md)):
  skills.sh, Claude Code, Codex, GitHub Copilot, Gemini CLI and `gh skill` install from there.

## [0.10.1] - 2026-11-09

### Security

- Update gix to 0.90.0 for [GHSA-q54r-jf2p-rfr2](https://github.com/advisories/GHSA-q54r-jf2p-rfr2).
  hushrun only reads git objects and never reached the affected checkout, index, merge or
  tree-editing code.

## [0.10.0] - 2026-11-09

### Added

- Open-source the hushrun CLI under the MIT license.

## [0.9.0] - 2026-11-08

hushrun 0.9.0 has no stages ([ADR 0062](docs/adr/0062-no-stages.md)): a repository has one
pipeline, and nothing moves a change from one environment to the next. A breaking release, and
hushrun's server ships first. `hushrun run NAME -- COMMAND`, `ready`, the pre-push hook, `init`
and sign-in work as before.

### Removed

- Contract: **stages.** `--stage` on every command; `stages:` in hushrun.yaml, with `after`,
  `upstream`, `upstream_grace`, `ci.github.workflow` and `ci.gitlab.ref`; `<check>@<stage>`
  requirements; and checks of kind `deployment`. A check that ran against a stage's deployment
  now runs in the deploy step, or is attested before `mark passed`.
- Contract: **approvals.** `hushrun approve` and checks of kind `approval`. Approval events older
  releases wrote stay in the repository's ledger, and count for nothing.
- Contract: **the plan mode `wait`**, with upstream runs and the CI API calls that looked for
  them. A plan says `full`, `refresh`, `promote`, `current` or `blocked`.
- Contract: **copying between stages.** An artifact has one `location`; `artifact resolve`
  deploys the build the plan reuses, by digest, and copies nothing. `artifact copy` stays.
- **The per-stage CI-only lists**, an org's and a repository's. The repository's one switch,
  "CI reuses only CI's results", now also makes its deploys count only its CI's events. hushrun's
  server merged the lists into each repository's periods, so nothing became less strict.
- `adopt`'s two workflows (`deploy-staging.yml`, `deploy-production.yml`), and the `stage` input
  of the reusable workflow `hushrun-deploy.yml`.

### Changed

- Contract: **`deploy:` in hushrun.yaml** holds what a stage's own settings held: `branch`,
  `require`, `lease`, `dedupe`, `allow_force` and `on_repository_error`. Without `require`, a
  deploy requires every check with a `run`, and `run --all`, `ready`, `plan` and `status` read
  that one list. `counts_from` and a scope's `external` are refused in a file with `deploy:`,
  where they were refused in a file with stages.
- Contract: **an older hushrun.yaml keeps skipping.** `stages`, `checks.<name>.kind` and
  `artifacts.<name>.locations` are read past, and each command names them once, with their line:
  ``warning: hushrun.yaml:14:1: `stages` is ignored since hushrun 0.9.0, which has no stages:
  delete it; a stage's `branch`, `require` and `lease` go under `deploy` ``. `run`, `ready` and
  the hook go on as before, and such a file no longer loses its `backend:` or `repository_url`.
  `plan`, and `artifact resolve` when it plans, refuse it (exit 2) until those keys are gone: a
  deploy that ignored `stages:` would skip the gates its author wrote. `hushrun init` removes each
  check's `kind`, and names `stages` and `locations` for you to move.
- Contract: **`--stage` and `hushrun approve` stop and say so.** Both are hidden, run nothing and
  exit 2, with `hushrun 0.9 has no stages` or `hushrun 0.9 has no approvals`, until 0.10.
- Contract: **outputs that named a stage move to `/v2`**: `hushrun.run`, `hushrun.plan`,
  `hushrun.status`, `hushrun.ready`, `hushrun.policy.explain`, `hushrun.verify`,
  `hushrun.repository.stats`, `hushrun.artifact.resolve` and `hushrun.adopt`. The plan file is
  `hushrun.plan/v2`, so every job of a run stays on one release.
- Contract: **events name no stage.** A deployment is indexed at `v1/deployed/<scope>/_/`. The
  first 0.9 plan doesn't see a deployment 0.8 recorded at a stage, and deploys once more. The
  signers answer's `ci_only` is one list of periods; an older server's per-stage list reads as
  the union of its periods.
- **`hushrun run CHECK…`**, with no command after `--`, runs hushrun.yaml's checks, `--isolated`
  included, and records their evidence: the named ones, `--all`, or the plan's checks to run.
- **`init --pipeline` takes `--branch` and `--image`**, and writes one `deploy` block. **`adopt`
  takes `--branch` and `--image [ARTIFACT=]REPOSITORY`**, and writes one workflow,
  `.github/workflows/hushrun.yml`, a name that leaves a team's own `deploy.yml` alone. `guard
  --branch` defaults to `deploy.branch`.
- `plan` no longer asks GitHub or GitLab about runs: the caller workflow needs no `actions: read`,
  and `GITHUB_TOKEN` goes unread. `HUSHRUN_GITLAB_TOKEN` serves only `doctor`'s checks of the
  protected branch and of who may set pipeline variables.
- `status` shows one decision per scope; `repository ls`, `signers` and `stats`, `policy
  explain` and `verify` drop their stage column.
- **`repository gc` keeps the newest deployment of every segment the deployed index lists**, a
  stage's from 0.8 or `_`, and the events of its digest.
- A pass a machine or an agent signs keeps its signature and key id on hushrun's server, so a
  check's history shows who signed it after the machine is gone.
- The deploy docs moved from hushrun.com/docs/promotion to /docs/deploy, with redirects.

## [0.8.1] - 2026-11-08

### Changed

- Contract: **`hushrun run --stage` without `--isolated` runs only on the content its evidence
  is for.** It exits 2 before anything runs, and records nothing, when a scope's file at the
  revision (`HEAD`, or `--rev`) is changed, deleted or of another kind in the working tree, or when
  a `--digest` isn't the scope's digest here. Files the revision doesn't have are left alone, so a
  job's own files (credentials an action writes, say) don't count. `--worktree` records for the
  files as they are. A plan file is carried out only where each of its scopes still digests to the
  plan's digest. `hushrun run NAME --rev X -- COMMAND` keeps taking your word that the command
  tests X (ADR 0060).
- Contract: **in CI, results never send a person's saved login.** A personal `HUSHRUN_TOKEN` in CI
  signs only with the key the job names, `HUSHRUN_MACHINE_KEY` or `HUSHRUN_MACHINE_KEY_FILE`;
  without one the result isn't sent, and the run says what to set. The ID token is unchanged.
- Contract: **one CI detector decides everywhere.** It now also knows Jenkins (`JENKINS_URL` and
  `BUILD_ID`), Azure Pipelines (`TF_BUILD`), TeamCity, CodeBuild, Travis CI, Bitbucket Pipelines,
  Drone, AppVeyor and Semaphore, which earlier needed `CI=true`. `HUSHRUN_PROVIDER` now also decides
  whether a run is a fork's, which job asks and as whom.
- **`npm install` and `hushrun init` keep the pre-push hook's mode**, `--refuse` or `--warn`. Only
  `hushrun hook install` changes it. init leaves out a hook that `hushrun hook uninstall` removed
  or `hushrun.hook` turns off (ADR 0061).
- **`hushrun ready` and the pre-push hook register no machine.** The run they ask for does.
- When package.json and hushrun.yaml name different backends, hushrun says so once a command;
  package.json still decides.

### Fixed

- A failure here outranks an earlier pass that nothing recorded: `ready` and the hook ask for the
  check again, where they said "passed, not recorded" and let an agent push.
- `plan` keeps a queued upstream run pending until an event that counts at the stage names it, and
  numbers attempts by the events that count there. `mark passed` judges P-6's 60 s rule by the time
  it signs with, not the command's start. `on_repository_error: full` still blocks a run on the
  wrong branch.
- The deployed index is read past entries that don't count at the stage, so promotion's dedupe
  and GC see the deploy that does, and GC keeps the entry the planner reads. `mark deployed`
  completes a deploy whose index write failed instead of writing a second pair.
- A sign-in waits out a busy or unreachable host and ends when its code expires, `slow_down`
  included. `hushrun login` keeps the previous backend when the new org refuses access. init signs
  in again when the backend no longer takes the saved login, where it went on as a member.
- The credentials file is changed under a lock, the Sigstore trust root and `monitor --state` are
  written whole, and `monitor` keeps a remembered checkpoint it can't check instead of starting
  over.
- A Windows update that can't put `hushrun.exe` back says where the old one is. The newer-release
  notice tells an npm install to update the package.
- The reports search says it stopped short when a reader names `node_modules`, `.venv`, `venv`,
  `__pycache__` or `.git`.
- The log client never moves a command's newest checkpoint back, and checks answers that came
  before the log key in the order they came.

## [0.8.0] - 2026-11-06

### Added

- Contract: **a `# hushrun: leave` comment keeps `hushrun init` off a line of CI's files**, with
  the reason after it if you like: `# hushrun: leave, public-good Sigstore changes while the code
  doesn't`. Above a step, or at the end of its `run:` line, it leaves the step's commands; above a
  GitLab script item, that item's; and a comment line right above one command of a `run: |` block,
  that command. init lists each under what it leaves, with your reason, wraps and suggests none of
  them, and gives their job nothing for them. Every init after that leaves them too, where before
  init applied its whole plan or nothing. An older hushrun reads it as any comment.
- Contract: **a pull request from a fork skips what its repository's CI passed**, where the
  backend lets it: in GitHub Actions with no credential, which is what GitHub gives a fork's job,
  a lookup asks as the repository's CI, `?as=ci&repository=github.com/<GITHUB_REPOSITORY>`, with
  no token, on github.com only. hushrun's hosted backend answers it for a public repository of its
  open-source program, from what that repository's own CI recorded, so a pull request that changes
  one package skips the checks of every other. Such a run records nothing: it sends no `POST`, a
  skip's either, and ends with `hushrun: results aren't shared with acme: GitHub gives a pull
  request from a fork no ID token, so it records nothing`; a job of the repository itself without
  `id-token: write` is told to add it. A backend that refuses the lookup gets what it got before,
  and the checks run. Outside GitHub Actions, nothing changes: a laptop signs in.
- Contract: **`hushrun init --dry-run --format json`** (or `HUSHRUN_FORMAT=json`) prints init's plan
  as one JSON document, `hushrun.init-plan/v1`, in place of its text, for scripts, reviews and
  agents. It lists the scopes, package.json's scripts, each CI job that runs a check with each
  command init wraps, leaves or finds through hushrun already and the steps that read reports, the
  files init would write as unified diffs that `git apply` takes, and its notes. For each wrapped
  command and script, `ci` says what `hushrun run` will decide in that job once the job has a pass:
  `skips`, or `runs` with the reason, in the run's own words when they can be known before it runs,
  such as a job with several variants. The dry run still signs in to nothing, writes nothing,
  installs nothing and sends nothing, and the text of `hushrun init --dry-run` is as it was. Without
  `--dry-run`, `--format json` changes nothing.
- Contract: **`HUSHRUN_REPORTS_READ`**, a variable for a CI job that reads the reports its checks
  write: `true` makes every check of the job run on a pass, on any CI, since a skip writes no
  report. `false`, or unset, adds nothing. A value hushrun can't read is ignored, with a line. An
  older hushrun doesn't read it, and skips.
- Contract: **`checks.<name>.reports`** in `hushrun.yaml`: `ci: skip` says the repository's
  readers handle a skip, so CI skips the check on a pass as before, and `files` lists report files
  the check writes, up to 32 globs. Neither changes the check's key. A hushrun from before refuses
  a `hushrun.yaml` with it, as it does any key it doesn't know.
- Contract: **a run's result says why it ran although a pass would have skipped it**,
  `ranAnyway`: `variants`, `reusable`, `reports`, `rule`, `force`, `inside-run` or `cant-tell`,
  only when a pass of its key was there to skip on. With `--force`, and in a job whose variants or
  calls hushrun can't tell apart, a run now asks for that pass first, one lookup. The dashboard
  counts these runs, so you can see what could have skipped and why. A result without it reads
  as before, and a newer word reads as one more reason.
- **A run whose verdict isn't the one that decided it says it may be flaky**:
  `hushrun: unit failed in 12s (exit 1); it passed on this exact code before, so it may be flaky`,
  or `; it failed on this exact code before, so it may be flaky` after a pass. On GitHub the step
  summary says the same. Only a result that counts in the job decides: another job's pass says
  nothing of flakiness.
- **`hushrun doctor` names a merge queue's run**: in a `merge_group` run on GitHub, the pull
  request it tests and the branch it merges into. A queue's run of a pull request's tree skips on
  that pull request's pass in the same job, as before; the GitHub guide has a "Merge queues"
  section.
- Contract: **a run's result keeps the summary of its test and coverage reports**, `reports`:
  counts, and each report file's path and format, at most 4 KiB, never a test's name, a message or
  a file's contents. A skip's is the summary of the pass it stood in for. `hushrun ready --format
  json` gives a passed check's as `reports`. `filesComplete` says it names every report file the
  run wrote, as far as the job's readers read; a run that wrote none records just that. An older
  hushrun reads these results as before.
- Contract: **`HUSHRUN_VARIANT`, `HUSHRUN_WORKFLOW` and `HUSHRUN_INPUTS`**, set in a GitHub Actions
  job's own `env`, as `hushrun init` writes them: `${{ toJSON(matrix) }}` says which variant of a
  job with several runs, a called workflow's own path says which file its job is in, and
  `${{ toJSON(inputs) }}` which call it is. A run trusts each only when the workflow's file sets it
  to that very value. An older hushrun doesn't read them, and runs every variant as before.
- Contract: **a result's `variant`**, `{"key", "label"}`, beside `job`, for a run in a job that
  says which of its variants it is: the key tells the variant apart, and the label shows the
  matrix's values for people, never a call's inputs. In CI, the lookup asks the server for the
  newest result that counts in this job and variant (`?job=`, `&variant=`). A server from before
  ignores the query; hushrun then decides on the newest result as before, and skips less. An older
  hushrun reads these results as before.
- Contract: **a command of init's plan says the composite action it is in**, `action`, the action's
  file, when it isn't the job's own; its `line` is then that file's. A plan without one is read as
  before.
- Contract: **a script of a job in init's plan says its package**, `package`, its package.json from
  the root, when it is a workspace package's: the plan lists the packages' scripts each job starts,
  and package.json's scripts list theirs, each by its package.json, as `package` always said. A
  plan without one is read as before.
- **Each variant of a job skips on its own pass.** `hushrun init` writes
  `HUSHRUN_VARIANT: ${{ toJSON(matrix) }}` in a job with several variants, and wraps its lines and
  scripts, so that CI runs each variant until that variant passes on this code, for a matrix an
  expression builds too. A pass from a laptop or an agent still never skips a variant. On GitLab,
  each `parallel` instance and `parallel:matrix` variant counts its own passes, with nothing to
  add.
- **Reusable workflows skip in CI.** init reads a workflow of this repository that a running one
  calls with `uses: ./.github/workflows/<file>`, wraps its checks, writes `HUSHRUN_WORKFLOW` and,
  when it takes inputs, `HUSHRUN_INPUTS` in its jobs, and gives the calling job `id-token: write`.
  Each call then skips on its own pass, and the inputs show nowhere.
- **A line whose words CI fills in skips in CI.** init wraps `pytest ${{ matrix.args }}`,
  `${{ github.sha }}`, or `$PKGS` set in the job's `env`, when nothing in them may hold a secret,
  and each value has passes of its own. A line that sets variables first, `GOARCH=386 go test
  ./...`, goes through `env`, `hushrun run <name> -- env GOARCH=386 go test ./...`, in a bash step,
  so that each value of the variable has its own passes too. A secret, `github.token`, a variable
  set from either or that an earlier step writes from a command's output, or `$(…)`, leaves the
  line, and the plan says why. `hushrun ready` keeps such a check as `ci`, since only the run can
  tell its key.
- **A workspace package is a scope.** In a JavaScript workspace, whose packages
  `pnpm-workspace.yaml`, `package.json`'s `workspaces` (npm, Yarn and Bun) or `lerna.json` list,
  `hushrun init` reads each package's scripts and wraps them in its own package.json, with its
  scope: `"test": "hushrun run --scope acme-web -- vitest run"`. A package's scope holds its
  directory and those of the packages it depends on, by its dependencies, a `turbo.json` task that
  needs another package's, or a tsconfig's `references` and `extends`, so a change runs only the
  checks of the packages it reaches. The root's script that runs each package's, such as `pnpm -r
  test`, `turbo run test` or `npm test --workspaces`, stays as it is and skips package by package,
  and a CI job that runs it, or picks a package with `--filter`, gets the ID token it needs. With
  Yarn from 2 on, each wrapped package gets `hushrun` in its devDependencies, since Yarn gives a
  package's scripts only its own dependencies' programs. Turborepo 2 gives the scripts it runs
  only the variables turbo.json lists, so when CI runs a package's script through `turbo`, init
  adds `ACTIONS_ID_TOKEN_REQUEST_*`, `GITHUB_*` and `HUSHRUN_*` (GitLab's `GITLAB_CI` and `CI_*`)
  to turbo.json's `globalPassThroughEnv`, after any entries it has, keeping its comments; turbo
  passes them on without making them part of its cache keys. Where init can't read the graph, such
  as a package of the workspace named from `github:`, one scope holds the repository, and the plan
  says why. `hushrun ready` lists the packages' checks too, each run in its package's directory.
- **Checks in composite actions skip in CI.** init reads the composite actions in `.github/` that
  a job uses with `uses: ./…`, and those they use, wraps their checks in the action's file, once,
  and gives every job that runs them, a nightly's too, hushrun's setup, its ID token and which
  variant it is. Each job, and each variant, skips on its own pass. A line one of those jobs can't
  take, as when it gives the line a secret or init can't edit it, stays as it is for all, and the
  plan says where. `hushrun ready` reads the actions too.
- **`hushrun doctor`** warns of a job that sets one of those variables to anything else, since no
  pass skips it there.
- Contract: **GitHub outputs on every run**: `hushrun-result` (`pass`, `fail` or `skip`),
  `hushrun-skipped` (`true` or `false`), and with a summary `hushrun-tests`,
  `hushrun-tests-failed` and `hushrun-coverage-lines`. In a step that runs several checks, the last
  run's values win.
- **A run says what its test and coverage reports say**, and a skip what its pass's said:
  `hushrun: unit passed in 1m 21s: 1,204 tests, 14 skipped, 87.3% of lines covered; it won't run
  again on this code`, and `hushrun: unit skipped: this exact code passed in CI 3 hours ago (saves
  1m 21s): 1,204 tests, 14 skipped, 87.3% of lines covered`. hushrun reads JUnit XML and TRX, and
  LCOV, Cobertura, JaCoCo, Clover, OpenCover, Go's coverprofile, coverage.py's JSON, istanbul's
  summary and SimpleCov, telling each by its content, in the files the command line names,
  `reports.files`, the files the CI job's readers read, and the places tools write to by default,
  modified since the run started. No report file leaves the machine. On GitHub Actions a skip also
  writes a step summary with its pass's tests and coverage, and `hushrun ready` shows a passed
  check's summary after who recorded it.
- Contract: **`hushrun init` suggests the test scripts it could also wrap**, and applies none. In
  a job named for its tests, a line such as `./scripts/test.sh`, `bash scripts/ci/test.sh` or
  `./runtest` is listed under `Could also wrap`, with the line to use:
  `.github/workflows/ci.yml, job test: ./scripts/test.sh → hushrun run test -- ./scripts/test.sh`.
  A script can deploy or write reports, which a skip wouldn't do, so a person decides. The plan as
  JSON lists them in `suggestions`, each with its file, job, line, check, the line to use
  (`after`), and whether its job has hushrun (`setup`).
- **`hushrun init` knows more test runners in CI's files:** `python -m unittest`, Gradle's `build`,
  Maven's `install`, `sbt test`, `bundle exec rake` with no task, `ctest`, `meson test`,
  `dart test`, `flutter test` and `deno test`, and a Maven or Gradle task after a `clean`, such as
  `mvn clean install`. A build with another task after it, such as `./gradlew build publish`,
  stays as it is, since that task could publish. So does `ctest` when it only lists its tests or
  runs a dashboard. init also reads past a launcher's own options, as `uv run --no-sync pytest` and
  `npx --yes vitest run` have.
- **`hushrun init` wraps a `make`, `just` or `task` target by what its recipe runs.** A target
  such as `make test-ci` is a check when its recipe, its prerequisites or the targets it runs,
  three levels down, run a check init knows, such as `pytest` or `go test`, and nothing that
  changes something outside the machine, such as `docker push`, `git push` or `npm publish`.
  init names the check after the target. A target that runs a check and also does such a thing
  stays as it is, and init says what it does: `its recipe pushes an image (docker push)`. So does
  one that runs a check beside a part init can't read, with `its recipe can't be read`. A target
  whose recipe runs no check says nothing, as before. A target whose checks are all linters, such
  as one that runs `golangci-lint`, skips in CI beside a Codecov upload, as the linter itself does.

- **`hushrun init` wraps rustdoc and your own `cargo xtask` checks.** `cargo doc` and `cargo
  rustdoc` are the check `rustdoc`. `cargo xtask <task>` is a check named after its task when the
  task is `test`, `lint` or another task runner's name, or runs with `--check`, such as `cargo xtask
  codegen --check`; any other task can release or publish, so init lists it under `Could also wrap`
  with the line to use, and changes nothing for it.

### Changed

- **A pull request from a fork says why it shares no results**: `hushrun: results aren't shared
  with acme: GitHub gives a pull request from a fork no ID token, so its checks run, and record
  nothing`, where it told the contributor to sign in or give the job `id-token: write`, which a
  fork's job can't do. Its checks run, as before, unless its backend answers it without a token
  (above).
- **`turbo run`, `lerna run` and `nx run-many` at a workspace's root aren't one check any more**
  when they run packages' scripts init wraps: each package's script is wrapped instead, and the
  root's stays as it is, so a change runs only what it reaches. Where init wraps none of those
  scripts, the root's is wrapped as before.
- Contract: **a run's result hides the secrets hushrun can tell in its command.** In the result's
  `command`, a word is `[redacted]` when it is the value of a variable whose name holds `TOKEN`,
  `SECRET`, `PASSWORD`, `PASSWD`, `PASS`, `KEY`, `CREDENTIAL`, `AUTH`, `PRIVATE` or `CERT`, in any
  case, and that value has 8 bytes or more. So is a word shaped like a token: `ghp_…` and GitHub's
  others, `glpat-…`, `xoxb-…` and Slack's others, `AKIA…`, `sk-…`, or a PEM block. In a word with an
  `=`, only what follows it is redacted: `DEPLOY_TOKEN=[redacted]`. The run's key still comes from
  the command as given, so what skips doesn't change: only what the dashboard shows does. A secret
  that no variable names and no shape shows still goes as written, so keep secrets out of commands.
- **Two CI jobs that run one check both skip on a re-run.** Each finds its own pass, which the
  other's no longer hides.
- In a job with several variants, a run that can't skip says what the job lacks:
  `hushrun: test running: job test of .github/workflows/ci.yml has several variants, and its
  HUSHRUN_VARIANT isn't ${{ toJSON(matrix) }}, so no pass skips it`, in place of the advice to name
  each variant. A name per variant still works, and with both, the variable decides. A pass that
  doesn't count says where it came from: another variant of this job, outside CI, or another job.
- **`hushrun ready`** says `CI runs each variant until that variant passes on this code` for a
  check in a job that says which variant runs, and what to set otherwise; it and **`hushrun doctor`**
  read the workflows a running one calls, as init does.
- init's last line says that each variant of a job with several skips only on its own pass, and the
  plan as JSON says `variantIdentity: env` for a job that sets `HUSHRUN_VARIANT`, and `named` for
  GitLab's instances. A command in a workflow file that doesn't read as YAML stays as it is, saying
  why.
- A result the server refuses as invalid (400 `invalid`) ends its run's line with `; not
  recorded: <what the server said>`, as the other refusals do, and the exit code is the command's.
- **In CI, a check runs when a later step of its job reads its reports**, and says why:
  `hushrun: unit running: a later step reads its reports (codecov/codecov-action), and a skip
  writes none`. On GitHub Actions, hushrun reads the workflow file it runs in and finds, in the
  job, a known reader (Codecov, Coveralls, test reporters, SonarSource, SARIF uploads and others),
  an artifact upload of a report, an action whose input names a report file, a command that reads
  reports such as `coverage xml` or `cargo llvm-cov report`, or a local composite action with one.
  A step that runs only on failure doesn't count, and a linter still skips beside readers of
  coverage and test results only. The check records its pass as before, and laptops and agents
  still skip it.
- **`hushrun init` wraps CI's lines that write reports**, such as `pytest --cov` or
  `go test -coverprofile=c.out`, which it used to leave: a laptop or an agent skips them on a pass,
  and CI runs them every time when a later step of their job reads the reports. init says which,
  `CI runs test every time: a later step reads its reports (codecov/codecov-action). Laptops and
  agents skip it on a pass.`, and what Codecov's own file means for them: the uploads it waits for
  (`after_n_builds`), and the flags that would need `carryforward: true` for CI to skip. On GitLab,
  where nothing reads `.gitlab-ci.yml` at run time, init writes `HUSHRUN_REPORTS_READ: "true"` into
  the jobs it changes whose artifacts keep reports, a `dotenv` report aside, since it passes
  variables to later jobs, and says to add it by hand where a job's variables come through `<<` or
  an anchor. A package.json script that writes reports, run in a CircleCI, Azure Pipelines,
  Buildkite, Jenkins or AppVeyor file that reads them, stays as it is, since a run there can't see
  the step.
- **`hushrun ready`** says `ci` for a check CI runs every time for its reports, with why, unless it
  failed here; **`hushrun doctor`** lists them in a new check, `reports`, as `ok`.
- **A check whose pass wrote nothing a later step reads skips in CI after its first pass in the
  job.** In a job with two test checks and an upload of one's coverage, the other skips once it
  passed there. It needs a step that reads only the paths it names: Codecov's actions look for
  coverage of their own besides `files`, so a check beside them runs unless the step sets
  `disable_search: true`. The pass must be this job's, recorded by this version of hushrun, with
  the workflow in the check's scope.
- init's notes for a Codecov upload say how to let CI skip its check: `reports.ci: skip` for it in
  `hushrun.yaml`, and `if: steps.<id>.outputs.hushrun-skipped != 'true'` on the upload, when its
  flag carries forward and `after_n_builds` doesn't count it. init never writes it.
- **`hushrun init` steps aside where a remote build cache already reuses results.** Turborepo, Nx,
  Gradle, Bazel and Pants with a remote cache set up keep their own results across machines, so
  init leaves what runs through them as it is, CI's lines and package.json's scripts alike, and
  says why: `Turborepo reuses its own results across machines (remote cache), so init leaves it to
  Turborepo`. It tells a remote cache by `TURBO_TOKEN` or `TURBO_TEAM` in CI's files or
  `remoteCache` in `turbo.json`; Nx Cloud in `nx.json` or `NX_CLOUD_ACCESS_TOKEN`; a remote
  `buildCache` in Gradle's settings, or the Develocity plugin, with caching on; `--remote_cache`,
  `--remote_executor` or `--bes_backend` in `.bazelrc`; and `remote_cache_read` in `pants.toml`.
  Without one, nothing changes. The plan as JSON says `ciWhy: stepped-aside` for each, a left
  script included. A repository can still wrap such a line by hand.
- `hushrun init` leaves a Maven phase whose tests are turned off, such as
  `mvn verify -DskipTests`, as it is: it builds, and tests nothing.

- **`hushrun ready` and the hook judge a job behind a changes filter as any job.** A job whose
  `if:` reads only other jobs' outputs and results, such as `if: needs.changes.outputs.api ==
  'true'`, runs when its area changed, so its checks are listed as `missing` or `passed` where they
  used to be `ci`, `its job has a condition`. A check with no pass yet is listed even on a push that
  doesn't change its area, such as right after hushrun is set up, and the hook asks an agent to run
  it once. Any other condition stays with CI, and a called workflow now takes the condition of the
  job that calls it.
- **A cargo line carries the flags CI sets for it.** When a job's, a step's or the workflow's `env`
  sets `RUSTFLAGS` or `RUSTDOCFLAGS`, init wraps the line with them, `hushrun run rustdoc -- env
  'RUSTDOCFLAGS=-D warnings' cargo doc --no-deps`, so they are part of what a pass is for: rustdoc
  without `-D warnings` passes on a broken link, and such a pass must never skip CI's run. A line
  init can't carry them into stays as it is, and the plan says why, such as on Windows or in a
  GitLab job. Lines already through hushrun are left as they are.

### Fixed

- **A package.json script in a repository whose CI's lines init gives scopes** now names its
  scope, `--scope all`, which holds the whole repository. It ran under the one scope of the
  project CI's lines were in, and could skip on a change elsewhere.
- `hushrun init` reads `npm test --prefix=<dir>` and `-w <package>` after the script's name as
  another package's script, as npm does, not the root's.
- **A line that sets a variable with a quoted value**, such as `RUSTFLAGS="-D warnings" cargo test`,
  was wrapped with the variable after `--`, where hushrun would have started it as a program, so
  the step failed. It goes through `env` now, keeping its quotes.
- `hushrun init` reads more of the flags that write a report a later step may read: pytest-cov's
  `--cov`, `--cov=src` and `--cov-report=xml`; RSpec's JUnit formatter (`--format
  RspecJunitFormatter`, `--require rspec_junit_formatter`); .NET's coverage collectors and coverlet
  (`--collect:"XPlat Code Coverage"`, `/p:CollectCoverage=true`); and flags about reports, such as
  `--make-reports` and `--reporter=junit`. A flag that turns a report off, such as `--no-coverage`
  or `--coverage=false`, and a reporter that only prints, such as `--reporter=dot`, no longer count.
- `hushrun init` reads `make -C build test`, `make -j 4 test` and `make -f ci.mk lint` as the
  checks they are: an option's value no longer hides the target.
- **`hushrun init` splits a repository whose project builds with a crate of another Cargo
  workspace.** A crate that inherits from its workspace (`edition.workspace = true`, `serde = {
  workspace = true }`) used to keep the whole repository in one scope, `<crate>/Cargo.toml inherits
  from a workspace`. Now the project's scope gets the workspace's `Cargo.toml` and the crates the
  crate inherits by path, but not their dev-dependencies, which it never builds. A project that is
  itself a member of a workspace now holds all of the workspace, whose lockfile it builds with.
- **`hushrun init` and `hushrun ready` read a folded `run: >` block as YAML gives it to the shell**:
  a command folded over lines is one command, wrapped once, in front of its first line, and a folded
  `hushrun run` is read as through hushrun already, where init used to propose a second one inside
  it. A comment after a block, indented no further than its key, is no longer read as part of it.

## [0.7.0] - 2026-11-03

### Added

- `hushrun repository usage` shows the free checks of an open source repository, which are in none
  of its other numbers, so a repository whose checks are all free no longer looks as if nothing was
  recorded: `free       github.com/acme/oss: 1,204 recorded for free, outside the plan`. Outside a
  repository, the line has the org's total. It appears only when the number is above zero, and
  `none of them` stays on the `repository` line, because it's still true. With `--format json`,
  `usage.free` lists each repository's free checks, which is additive to
  `hushrun.repository.usage/v1`. A server from before the field doesn't send it, and then the text
  and the JSON are what they were.

### Changed

- Contract: **the plan mode `skip` is now `current`**: the stage already runs this code, so there
  is nothing to deploy. `skip` read like the skip of a check that already passed, which `hushrun run`
  still records as `skip`. The `mode` output, `HUSHRUN_MODE`, `hushrun.plan/v1` and `hushrun status`
  say `current`. `--plan` and `HUSHRUN_PLAN_JSON` still read a plan that says `skip`, from 0.6.0 or
  earlier. The reusable workflow and the recipes deploy on `promote`, `refresh` or `full`, which
  don't change, so they need no edit. **A script of your own that matches `skip` must match
  `current`.**
- `hushrun plan` no longer names the scope `default`, which read as "by default", when it is the
  plan's only one: its text starts `promote: …` instead of `default promote: …`. On GitHub Actions
  its step summary starts with what the run does, such as `**Nothing to deploy.** This stage already
  runs this code.`, then a `| Mode | Reason |` table, and its annotation's title is
  `hushrun plan: production` instead of `hushrun plan: default on production`. A plan with named
  scopes, or several, is as it was.
- A plan's reason says what to do next. `wait`: the stage plans again by itself when the upstream
  finishes. `current`: to deploy it again, re-run it or start it by hand. A failed upstream: push a
  fix, or force a full run (`--force-full`). The wrong branch: the branch to run it from. A missing
  approval: `needs approval of release`, with the command a member runs,
  `hushrun approve release --stage production`, or the dashboard. A missing deployment check, such as
  `e2e@staging`: only `staging` records it, after it deploys this code, so re-run `staging`. Exit
  codes and annotations don't change: `blocked` still fails the job, with exit code 3.
- `hushrun init`'s plan says what it does with the repository: `adds github.com/acme/shop to your
  org's dashboard, unless it is there already`, and `hushrun.yaml` gets `repository
  github.com/acme/shop, its URL on hushrun, and the key that verifies hushrun's log`.
- The skill and the `AGENTS.md` block that `hushrun init` writes tell coding agents never to run
  `hushrun approve`, which refuses CI, `HUSHRUN_AGENT` and agent tokens but not an agent using a
  person's sign-in; to ask which organization when init lists several, then run
  `npx hushrun init --yes --org <slug>`; to force a run with the script's name and exact command,
  such as `npx hushrun run --force test -- vitest run`, so that it counts; to leave a check this
  machine can't run to the person, who can push or install the hook with `--warn`; and to report
  which checks hushrun skipped and which `hushrun ready` left to CI. Run `hushrun init` again to
  update them.

## [0.6.0] - 2026-11-02

### Added

- `counts_from` in `hushrun.yaml` says what a check needs of the machine a run happens on: `os`,
  `arch`, `go`, `rust`, `node`, `xcode` and `env`, at the top level, in a scope or for a check, the
  nearest winning whole, and `anywhere` for no rule. A run that doesn't meet it keeps its exit code
  and records nothing, so nothing skips on it, and costs no quota. It says so before a long run and
  in its last line: `hushrun: go-test passed in 6s; it won't count: needs go 1.25, this is go1.24.3`.
  One that does ends `hushrun: go-test passed in 6s on linux, go1.25.14; it counts`. A pass from a
  machine that met it skips on any machine, and skipping measures nothing. Without a rule, nothing
  is measured and a run prints what it did. A run measures what `PATH` finds, so a command that picks
  its own toolchain doesn't count: `cargo +nightly`, a tool given by its path, or `PATH` set in the
  command. What a machine says is its own word: this stops mistakes, not people. See
  [Where a check counts](https://hushrun.com/docs/where-a-check-counts).
  **A `hushrun.yaml` with `counts_from` fails to parse before this release, as other new keys did:
  hushrun 0.5.0 runs every check without skipping and records nothing, and its `hushrun ready` exits
  2. So does a check with no `kind`. Update every machine and CI job that reads the file first.**
- `hushrun init` writes `counts_from: {os: macos}` for an Apple project, and shows it in its plan: at
  the top of `hushrun.yaml` for a repository of one scope, in the scope for a project of several.
  Only when `xcodebuild` or `swift` goes through hushrun in a job with one `macos-*` runner, and
  every other check there is one of those or `swiftlint`, which earns no rule alone.
  Never for a Node job on `macos-latest`, a check that also runs on Linux or Windows, a `runs-on`
  holding an expression, a job with `uses:`, a local action off a Mac, GitLab, a file with stages, or
  a repository already set up, and it never changes a `counts_from` a file has, `anywhere` included.
  When nothing else writes `hushrun.yaml`, it writes one for the rule, with `version` and
  `repository`. A project with a `Package.swift` or only an `.xcodeproj` keeps a monorepo in one
  scope, so it gets no rule unless `hushrun.yaml` declares its scopes first.
- `hushrun init` reads `xcodebuild` as iOS projects write it: its action anywhere among its options,
  `test-without-building`, a `|` into `xcpretty` or `xcbeautify` that writes no report, and, in any
  language, a command over several lines that end in `\`. `-resultBundlePath`, `-enableCodeCoverage`
  and `--xunit-output` stay as they are, like any report a later step may read, and so does
  `fastlane scan`, which writes reports to `fastlane/test_output`, and says so.
- When `hushrun init` can wrap none of the checks it found in CI's files, it lists each with its
  reason, instead of saying it knows none.
- `hushrun ready --strict` exits 0 only when at least one check is known and every check passed.
  Plain `ready` doesn't change: it is true when nothing is `missing`.
- `hushrun ready` notes a rule in `checks.<name>` that nothing runs, to catch a typo:
  `hushrun.yaml has a rule for go-tset, and nothing runs it`.
- `HUSHRUN_AGENT`: a sandbox now needs one variable instead of three. One string holds the backend,
  the agent token and its key, on one line that a shell and a secrets form take as it is. `hushrun
  token create` shows it at a terminal, as the first line of stderr, and the dashboard's Agents page
  shows it. **It needs this release or later:** `hushrun init` pins `^0.5.0`, which never reaches
  0.6, so a repository set up on 0.5 moves with `npm install --save-dev hushrun@latest`, and an older
  hushrun ignores the variable and shares nothing.
- The string overrides a bare `CI=true`, which is what sandboxes set. GitHub Actions, GitLab CI,
  Buildkite, CircleCI and `HUSHRUN_PROVIDER` beat it, so a job a secret reaches stays CI. Its backend
  counts as named by the environment, so a repository with no `backend:` still shares results, and
  its token goes there and to no other server. CI outside GitHub keeps `HUSHRUN_TOKEN` and
  `HUSHRUN_MACHINE_KEY`, and sandboxes set up with them keep working.
- With `HUSHRUN_AGENT` set, `hushrun whoami` and `hushrun doctor` say it named the backend, is the
  credential and holds the key, and `doctor` tries the key. It wins over `HUSHRUN_TOKEN`,
  `HUSHRUN_MACHINE_KEY`, `HUSHRUN_MACHINE_KEY_FILE` and a different `HUSHRUN_BACKEND`, and says so in
  one line. A string hushrun can't read says what's wrong, without printing any of it, and the check
  still runs.
- `hushrun approve`, `hushrun login`, `hushrun token` and the pre-push hook treat `HUSHRUN_AGENT` as
  an agent, even a string they can't read, and even beside `HUSHRUN_INVOKED_BY=human:…`. No login
  speaks for it, so `hushrun init` stops and says so, and with a string that can't be read nothing
  is recorded. An isolated run never passes it into a container.
- A `HUSHRUN_AGENT` string in any other `HUSHRUN_*` variable, in quotes or without its prefix, is
  dropped with a line. One on a command line stops the command with exit 2, and one in a URL or in
  `hushrun.yaml` is refused. hushrun never sends or prints one. Naming the thing is fine: this looks
  for a real string, not for the words `hushrun_agent_`.
- A rule's `env` in `counts_from` can't name `HUSHRUN_AGENT`, `HUSHRUN_TOKEN` or
  `HUSHRUN_MACHINE_KEY`, whose values are secrets it would compare to.

### Changed

- Contract: `hushrun.ready/v1` has `recordedBy` on each check: who recorded a `passed` check's result,
  as the server says.
- Contract: a run result has an optional `environment`, on every result from now on: the `platform`,
  and the `tools` a rule made hushrun measure.
- Contract: `checks.<name>.kind` in `hushrun.yaml` is optional, `source` by default, with the same
  definition digest.
- `hushrun ready`'s `ci` now means nothing here changes it, and CI or another machine has to run it.
  `hushrun ready` and the pre-push hook start no tool, for any repository, and they no longer start
  Docker or Podman to see if it is there: they look for it. They read a rule's `os`, `arch` and `env`,
  and a check with a tool in its rule stays `missing` until a run says otherwise. A run that doesn't
  count, pass or fail, leaves its reason, and `ready` then says `ci`: `a run here didn't count: needs
  go 1.25, this is go1.24.3`. That stands for this code on this machine while no result is recorded
  for it, so a machine fixed later costs one more run. A recorded failure outranks all of it: the
  check stays `missing`, and when a run here wouldn't count, `ready` gives no command and says what
  clears it.
- Contract: `--format json` of `hushrun token create` gains `hushrun_agent`, how scripts get the
  string. Stdout without it stays the token alone.
- Contract: **`hushrun token create` prints the agent's key on stderr only when stderr is a terminal,
  outside CI, and the token there only when stdout is a terminal too.** A piped stderr is often a log,
  and a job's always is. A script that read the key from stderr must use `--format json`, which gives
  the token, the key and the string; a token made without seeing its key is no use, and stderr says
  to revoke it.
- Contract: `named_by` in `hushrun.whoami/v1` and `hushrun.repository.usage/v1` can be `HUSHRUN_AGENT`.
- Contract: a new environment variable, `HUSHRUN_AGENT`. `hushrun doctor` has a new check, `agent`,
  when an agent is set.
- Contract: a command line that holds a `HUSHRUN_AGENT` string exits 2, and a run with one in its
  command doesn't run it.
- Contract: a run result has an optional `job`, the CI job that ran it and the system it ran on,
  such as `test@linux/amd64`.
- A CI pass counts in its own job only: one of the same name on the same system. On GitHub Actions
  the name is the job's id, whichever workflow file holds it, and on GitLab CI its `CI_JOB_NAME`. So
  a `staging.yml` and a `production.yml` with one job id on one system keep sharing a pass, even if
  they install different tool versions, and a `test` job on macOS no longer reuses a `test` pass from
  Linux. A pass from a laptop or an agent still skips them. When two jobs run one check, the newest
  result can hide a job's own pass, and both run. A CI pass from before this release runs once more.
- A reusable workflow's jobs no longer skip in CI: hushrun can't tell how many variants they have.

### Fixed

- `git push` no longer starts a `node_modules/.bin/hushrun` that git tracks: the hook's lines then use
  the `hushrun` on `PATH`. **A clone keeps the lines it has until `hushrun hook install`, which a
  package.json's `prepare` runs at each install. Elsewhere, run it once.**
- A pass no longer skips a run it can't stand in for. The run key holds no environment, so in a
  matrix job the first variant to pass skipped the rest, and a check that fails on Node 25 printed
  `skipped` and exited 0 because it passed on Node 16. In a job with several variants, or one
  hushrun can't read, `hushrun run` now runs the check every time, records it, and says why in one
  line. A name that differs per variant, such as `hushrun run test-${{ strategy.job-index }} --`,
  keeps skipping. On GitLab CI, a job with `parallel` runs every time. Outside CI nothing changes.
  **If your repository gets hushrun from npm, update it: your lockfile pins 0.5.0, which keeps
  skipping wrongly until it moves.**
- `hushrun init` keeps wrapping a package.json script that a job with several variants runs: CI runs
  each variant and records it, and laptops and agents skip.
- `hushrun ready` says `ci` for such a check, unless it failed on this code, which stays `missing`,
  and no longer says CI skips what another CI job passed. It follows a job through the scripts it
  starts, as `hushrun doctor` does. `doctor` has a `variants` check that says CI runs such a check
  every time and how to name each variant.
- A reusable workflow's job no longer skips when a plain job of the caller has its id. A call to
  another repository can't be read, so that case still reads as the plain job.
- `hushrun init`'s last line said CI skips any check wherever it passed, even when nothing went
  through hushrun. It now says what a job skips, and only when something does.

## [0.5.0] - 2026-11-02

### Added

- `hushrun init` asks which organization a repository is for when you belong to several, instead of
  taking the one you signed in to last. Enter takes the one named like the repository's owner, else
  the last one. `--org <slug>` says it. With `--yes` or without a terminal, init takes the org named
  like the owner, or exits 2 and lists your organizations. Exit code 2 is new here for `init --yes`.
  A repository that already names its organization keeps it, and nothing asks.
- `hushrun init --org <slug>` moves a repository that records to another of your organizations: its
  backend, its URL and log key, and connecting it there. The old organization keeps what it recorded.

### Changed

- Contract: the credentials file's login has an optional `machine_org`.

### Fixed

- A machine is registered in every organization it writes to. It used to register in one only, so
  results for a person's other organizations weren't recorded (`machine_unknown`).
- In a Bun repository, CI now skips tests that already passed. `hushrun init` left `bun test` in CI
  as it was and printed `workflows none run these checks`, so CI ran every test on every push. It
  now wraps `bun test`, with or without a `test` script, and any command at the root that a wrapped
  script runs word for word. Such a command takes the script's name, so that a pass of `bun run test`
  skips it in CI. In a repository already set up, run `hushrun init` again; it changes nothing else
  in CI's files.
- `hushrun ready` and the pre-push hook no longer say CI will skip a check that CI runs outside
  hushrun: they name the command and the job, and say what to do.
- `hushrun init` says which command goes through hushrun in a Bun repository: `bun test` is Bun's
  own runner, which never reads package.json, so it can't skip.
- A package.json script whose tool was never installed, such as a `lint` with no ESLint in the
  repository, no longer looks like a failure. `hushrun init` says the tool isn't installed and
  shows the skip with the next script. `hushrun ready` leaves the check with CI, so the pre-push
  hook no longer refuses a push for a command that can't pass here. Running the script still
  exits 127.

## [0.4.1] - 2026-11-01

### Changed

- The npm packages are published through npm's trusted publishing, with no token (ADR 0039). npm
  ends publishing with tokens in January 2027. Nothing changes for anyone installing them.

## [0.4.0] - 2026-11-01

### Added

- **Any language** (ADR 0037). Contract changes first:
  - **`hushrun.yaml`: `backend`** (C-3, C-11) names where a repository's checks share results, for
    a repository with no package.json, with exactly the token rules of package.json's. `whoami` and
    `repository usage` give `named_by: "hushrun.yaml"`.
  - **`hushrun.yaml`: `scopes.<name>.external`** (C-4) declares what a scope's checks build against
    outside the repository: a git checkout's top, relative to the root, with `include` and
    `exclude`. It doesn't go with stages (C-8).
  - **The run key** (C-9) and **`hushrun.run-result/v0`** (C-10) hold `external`, only when a scope
    declares it: every key that exists stays as it is.
  - **`hushrun-results/v0`** (C-12): a lookup may ask `?as=ci&repository=<id>`, what that
    repository's CI would find, which `hushrun ready` does. A server may ignore it.
  - **`hushrun init` finds checks in CI's own files**, GitHub's workflows and GitLab's pipeline, and
    wraps them in place, with what the job needs: hushrun's install and an ID token. One table
    recognizes Rust, Go, Python, Java, Kotlin, Ruby, PHP, .NET, Elixir, Swift, Terraform, and `make`,
    `just` and `task` targets. What can't skip safely stays, and the plan says why.
  - **A repository of projects gets a scope each** in `hushrun.yaml`: the root's files, without its
    prose, CI's files, and what the project's manifests, links and `../` paths name; what they name
    outside the repository becomes `external`. A workspace, or a manifest init can't read, keeps one
    scope, and the plan says why. A path built at run time can't be seen, and the plan says that too.

### Changed

- **`hushrun ready` and the pre-push hook read CI's files too**, so a repository in any language has
  checks, and look each run up by its scope, its directory and its `external` inputs: a repository
  of several scopes gets real states, and the hook can refuse a push there.
- **`hushrun ready` leaves more with CI**, so that doing what it says always ends: a job with
  services or a container, one that needs a secret, a condition, another operating system, a key CI
  fills in, and everything when the repository's CI reuses only CI's results. A workflow CI wouldn't
  start for the push says nothing.
- **`hushrun init` without package.json** names the backend in `hushrun.yaml`, and says that each
  clone needs `hushrun hook install`.

### Fixed

- **A `git gc` running in the background no longer reads as a missing object.** `git commit` can
  leave one running, and for the moment it moved objects into a pack, a check run or `hushrun ready`
  could fail with `E_MISSING_OBJECTS` on an object that was there. A read gix can't do now goes to
  git, and only what git can't read either fails (D-9).
- **On Linux, an edit that kept a file's size in the second it was committed could go unseen.** The
  worktree's digest came from a copy of git's index, and the copy's newer date told git to trust
  the file's size and time. `hushrun run` could then skip a check on code that had changed, and
  `hushrun ready --worktree` could say a repository was ready when it wasn't. The copy now keeps
  the index's date, so git reads such a file's bytes (D-10). macOS was not affected.

## [0.3.0] - 2026-11-01

### Added

- **Agents find out before they push** (ADR 0036). Contract changes first:
  - **Exit code 10**, from `hushrun ready` and the pre-push hook: a check that can run here hasn't
    passed on this code.
  - **`hushrun.ready/v1`**, the output of `hushrun ready --format json`.
  - **`hushrun ready`** says what CI would still run on this exact code, and the commands that run
    it here first, from `hushrun.yaml`'s stages and package.json's `hushrun run` scripts. What can't
    change from here stays with CI and doesn't count against the code, so doing what it says ends.
  - **`hushrun hook install`** adds a pre-push hook that refuses a coding agent's push until then,
    and warns a person; `--refuse` and `--warn` make it everyone or no one. It runs no checks, and
    only a known gap stops a push: a crash, a timeout or a server that doesn't answer never does.
    `hushrun hook uninstall` takes it out.
  - **`hushrun init`** writes a skill for Claude Code, Codex, OpenCode and Cursor, a block in
    `AGENTS.md`, the hook, and a script in `package.json` that puts the hook in every clone
    (`prepare`, or `postinstall` for Yarn from 2 on). A repository set up before gets them by
    running init again.

### Changed

- **npm: the platform packages are scoped**, `@hushrun/cli-<os>-<cpu>` instead of
  `hushrun-<os>-<cpu>`: npm's spam check refused a new unscoped `hushrun-win32-arm64`. `hushrun`
  keeps its name, so `npx hushrun` and devDependencies are unchanged. 0.2.0, the first version on
  npm, has these names.
- **npm and GitHub say what hushrun does:** the package's description and keywords, and links from
  both READMEs to the docs, the guides and the comparisons.

## [0.2.0] - 2026-10-29

### Changed

- **CI installs the newest hushrun release by default** (ADR 0035), and pinning one is the
  opt-in; it was the other way round. A new release reaches every pipeline that pins none at its
  next run: fixes without an edit, and a bad release as fast. Contract changes first:
  - The setup action's `version` is optional, `latest` by default: it installs the newest release,
    from that release's tag, and says which in a new output, `version`. `sha256` needs a pinned
    `version`.
  - The reusable workflow's `version` is optional too. Its plan job installs the caller's
    version, else the newest release, and outputs it; every later job of the run installs the
    same one.
  - `install-hushrun.sh` installs the newest release without `HUSHRUN_VERSION`, or with
    `latest`, and takes `HUSHRUN_INSTALLER_GITHUB_BASE_URL` for GitHub's address. A release its
    copy doesn't list is checked against the `.sha256` published with it, read again over TLS on
    every run, instead of refused; over plain HTTP it is still refused. `HUSHRUN_SHA256` and
    `HUSHRUN_DOWNLOAD_URL` need `HUSHRUN_VERSION`.
  - The newest release's image is also `ghcr.io/hushrun/hushrun:latest`. Publishing an older
    release again never moves it, and a pre-release never gets it.
  - `hushrun adopt` writes no `version:`, only a comment that shows how to pin one, and
    `--hushrun-version` pins. In `hushrun.adopt/v1`, `version` is null unless pinned.
  - The GitLab recipe runs `ghcr.io/hushrun/hushrun:latest`, and its plan job passes the
    release it ran to later jobs as `HUSHRUN_VERSION`, in its dotenv report. The GitHub recipes
    pin no version.

### Added

- **`hushrun update`, and a notice when a newer release is out** (ADR 0035). Contract changes
  first:
  - `hushrun update` replaces a hushrun that the shell or PowerShell installer installed, when
    the installer's receipt names it, with the newest release: the archive for this platform,
    checked against the release's `.sha256`, unpacked with the system's `tar`, and put in place
    with a rename (on Windows, the running binary moves aside as `hushrun.exe.old` first); the
    receipt then says the new version. It exits 0 when it updated or nothing is newer; 2 for an
    install it doesn't manage, such as npm's, CI's or one built from source, with how to update
    that one; and 1 when it can't tell the newest release or the download fails its check,
    leaving hushrun as it was (C-20).
  - At a terminal, at most once a day, hushrun says ``hushrun <version> is available: run
    `hushrun update` `` on stderr after a command. It asks GitHub in the background while the
    command runs, at most once a day, and waits at most 200 ms after it; it never asks or says
    anything in CI, with `--format` other than text, or with `-q`. `HUSHRUN_NO_UPDATE_CHECK`
    turns it off. It keeps `update-check.json` in hushrun's cache directory (C-21).
  - `HUSHRUN_INSTALLER_GITHUB_BASE_URL`, the installers' own variable, points both at a mirror,
    or at a test's server.

## [0.1.0] - 2026-10-29

### Changed

- **Results from people and agents are always signed, and every agent token comes with its key**
  (ADR 0028 amendment 1). hushrun cloud took a person's or an agent's result without
  `Hushrun-Signature` for one release; nothing was deployed with that, so it now refuses one. And
  a fleet's sandboxes no longer register a machine each: an agent has the one key its token came
  with. Contract changes first:
  - `hushrun token create --agent NAME` always makes the agent's key, a P-256 key, and sends its
    public half with the request that makes the token: `machine: {"key", "proof"}`, the proof the
    key's signature over `hushrun-agent-machine/v1\n<org>\n<agent>\n<key id>\n` (C-12). The
    server registers it as the token's one machine, `agent:NAME`. hushrun prints the token on
    stdout, and the key once on stderr, after the variables to set, as `HUSHRUN_MACHINE_KEY`;
    `hushrun.token/v1` always has `machine_key` (`pem`, `public_key`, `keyid`) and the server's
    `machine`. `--with-key` is gone, and `hushrun init` suggests
    `hushrun token create --agent gitlab-ci --expires 365d`.
  - `hushrun run` with a personal or an agent token signs every result (C-18). An agent signs only
    with the key the environment names, `HUSHRUN_MACHINE_KEY` or `HUSHRUN_MACHINE_KEY_FILE`, never
    a key file a person's sign-in left on the machine, and never registers a machine
    (`POST {base}/v0/machines`). Without a key, hushrun doesn't send the result; with a server's
    401 `machine_required` or `machine_unknown`, it isn't recorded either. Either way the run ends
    with `hushrun: <NAME> passed in <time>; not recorded:` and what to do:
    ``this machine isn't registered: run `hushrun login` `` with a person's token,
    ``set `HUSHRUN_MACHINE_KEY` to the key `hushrun token create --agent` printed`` with an agent
    token (C-14). The command still runs, and hushrun keeps its exit code.
  - A person's machine registration the server refuses, such as 409 `machine_limit`, leaves the
    result unrecorded with the server's message; before, the result went unsigned.
  - `hushrun login` ends with the server's message, and exit 1, when the server won't register
    the machine: 409 `machine_limit` (20 live machines in the org; the message names the
    dashboard's machines page) or 409 `machine_revoked` (the machine was revoked for good), to
    which hushrun adds that removing the key file makes this machine a new key (C-13).
  - hushrun cloud revokes a person's machine unused for 90 days; `hushrun login` on it brings it
    back (C-18).
  - `hushrun whoami` shows, for an agent token, the key the environment names, the one its results
    are signed with, or `machine   none: set HUSHRUN_MACHINE_KEY …` when there is none (C-17).

- **The product is now hushrun** (it was promote, whose domain belongs to someone else). Nothing
  was published under the old name, so none of this keeps the old names working. Contract changes
  first:
  - The binary and the crates (`hushrun`, `hushrun-*`), and the npm package `hushrun` with platform
    packages `hushrun-<os>-<cpu>`: `npx hushrun init`.
  - `hushrun.yaml` (was `promote.yaml`), the `HUSHRUN_*` variables (were `PROMOTE_*`) and the
    package.json key `"hushrun": {"backend": …}`.
  - The hosted backend is `https://api.hushrun.com`, and the
    dashboard `https://app.hushrun.com`.
  - On the wire: the `Hushrun-Signature` and `X-Hushrun-*` headers, the token prefixes `hra_`, `hru_`
    and `hrl_`, the event producer `"tool": "hushrun"`, the `hushrun.*/v1` schema ids, the
    `application/vnd.hushrun.*` media types and every signing label. The source digest's label is
    `hushrun-source-v1`, so every source digest and run key differs from before.
  - `hushrun adopt` writes `uses: hushrun/hushrun/action/setup`, and the image is
    `ghcr.io/hushrun/hushrun`.
  - The plan mode `promote` keeps its name: it says what a stage does with the digest.
- **hushrun is closed source** (ADR 0034): free to use under `LICENSE.md`, a proprietary
  license, instead of Apache-2.0. Nothing was released under Apache-2.0. Contract changes first:
  - Releases, the setup action and the reusable workflow stay at `github.com/hushrun/hushrun`,
    now a public repository without source: installers, `npx hushrun`, `uses:` lines, GitLab's
    `install-hushrun.sh` and the image keep their URLs.
  - Each release archive holds the binary, a README, `LICENSE.md` and `THIRD-PARTY-NOTICES.md`,
    which lists the open-source crates the binary is built with and their license texts.
  - The npm packages say `"license": "SEE LICENSE IN LICENSE.md"`, carry both files, and are
    published without provenance. The image's `org.opencontainers.image.licenses` is
    `LicenseRef-hushrun`, and it holds both files in `/usr/share/licenses/hushrun/`.
  - No crate is published to crates.io.

### Added

- **When the org's plan records no more checks, nothing fails** (ADR 0032). hushrun cloud's
  plans include a number of recorded checks per period; past it, its server answers a new
  `check` event, or a `pass` or `fail` result, with 402 `quota_exceeded`, and takes everything
  else. Contract changes first:
  - A 402 whose `error.code` is `quota_exceeded` is a new ledger error, `Quota`, with the
    server's message and, when the answer has them, `upgrade_url`, `plan`, `used`, `limit` and
    `period_end` (L-3, L-10). It isn't retried. Any other 402 is still `Invalid`.
  - `run --stage` and `attest` don't record a check event refused so: they say once per command
    `warning: check results aren't recorded: <the server's message>; upgrade: <upgrade_url>` (a
    warning annotation on GitHub Actions), record the rest, and keep their exit codes, `run
    --stage` 0 when its checks passed and 8 when one failed, `attest` 0 (L-5). `hushrun.run/v1`
    gives such a check `event`, `custody` and `environment` null and a `detail` ending in `; not recorded`;
    `attest` prints `not recorded check: <name>` and leaves it out of `hushrun.attest/v1`'s
    `events`. Every other failure exits 6, as before.
  - `hushrun run NAME -- COMMAND` keeps COMMAND's exit code when its record is refused so, and
    ends with `hushrun: <NAME> passed in <time>; not recorded: <the server's message>; upgrade:
    <upgrade_url>`, or `failed in <time> (exit <code>)` (C-14).
  - New command `hushrun repository usage`: the org's plan, this period's recorded checks against
    what the plan includes and its limit, the overage, this repository's share and the dashboard,
    from `GET {base}/v0/usage` (C-12, C-19) on the backend `hushrun run` records to, with the
    credential it sends there. Results on this machine are metered nowhere, and a server that
    answers 404 or 405 doesn't report usage; it says so and exits 0, and exits 6 when the server
    can't be reached, refuses the credential or answers anything else. JSON: new schema
    `docs/schemas/repository-usage.v1.schema.json`.
  - New command `hushrun repository stats [--since 30d] [--local]`, for sharing volume without
    telemetry (L-14): events by kind, distinct digests and check events by stage, from one
    listing of the repository's events and no event read; with `--local`, this machine's `hushrun
    run` results by verdict, by check, the distinct run keys and the time skips saved, sending
    nothing. JSON: new schema `docs/schemas/repository-stats.v1.schema.json`.

### Changed

- **Approvals count only from people** (ADR 0031 amendment 3). An approval check took an
  approval from any signer but the CI, so an agent token with its machine key (`hushrun token
  create --agent NAME --with-key`) could approve a deploy. P-3 now counts only approvals a
  member's machine signed (`user:<email>`, the browser key the dashboard registers included), at
  every stage, CI-only or not; everything else an agent signs counts as before. Contract changes
  first:
  - `plan`, `run` and `status` don't count an `approval` event signed by an agent's machine
    (`agent:<name>`): the requirement stays `missing` until a person approves, and hushrun cloud's
    approvals page agrees.
  - `hushrun approve` exits 2 and records nothing, and with `--out` writes nothing, when it would
    approve as an agent: with an agent token in `HUSHRUN_TOKEN`, before it reads or signs anything
    (`HUSHRUN_TOKEN is an agent token, and approvals count only from people: …`), and when the
    server names its signing key, a key file or `HUSHRUN_MACHINE_KEY`, an agent's machine (`key
    sha256:… signs as agent:<name>, and approvals count only from people, never from an agent:
    …`).
  - `hushrun verify`'s `notCountingAt` (`hushrun.verify/v1`) names an approval's own stage when no
    person signed it, the CI's included, and the text says `doesn't count at <stage>: approvals
    count only from people`.
  - `hushrun policy explain` says `approvals from people only, on members' machines` at a CI-only
    stage, where it said they came from members' machines and agents.

- **Membership is trust** (ADR 0031). `hushrun.yaml` no longer says who may sign. An event counts
  when a registered machine (C-18) of a current member of the repository's org, or of one of its
  agent tokens whose scope covers the repository, signed it, or the repository's own CI, keylessly,
  with a certificate for the repository's numeric id the server knows (T-15). Signers are
  `ci`, `user:<email>` or `agent:<name>`; a machine claims custody `isolated` at most, and only
  `ci` claims `ci`. Logging out, removing a member, revoking an agent token or a machine stops
  what it signs from counting; signatures timestamped before that keep counting. Contract
  changes first:
  - New ledger request (L-13): `GET {repository_url}/signers` answers `{"signers":
    <hushrun.signers/v1>, "statement": <signed note>}`, the CI identities and every machine with
    its owner and revocation time, and the log key's signed note over the document's hash.
    hushrun checks it against `hushrun.yaml`'s `transparency_log.key`, and refuses an answer that
    doesn't verify (exit 6) or names another repository (exit 2); in CI, a server whose CI is
    another repository id exits 2.
  - `transparency_log` is a top-level key of `hushrun.yaml` (T-9), read with the rest of the file.
    The witnesses the server submits to are the server's (`GET {base}`'s `log.witnesses`);
    `hushrun.yaml`'s witnesses are what readers require, and `doctor` compares the two (T-13).
  - A stage can be CI-only (T-16): its checks, artifacts and own and upstream lifecycle events
    count only from the CI. Approvals count from any member's machine, never from the CI. The
    rule is set on the server, by the org's admins, for the org or one repository (ADR 0031
    amendment 1), and the signers answer carries it (`ci_only`, L-13): `accept` in
    `hushrun.yaml` is an unknown key. [ADR 0031 amendment 2] The answer carries each stage's
    whole history, `ci_only: [{"stage", "periods": [{"from", "until"?}]}]`, the org's and the
    repository's periods merged: a non-CI event doesn't count at a stage when its trusted time
    falls in any of its periods, or, without a trusted time, while the stage is CI-only now. So
    one timestamped before the rule began keeps counting, and one made during an earlier period
    doesn't count again when the rule is lifted and set again. `verify` says where an event
    doesn't count (`notCountingAt`), at stages CI-only now or before.
  - `hushrun policy explain --stage T` asks the server's signers answer whether `T` is CI-only,
    checked against the pinned log key as `plan` and `verify` check it, or reads a saved one with
    `--signers FILE`: it says "CI only since …" with the earlier periods, and each requirement
    counts from the CI only, or from members' machines, agents and the CI. Without a URL, or
    when the server doesn't answer, it says in one line that CI-only stages weren't checked and
    exits 0. JSON (new schema `docs/schemas/policy-explain.v1.schema.json`): `ciOnly` is
    `{"checked": true, "from": "server" | "file", "source", "statementChecked", "now", "since",
    "periods"}` or `{"checked": false, "reason"}`, and a requirement's `accepts` is `people`,
    `ci` or `signers`.
  - New commands: `hushrun repository signers [--out FILE]` prints or saves the server's signed
    answer, and `hushrun verify --signers FILE` verifies against a saved one, offline. `verify`'s
    JSON gives each result's `signer` and its `signature` (`kind` `machine` or `identity`);
    `approve --format json` gives `signer` and `signedWith`; `plan --explain-json` records the
    signers answer it used.
  - GC statements are signed by a machine the answer marks `gc`: an org admin's or owner's (L-9).
  - `npx hushrun init` writes `hushrun.yaml` with `repository`, `repository_url` and the
    server's log key, and nothing else: no identities, no ruleset, no consent screen, no `glab`.
    It ends with "Commit and push". `init --pipeline` writes a starter `hushrun.yaml` whose
    says nothing about CI-only stages, and no keys; `--keys-dir` is gone. `adopt` writes the
    workflows with `signing: sigstore` and no trust.
  - `hushrun.yaml` is the evaluated revision's (T-5) for the repository's URL too: in CI without
    `HUSHRUN_REPOSITORY_URL` or a base, the URL it names gets the job's ID token, never a bearer
    token (T-4). Nothing reads the default branch.
- **init asks to join the repository's org for someone who isn't in it.** When `hushrun.backend`
  names an org the person isn't a member of (a fresh sign-in approved for another org, or a saved
  login the org refuses), init reads their request to join (results-v0 §3,
  `GET {base}/v0/access-requests`): one waiting, filed on the approval page or by an earlier run,
  is reported, not filed again; otherwise init asks `Ask the admins of <org> to let <email> in?
  [Y/n]` (yes with `--yes`; without a terminal it files nothing and says how) and files it with the
  repository's id. It says the request was sent, or is still waiting, and where an admin approves
  it (`<dashboard>/<org>/-/members`), writes nothing the org would refuse, as before, and ends with
  "Once an admin of <org> approves your request, run npx hushrun init again". Someone invited
  is told to accept the invitation; a request declined lately, and a backend without requests to
  join, fall back to asking an admin for an invitation.
- **A sign-in approved for no organization no longer says the server doesn't register machines.**
  It says the machine isn't registered yet, since a machine is registered in an org; `hushrun run`
  registers it on its first write to one (`POST {base}/v0/machines`).

- **A first-time user's `npx hushrun init` ends with the repository added, in one run.** The
  approval page now lets someone without an org join or create one while approving, so the
  sign-in comes back with an org and init carries on. A sign-in approved for no org (a server
  from before that page) no longer says `named no org: run hushrun login …/o/<org>`: it says to
  create or join an organization at the dashboard's `/new` (the sign-in's verification URL
  without `/device`), then run init again; `hushrun login` says the same. A repository whose
  `hushrun.backend` is an org the person isn't in, signed in to an org of their own, says so and
  to ask an admin of that org for an invitation, and init sets up the files without the refusals
  of connecting the repository and asking for its ledger.
- **`no repository URL` says when hushrun.yaml isn't committed yet.** hushrun reads `hushrun.yaml`
  as committed, so right after `hushrun init` a command such as `hushrun repository ls` found no
  `repository_url`; when the working tree's `hushrun.yaml` names one, the message says to commit it
  or pass `--config hushrun.yaml`.

- **The settings people type say "repository", not "ledger"** (ADR 0029, ADR 0030).
  - hushrun.yaml's `ledger:` is `repository_url:` (`repository:` already holds the repository's
    id), `--ledger` is `--repository-url`, `adopt --ledger-base` is `--repository-base`, and
    `witness serve --ledger-url` is `--log-url`.
  - `HUSHRUN_LEDGER` is `HUSHRUN_REPOSITORY_URL`, matching the flag and key; `HUSHRUN_LEDGER_BASE`,
    `HUSHRUN_LEDGER_TOKEN` and `HUSHRUN_LEDGER_TOKEN_COMMAND` are `HUSHRUN_REPOSITORY_BASE`,
    `HUSHRUN_REPOSITORY_TOKEN` and `HUSHRUN_REPOSITORY_TOKEN_COMMAND`. Token commands get the URL
    as `HUSHRUN_REPOSITORY_URL`.
  - The reusable workflow takes `repository-url` and `repository-base`, from the GitHub variables
    `HUSHRUN_REPOSITORY_URL` and `HUSHRUN_REPOSITORY_BASE`.
  - `ledger_log:` is `transparency_log:`, and a stage's `on_ledger_error` is
    `on_repository_error`.
  - `hushrun ledger ls | show | gc | monitor` is `hushrun repository …`, and its JSON
    outputs are `hushrun.repository.ls/v1`, `.show/v1`, `.gc/v1` and
    `.monitor/v1` (schemas `repository-*.v1.schema.json`; the monitor's state file is
    `hushrun.repository.monitor.state/v1`). `doctor`'s checks `ledger`, `ledger protocol`,
    `ledger url`, `ledger log` and `ledger witnesses` are `server`, `server protocol`,
    `repository url`, `transparency log` and `witnesses`. Messages say "server" or "repository
    URL" where they said "ledger".
  - Nothing was released with the old names, so none of them is kept as an alias: the old keys,
    flags and subcommand are unknown, and the old variables are ignored.
- **What hushrun prints and writes cites nothing users can't open.** `--help`, messages, and the
  files `adopt` and `init --pipeline` write drop spec rules, ADRs, milestones and repository paths
  such as "(T-5)" or `docs/guides/github.md`; a guide is named by its page on hushrun.com/docs.
  So do the recipes people copy (`recipes/`) and the reusable workflow's input descriptions.

### Removed

- **Witnesses** (ADR 0033). Nothing was released with them. Contract changes first:
  - `transparency_log` names `origin` and `key` only: `witnesses`, `quorum`, `map_quorum` and
    `max_age` are unknown keys (exit 2), and the `hushrun.v1` schema matches.
  - `hushrun witness` (`init`, `serve`, `--verify-map`, `--log-url`) is an unknown subcommand;
    `hushrun.witness/v1`, `hushrun.witness.state/v1` and `hushrun.witness.evidence/v1` are gone.
  - Commands read no cosignatures and no longer warn that `hushrun.yaml` names no witnesses, and
    they don't check a listing's proof: they check what L-11 says (receipts, signed listings,
    one history), as they did without witnesses. The client no longer reads `GET {base}`'s
    `log.witnesses` or asks `log/leaves` for `size=`.
  - `hushrun repository monitor` drops `witnesses` and `unwitnessed_checkpoint` from
    `hushrun.repository.monitor/v1`, and no longer exits 6 when witnesses fall behind; it still
    checks every map leaf (`map_mismatch`). `doctor` drops its `witnesses` and `server witnesses`
    checks.
  - Gone with them: `hushrun-tlog`'s `cosignature`, `witness` and `replica` (and the compact
    range's `push` and `nodes` and the map builder's live keys, which only the replica read), the
    testkit's witnesses and its leaves that don't hash to the checkpoint, the cosignatures in
    `tools/reftlog.py` and `testdata/tlog/vectors.json`, and the witness guide. ADRs 0020 and 0021
    are superseded in part; the map, listing proofs and the monitor's map checks stay (L-12).
- **Trust in `hushrun.yaml`, and everything that maintained it** (ADR 0031). Nothing was
  released with it. `trust:` is an unknown key, and with it principals, `accept` maps,
  `min_custody`, `locations`, `constraints`, `max_attempts`, `audit` (P-17), `protected_paths`
  (P-16), validity windows and retired keys with their inventories, and `gc` principals. Gone
  too: `--trust`, `--trust-from-tree`, `HUSHRUN_TRUST` and `HUSHRUN_TRUST_REF` (ignored), the
  default-branch fetch (T-14), `hushrun trust`, `hushrun org` and `org.yaml`, `doctor --org`,
  `adopt --org` and `--repository-id`, `doctor --compiled`, `repository inventory`, init's
  GitLab identities, ruleset and Sigstore consent, events' `trustDigest` and `trustRevision`,
  plans' `protectedDigest` and audits (`reason: audit`, `audited`), `status`'s broken
  constraints, and the schemas `trust.v1`, `org.v1`, `org-plan.v1`, `org-apply.v2`,
  `doctor-org.v1` and `repository-inventory.v1`.
- **The fallback to signed trust, and the migration from it** (ADR 0026 amendment 2). Nothing
  was released with a root or signed trust. Removed: hushrun.yaml's `ledger_root` (now
  an unknown key), `adopt --ledger-root`, init's move of signed trust into hushrun.yaml,
  `--trust` with a repository URL (exit 2) and `--trust` naming a URL, `doctor`'s `trust
  migration`, `signed trust` and `trust root` checks, `repository gc`'s root-key signer, the
  monitor's root attribution and its `root_rewritten` finding, and the `root.v1` and
  `signed-trust.v1` schemas. The hidden `trust root`, `trust sign`, `repository put-root` and
  `repository put-trust` stubs are gone too: they are unknown subcommands.
  The client's configuration object API (`get_config`, `put_config`, `create_config`, and
  `GET`/`PUT {base}/config/{name}`) goes with them: it held only roots, signed trust and
  inventories, and hushrun cloud no longer serves it.

### Fixed

- **A timeout stops the whole check** (§10.4). At a check's `timeout`, `hushrun run` killed only
  the shell its `run` goes through, and what that shell had started went on running past the
  timeout, holding the job's output open; with dash, Debian's and Ubuntu's `sh` (GitHub's Linux
  runners among them), that was the command itself. hushrun now kills every process under the
  check, on Linux and macOS, and the check fails as before. The check stays in hushrun's process
  group, so a terminal's Ctrl-C and prompts reach it as they did.
- **A bad environment variable never stops a command** (§10.1, C-14). clap read
  `HUSHRUN_CONFIG`, `HUSHRUN_FORMAT`, `HUSHRUN_NO_CI_OUTPUT`, `HUSHRUN_GIT_READER` and `plan`'s
  `HUSHRUN_FORCE_FULL` by their flags' rules, so an empty value, or a boolean written `1` or
  `yes`, made a command exit 2 before anything ran, any command for the first four: a CI job's
  `HUSHRUN_NO_CI_OUTPUT: ${{ vars.X }}` with `X` unset or `1` stopped `hushrun run` from running
  its check. hushrun now reads its variables itself, once the command line is parsed. Contract
  changes first:
  - An empty variable is unset. A boolean is `true` or `false`, `1` or `0`, `yes` or `no`, `on`
    or `off`, in any case. Any other value is ignored with one line on stderr, such as `hushrun:
    HUSHRUN_FORMAT is "xml", not text, json, env or dotenv, so it's ignored` (`-q` silences it),
    and the command goes on with the default. A flag is as strict as before: `--format xml`
    exits 2.
  - The same holds for `HUSHRUN_PROVIDER` (one hushrun doesn't know leaves the provider to
    detection) and `HUSHRUN_RUN_ATTEMPT` or `GITHUB_RUN_ATTEMPT` (one that isn't a positive whole
    number leaves the attempt unknown), which made every command but `hushrun run` without a
    stage exit 2; and for `HUSHRUN_LOG`, which, empty, hid every warning.
  - `--config-ref` wins over `HUSHRUN_CONFIG`, as a flag does, where the two together exited 2.
  - A variable that isn't UTF-8, whatever its name, is ignored: `hushrun run` panicked on one
    after its command ran (exit 101), instead of exiting with the command's code.
- **A script's name names its check** (C-9). Without NAME, `hushrun run -- COMMAND` took the
  package.json script's name (`npm_lifecycle_event`) only when it already was a valid name, so
  `test:unit`, `format:check` or `Lint` silently named their checks after the program, such as
  `vitest`, while `hushrun init` says each check's name is its script's. Contract change: a
  script's name is made a name as a program's is (ASCII lowercase, what comes before its first
  letter dropped, each run of other characters one `-`, 63 characters at most), so `test:unit`
  names `test-unit` and `format:check` names `format-check`. The run keys of such scripts' checks
  change with their names: their first run after the upgrade runs. `npx` still names nothing,
  and a script that leaves no name, such as `123`, still leaves it to the program.
- **The GitLab setup `hushrun init --pipeline` prints works** (L-10, T-12). It says to store an
  agent token and its machine key as the project's variables, but in CI hushrun sent
  `HUSHRUN_TOKEN` to no repository URL that only `hushrun.yaml` named, and signed with the machine
  key only with `HUSHRUN_SIGNING=machine`. Contract changes first:
  - In CI too, an agent token (`hra_…`) in `HUSHRUN_TOKEN` goes to the repository's URL when it is
    on hushrun's host (`HUSHRUN_HOST`, by default `https://api.hushrun.com`), whoever names
    the URL, as it already did outside CI: the server there takes it for its org only. A GitHub
    Actions job's ID token still comes first, and no other token, such as a `HUSHRUN_TOKEN` that
    isn't an agent's, follows a URL that only `hushrun.yaml` names.
  - Without `HUSHRUN_SIGNING` or a key file, only a GitHub Actions job with an ID token signs
    keylessly by default, as the repository's CI. Otherwise a machine key signs
    (`HUSHRUN_MACHINE_KEY`, `HUSHRUN_MACHINE_KEY_FILE` or the one beside the credentials file),
    in CI too, such as an agent's in a GitLab pipeline, whose events count as `agent:<name>`'s.
    In CI only a key the environment names counts: never one a person's sign-in left on a
    runner.
    `SIGSTORE_ID_TOKEN` signs keylessly without a machine key, or with `HUSHRUN_SIGNING=sigstore`.
    A CI job with no signer is told how to get one.
  - init's GitLab steps make the token for a year (`hushrun token create --agent gitlab-ci
    --with-key --expires 365d`; a token lasts 30 days by default), store it as `HUSHRUN_TOKEN`
    and the key as `HUSHRUN_MACHINE_KEY_FILE`, a protected File variable, since GitLab can't mask
    a key, keep `HUSHRUN_GITLAB_TOKEN` (`read_api`) for pipelines' liveness, and say that a
    GitLab project can't use CI-only stages, since its pipeline signs as an agent. The steps
    name no spec rules, and are numbered without the gap GitHub's had.
  - The recipe, `recipes/gitlab/.gitlab-ci.yml`, and the GitLab guide take that one setup:
    `HUSHRUN_REPOSITORY_URL`, `HUSHRUN_REPOSITORY_TOKEN` and the per-stage keys mapped to
    `HUSHRUN_SIGNING_KEY_FILE` are gone from them.
  - `doctor` checks the signer of a job with `HUSHRUN_MACHINE_KEY` or
    `HUSHRUN_MACHINE_KEY_FILE`, and a job that can't sign keylessly is no longer warned on every
    command that the server doesn't know the repository's id.

### Added

- **init's plan names the repository's ledger before it exists** (C-12, C-15, ADR 0026 item 19).
  Contract change first: `POST {base}/v0/ledgers` takes `dry_run`, which makes nothing and
  answers `"dry_run": true` and `"exists"`, and `default_branch`, the repository's default
  branch, which every answer echoes. Once signed in, init asks with `dry_run`, and the plan says
  `finds <id>'s ledger, <name>: <page>`, `makes <id>'s ledger, <name>, for promoting its builds:
  <URL>`, or the backend's refusal; applying sends the default branch with the request.
- **Machines registered at sign-in** (C-18, ADR 0028). Contract changes first:
  - New environment variables: `HUSHRUN_MACHINE_KEY`, the machine key's PEM, for sandboxes that
    keep no files, and `HUSHRUN_MACHINE_KEY_FILE`, another path for it. `HUSHRUN_SIGNING`
    takes `machine` (T-12).
  - The device flow (C-13) sends `"machine": {"key", "name"}` with `POST {origin}/cli/login` and
    a `proof` with `POST {origin}/cli/login/token`, the key's signature over
    `hushrun-machine/v1\n<device_code>\n<keyid>\n`. The credentials file keeps the registered
    key id as `machine`, and login says `Registered this machine, <name> (<key id>), for its
    writes to <origin>.` A server that answers no machine signs people in as before.
  - An optional request of `hushrun-results/v0`: `POST {base}/v0/machines` `{"key", "name",
    "proof"}`, the proof over the hex SHA-256 of the token, for a login from before this release
    and for an agent token, once per token, remembered in the cache directory.
  - A result recorded with a personal or agent token carries `Hushrun-Signature: <keyid>
    <base64>`, over `hushrun-result/v1\n<key>\n<hex SHA-256 of the body>\n`. A server without
    machines gets unsigned results, and servers accept unsigned ones for this release only.
  - `hushrun.whoami/v1` gains `machine`, the key id and where the key is; `hushrun.token/v1`
    gains `machine_key` (`pem`, `public_key`, `keyid`) from `create --with-key`.
  - The key is ECDSA P-256, made the first time the machine signs in, at `machine-key.pem` beside
    the credentials file (0600, written through a rename). hushrun refuses one inside the
    repository it runs in.
- **A person's machine signs with its own key** (T-12, ADR 0028 item 5): outside CI, without
  `HUSHRUN_SIGNING` or a key file, events and approvals are signed with the key this machine's
  sign-in registered, so nobody's email goes to Sigstore's public log. Outside CI, a ledger on the
  origin you signed in to gets that login's token, and an agent token goes to ledgers on hushrun's
  host (L-10). The server writes such an event only when a registered machine of the token's
  owner signed it, and it counts while the machine does (T-15).
- **`hushrun token create --with-key`** (C-17, C-18): also makes the agent's machine key,
  registers it with the new token as `agent:<name>`, and shows it once: on stderr, to set as
  `HUSHRUN_MACHINE_KEY`, with its public key, or as `machine_key` in JSON. Every sandbox of the
  agent signs as one machine, which counts while the token does.
- **`hushrun whoami`** (C-17, ADR 0027): the backend `hushrun run` uses here and what named it,
  the credential that goes there, or why `HUSHRUN_TOKEN` is withheld, and who the backend says
  it is (`GET {base}/v0`), with an agent token's agent, repository, expiry and limit. It exits 1
  when the backend refuses the credential and 6 when it can't be reached; `--format json`
  prints `hushrun.whoami/v1`. `hushrun doctor` shows the same as its `results` check, before it
  reads hushrun.yaml, so it says something useful in a repository that only uses `hushrun run`.
- **`hushrun token create|list|revoke`** (C-17, ADR 0027): an org admin's agent tokens, through
  the org's backend (`{base}/v0/agent-tokens`, optional in `hushrun-results/v0`) with their
  login, never `HUSHRUN_TOKEN`. `create --agent NAME` is for the repository hushrun runs in
  unless `--repository` or `--org-wide` says otherwise, lasts `--expires` (whole hours, 1h to
  365d, 30d by default) and records at most `--rate` results a minute (the server's default
  otherwise). It prints the token alone on stdout, and on stderr what it is and the sandbox's
  environment. `list` shows the tokens that aren't revoked; `revoke` takes an id, a prefix, the
  token, or an agent's name that only one token has. `--format json` prints `hushrun.token/v1`.
- **Agent tokens in `HUSHRUN_TOKEN`** (C-10, C-12, C-13, ADR 0027). Contract changes first:
  - An agent token (`hra_…`) in `HUSHRUN_TOKEN` also goes to the repository's or the login's
    backend when that backend is on hushrun's host, `HUSHRUN_HOST` or
    `https://api.hushrun.com`, so a sandbox sets one variable. Other tokens keep ADR 0023's
    rule, and the line that says a token is withheld now names hushrun's host.
  - `hushrun.run-result/v0` gains an optional `invokedBy`, from `HUSHRUN_INVOKED_BY`
    (`agent:<id>` or `human:<id>`): a label that tells apart the runs of a fleet sharing a token.
    A value of another form is left out, with a line.
  - Optional parts of `hushrun-results/v0`: `GET {base}/v0`'s `token`, which describes an agent
    token, and 429 on a write from a token over its limit.
- **`hushrun init` sets up `hushrun run`** (spec C-15, ADR 0024). Contract changes first:
  - New flags: `--yes`/`-y`, `--no-browser`, `--dry-run`, `--run`, `--no-run`. Without a
    terminal, init applies nothing without `--yes`, prints its plan and exits 2.
  - `HUSHRUN_NPM_PACKAGE` names the package init adds to devDependencies (default
    `hushrun@^<version>`; an exact version gets the caret package managers save).
  - It finds the checks in the root package.json and the GitHub Actions jobs that run them,
    signs in with the org hint, shows every change and asks once. It wraps the checks as
    `hushrun run -- …`, names the org's backend in package.json, installs hushrun with the
    repository's package manager, gives those jobs `id-token: write`, connects the repository,
    and runs one check twice to show a skip. Edits keep each file's other bytes.
- **`hushrun init` gets the repository its ledger** (C-12, C-15, ADR 0025). Contract changes
  first:
  - An optional request of `hushrun-results/v0`: `POST {base}/v0/ledgers` `{"repository",
    "github_repository_id"?}`, with a personal token, answers the org's ledger for the
    repository, 201 when the server made it and 200 when the org had it.
  - init's plan shows the org's changes, the repository connected and its ledger, under the
    org's name, and asks `Apply?` when only those change; a repository already set up signs in
    and gets its ledger.
  - After connecting the repository, init asks for its ledger, with GitHub's id for it from
    `gh api repos/<owner>/<name> --jq .id` when `gh` can tell, read while the sign-in waits.
    It prints the ledger and its page; a member who may not make one, a backend without the
    request, or an error is a warning, and never fails init.
- **What CI repeats** (C-16): with `gh` signed in, `hushrun init` prints how often the last 30
  days of workflow runs re-tested a tree the same workflow had already passed, such as "Last 30
  days, CI ran 96 times on code it had already passed: about 11 h."
- **`hushrun run [NAME] -- COMMAND`**: NAME is optional (C-9). Without it, the check is named
  after the package.json script that runs it (`npm_lifecycle_event`, not `npx`), else after
  COMMAND's program. So `"test": "hushrun run -- vitest run"` names its check `test`.
- **Optional parts of `hushrun-results/v0`** (C-12): `GET {base}/v0` may name the org's
  `dashboard`; `POST {base}/v0/repositories` `{"repository"}`, with a personal token, lets a
  repository's CI record results with its own ID token: no secret, no GitHub App.
- **hushrun on npm** (`npm/`): `hushrun`, whose `hushrun` command runs the binary of one of six
  platform packages (`hushrun-darwin-arm64`, `-darwin-x64`, `-linux-arm64`, `-linux-x64`,
  `-win32-arm64`, `-win32-x64`), optional dependencies npm installs only on their platform.
  Arguments, stdio, the exit code and signals pass through. It sets `HUSHRUN_NPM_PACKAGE` to
  `hushrun@<version>` unless set, and `HUSHRUN_BINARY` names a binary where it has none.
  `npm/build.mjs` builds the seven packages from a release's archives, checked against their
  checksums, or with `--local` one tarball for tests without a registry; the `npm` workflow
  publishes them after a release, with provenance.

- The run guide's **Agents in sandboxes**: copy-paste setup for Claude Code cloud and for a
  container, fleets (one token, a label each, the limit), CI on other providers, a backend on
  another host, and what each refusal means. The agents guide points there for results and
  keeps promotion's evidence as it was. Spec C-10 to C-14 and the new C-17 describe it all.

### Changed

- **People read "repository", not "ledger"**. What hushrun prints (init, plan, doctor, verify,
  the configuration errors, `--help`, and the HTTP client's errors) calls the hosted record of a
  repository by the repository, its URL, or hushrun's server, as the dashboard does. The word
  stays in what is a contract: the `ledger` command, `--ledger`, `HUSHRUN_LEDGER*`, `ledger:`,
  `ledger_root` and `ledger_log` in hushrun.yaml, JSON keys and schemas, and `doctor`'s check
  names; so do the operator commands about the server itself (`monitor`, `witness`). The header
  comment of a hushrun.yaml that init writes now reads "where this repository's events go".

- **In CI, a job with an ID token signs keylessly by default** (T-12): without
  `HUSHRUN_SIGNING` or a key file, `sigstore` is the signer.
- The guides (GitHub, GitLab, repository access, agents, run, witness) and the README describe
  membership as trust and machines registered at sign-in; ADRs 0028 and 0031 record the contract
  as built. The org guide is gone.

- **`hushrun run` says why it didn't record in one line** (C-11, C-14). A run that sent no token
  and was refused for it says nothing about it until the command ends, doesn't try to record,
  and then prints one line: at a terminal the sign-in hint alone, elsewhere `hushrun: results
  aren't shared with <org>: <the server's reason>`. Until now a teammate without a login saw two
  long 401 lines, for the lookup and for the record, next to the hint. A credential the lookup
  is refused (401, 403) is said once, `<check> running: <org> refused HUSHRUN_TOKEN: …`, and the
  record isn't tried; a record refused for another repository (403) or for a token over its
  limit (429) ends the run with `<check> passed in 41s; not recorded: <reason>`.
- **Where `hushrun run` sends results** (C-11, ADR 0023). Contract changes first:
  - A repository can name its backend in its root package.json, `"hushrun": {"backend":
    "<URL>"}`. It comes after `HUSHRUN_BACKEND` and before the backend `hushrun login` saved, so
    CI, teammates and agents need no variable.
  - `HUSHRUN_TOKEN` goes only to the backend `HUSHRUN_BACKEND` names, no longer to the
    repository's or the login's; hushrun says when it withholds it.
  - When the repository's backend refuses a request without a token, the command runs as before,
    and at a terminal hushrun ends with `hushrun: sign in to share results with <org>: npx
    hushrun login`.
- **`hushrun login [URL]`** (C-13): with no URL, `HUSHRUN_BACKEND`, repository backend or earlier
  login, it signs in to the hosted backend, `https://api.hushrun.com` (`HUSHRUN_HOST`
  overrides it), instead of exiting 2, and says which backend it signs in to. An org URL sends
  its org as a hint and stays the backend; otherwise the org the sign-in was approved for
  becomes it. A server that names no org leaves results on this machine, with a warning.
  `hushrun logout` without a URL signs out of the backend `hushrun login` would sign in to.
- **`hushrun init` without flags no longer writes `hushrun.yaml` and keys**: that init is now
  `hushrun init --pipeline`, implied by `--force`, `--keys-dir`, `--repository`,
  `--staging-branch`, `--production-branch`, `--staging-image` and `--production-image`, so
  existing invocations still work. A command that needs `hushrun.yaml` and finds none now says
  `hushrun init --pipeline` writes a starter one.
- The GitHub guide sends someone who wants to skip checks to `npx hushrun init` first, and
  its ledger step takes the admin token from the ledger's Connect page: hushrun cloud's
  Promotion setup, which it named, is gone. ADR 0025's item 7 and RFC 0002 no longer describe
  that guide as current either.

### Removed


- **Only `https://` ledgers** (spec L-1, ADR 0022). Contract changes first:
  - `gs://`, `s3://`, `az://`, `file://`, `mem://` and `oci://` ledger URLs fail to parse with
    "only https:// ledgers are supported (the hosted ledger)", wherever a ledger URL is read:
    `hushrun.yaml`'s `ledger`, `HUSHRUN_LEDGER`, `HUSHRUN_LEDGER_BASE`, `--ledger`,
    `HUSHRUN_BACKEND` and `hushrun login`. `http://` stays for loopback hosts. The `hushrun.v1`
    schema matches.
  - HTTP ledgers' rules now apply everywhere: `mark deployed` needs the `started` of
    `plan --start` (L-11), and GC on a ledger with a log signs each deletion (L-9).
  - `HUSHRUN_LEDGER_TOKEN_COMMAND` is for `https://` ledgers only.
  - `hushrun run`'s results stay in the machine's cache unless `HUSHRUN_BACKEND` or
    `hushrun login` names an `https://` server; a shared directory is no longer a backend.
  - The reusable workflow loses its `azure-storage-account` input.
  - Gone with them: the object-store backend and its credentials, the `it` feature of
    `hushrun-ledger` and its conformance runs on emulators and on GCS, the Terraform modules in
    `deploy/terraform/`, `tools/azurite-container.py`, and the `object-stores` and `terraform` CI
    jobs.
- **KMS signers** (spec T-12, E-2, ADR 0022): `HUSHRUN_SIGNING=kms`, `HUSHRUN_SIGNING_KMS`
  (`gcpkms://`, `awskms://`, `azurekms://`), `hushrun keys public --kms`, and the reusable
  workflow's `signing-kms` input. Events are signed with a key file, Ed25519 or
  P-256, or keylessly through Sigstore. `object_store` leaves the build, with the GCP and AWS
  credential chains it provided.

### Changed

- **GitLab jobs record their runs as `gitlab`** (§11.2, E-4, M9), not `generic`. The run is
  `CI_PIPELINE_ID`, with `CI_PIPELINE_URL`, `CI_JOB_NAME` and, new in events, `jobId`
  (`CI_JOB_ID`); `HUSHRUN_RUN_ID` no longer applies on GitLab, and the attempt comes from the plan
  or `HUSHRUN_RUN_ATTEMPT`. Attempts recorded as `generic` before the upgrade stay separate runs.
  The repository comes from `CI_PROJECT_URL`, so `HUSHRUN_LEDGER_BASE` now works on GitLab.
- A run is never its own pending upstream run (P-7), on GitHub too: a plan whose upstream stage
  runs in the same pipeline or workflow no longer waits for itself.
- `--dotenv` and `--format dotenv` refuse output of 5 KiB or more (GitLab wants less than its
  5 KiB limit) and keys that aren't ASCII letters, digits and `_`.
- **M8: local and agent evidence** (spec E-12, T-5, ADR 0018). Contract changes
  first:
  - `hushrun.run/v1` adds `isolated`, and per check `custody` and `environment`. Both are
    additive.
  - **Pull-request pipelines must read the base branch's `hushrun.yaml`** (T-5): on GitHub's
    `pull_request` and `pull_request_target` events and GitLab's merge request pipelines, commands
    that read or write the ledger exit 2 without `--config-ref <base branch>`.
  - `HUSHRUN_CUSTODY=isolated` on anything but `run --isolated` records custody `local`, with a
    warning (E-4).
  - New environment variables: `HUSHRUN_CONTAINER_RUNTIME`, `HUSHRUN_RESTRICTED_NETWORK`,
    `HUSHRUN_EXPORT_DIR`, `HUSHRUN_INVOKED_BY`, `HUSHRUN_OIDC_ISSUER`, `HUSHRUN_OIDC_CLIENT_ID`;
    `BROWSER` is honored for signing in.

- **Events are Sigstore bundles** (spec E-1, M10). Every event is written as a bundle
  (`application/vnd.dev.sigstore.bundle.v0.3+json`) around the same DSSE envelope, with one
  signature, the key's id or the signing certificate, and an RFC 3161 timestamp when an
  authority answers. Readers accept plain envelopes, which every older event is, and bundles.
  Hushrun's readers older than this release can't read bundles: upgrade every job that reads the
  ledger, and the index, before any job that writes.
- An event's `time` is when it was signed (E-4), not when the command started.
- **Exit code 9**: the signer is unavailable or refused (the ID token endpoint, Fulcio, every
  timestamp authority for keyless signing, the KMS, or the TUF repository during a refresh).
- **Key signers ask for timestamps by default**, from Sigstore's timestamp authority; when none
  answers, the event goes out without one, with a warning. `HUSHRUN_TSA=none` opts out.
- `hushrun verify` (`hushrun.verify/v1`) gains each event's `signature` (`machine` or
  `identity`, with the certificate's identity) and `trustedTime`; its text and `ledger show` say how each
  event was signed and when it was timestamped.
- `hushrun doctor`'s `signing key` check is now `signer`, for keys, KMS keys and keyless
  identities, and it adds `sigstore trust root` and `timestamps`.
- `hushrun keys public` prints a KMS key's public key (`--kms`) or the configured signer's;
  `hushrun.keys/v1`'s `publicKey` may be `ecdsa-p256:…`.
- Exit codes and configuration (T-4): with `HUSHRUN_LEDGER_BASE` in CI, `hushrun.yaml`'s
  `repository` must be the CI provider's exactly, and its `ledger` the derived one, or commands
  exit 2 (a mismatched repository was a warning).
- The recipes in `recipes/github/` are now short callers of the reusable workflow.
- The deployed-index key parser refuses a sign in the 13-digit timestamp (L-2).
- `hushrun doctor`'s `ledger log` check compares `ledger_log.origin` with the origin the ledger
  says its log has, which stays the same when hushrun reaches the ledger by another URL, such as
  a base-derived one (T-4, T-9).

### Added

- **`hushrun run NAME -- COMMAND` without `--stage`** runs COMMAND unless this exact code
  already passed it, and remembers the result (spec §7.6, C-9 to C-14; `docs/guides/run.md` shows
  how to add it). It needs no `hushrun.yaml`, keys or ledger, and
  works the same on a laptop, in CI and in an agent's sandbox, so `"test": "hushrun run unit --
  vitest run"` in `package.json` skips the same way everywhere. The code is the repository's
  files as they are now, ignored files left out; the key also covers NAME, the command and the
  directory it runs in, but not the machine. Results go to `HUSHRUN_BACKEND`, else to the
  backend `hushrun login` signed in to, else to `<cache dir>/results`; an empty `HUSHRUN_BACKEND`
  turns them off. hushrun runs the command whenever it can't tell (outside a repository, an
  unreadable or unreachable backend), records nothing when files change during the run, and exits
  with the command's code (127 when it can't be found). `--stage` is now optional; with it, `run`
  is unchanged.
- **Results backends** (C-11, C-12): a directory (`file:///abs/path`), or a server that speaks
  `hushrun-results/v0` at an org's URL, such as `https://host/o/acme`: `GET {base}/v0/results/{key}`
  answers the newest result for a run key, `POST` records one, and `GET {base}/v0` says who the
  caller is. Requests carry `HUSHRUN_TOKEN`, else the token `hushrun login` saved for the host,
  else in GitHub Actions an ID token whose audience is the base URL; a server gets 10 seconds a run.
- **Skips are recorded too**, as results whose `result` is `skip`, with `savedMs`: how long the
  run they stood in for took. They never answer a lookup; a directory keeps them apart, under
  `skips/v0/`. Every result also names its `repository` (`host/owner/name`), from the CI provider,
  `hushrun.yaml`, or the `origin` remote, so the dashboard can tell repositories apart (C-10; the
  record's schema is `docs/schemas/run-result.v0.schema.json`).
- **`hushrun login [URL]` and `hushrun logout`.** Login asks the host for a code, opens the page
  that approves it (`--no-browser` only prints it), and keeps the personal token it collects in
  `<config dir>/hushrun/credentials.json` (or `HUSHRUN_CREDENTIALS`), readable by its owner only.
  Logout revokes the token on the host and forgets it (C-13).
- `hushrun_ledger::HttpLedger::json_request`: a JSON request to another of hushrun's endpoints on
  the same host, sent like ledger requests (same origin only, the token, retries).
- **GitLab CI** (M9, ADR 0019): run identity and triggers from `CI_PIPELINE_SOURCE`; liveness of
  staging's pipelines and their pending pipelines with `HUSHRUN_GITLAB_TOKEN` (a project access
  token with `read_api`), mapped onto P-6 (`waiting_for_callback` included); `ci.gitlab.ref` (C-7)
  for an upstream whose pipelines run on another ref than its branch.
- Keyless signing on GitLab (T-10, T-12): the job's `id_tokens` entry `SIGSTORE_ID_TOKEN` with
  `aud: sigstore`, checked for its audience and expiry; identities match GitLab's Build Config
  URI (`…//.gitlab-ci.yml@ref`) with `workflow: .gitlab-ci.yml`.
- `hushrun doctor` on GitLab: the API, protected stage branches, who may set pipeline variables
  (T-4), the identity Fulcio would certify for the job, and `.gitlab-ci.yml` in every scope.
  `hushrun init` writes GitLab's next steps for GitLab projects.
- `recipes/gitlab/.gitlab-ci.yml`, `recipes/gitlab/install-hushrun.sh` (an exact version,
  checked against a pinned checksum), the container image `ghcr.io/hushrun/hushrun:<version>`
  (`deploy/image/`), and the `publish` workflow that builds it and attaches the pinned script to
  each release; `cargo xtask installer-pins` writes the pins; `cargo xtask e2e --gitlab`;
  [docs/guides/gitlab.md](docs/guides/gitlab.md).
- `hushrun run --isolated` (E-12): each check runs in its pinned image and platform with Docker
  or Podman, on an export of exactly the digested files, with no network unless it declares
  `open` or `restricted`, only its `env` variables, never a secret, and never the signing key.
  Its evidence records the environment and claims custody `isolated` (or `sandbox` on an
  operator's ephemeral runner). The reusable workflow's `isolated` input runs CI's checks the
  same way. A check that exits 125 is told from the runtime's own failure by the container's
  state; Ctrl-C, SIGTERM or SIGHUP removes the container and the export and records nothing;
  a signing key file among the exported files refuses the run. Adds the signal-hook crate
  (pure Rust over libc) for the signals.
- `--worktree` on `plan`, `run`, `attest`, `mark`, `guard`, `status`, `approve` and
  `artifact resolve` (D-10).
- `--config-ref <ref>` reads `hushrun.yaml` from a git ref (T-5).
- `hushrun approve <check> --stage T [--comment C] [--out FILE]` (`hushrun.approve/v1`): a
  person's signed approval (P-3), with their key, a KMS key, or as themselves: keyless signing
  on a person's machine signs them in with their browser (OAuth with PKCE at Sigstore's
  issuer). It shows what is approved, and records nothing that wouldn't count (T-2); `--out`
  writes the signed event for the dashboard to relay.
- [The agent guide](docs/guides/agents.md) and the `AGENTS.md` snippet in `recipes/agents/`.
- The testkit's fake container runtime and fake OIDC issuer; `crates/hushrun/tests/isolated_docker.rs`
  runs isolated checks with a real runtime behind `it`.

- Keyless signing with Sigstore (spec E-11, T-12, M10): `HUSHRUN_SIGNING=sigstore` signs with an
  ephemeral P-256 key that Fulcio (`HUSHRUN_FULCIO_URL`, public-good by default) certifies for
  GitHub Actions' ID token (`id-token: write`) or `SIGSTORE_ID_TOKEN`. Certificates are checked
  against the Sigstore trust root, with their SCTs.
- RFC 3161 timestamps on every signature (E-10), from the authorities `HUSHRUN_TSA` lists, tried
  in order; `time` must be within 10 minutes of the trusted time.
- ECDSA P-256 keys (E-2): `ecdsa-p256:<base64 of the SubjectPublicKeyInfo>`, key ids over those
  bytes; `hushrun keys generate --algorithm ecdsa-p256`; PKCS#8 keys OpenSSL writes.
- KMS signers (E-2, T-12): `HUSHRUN_SIGNING_KMS` with `gcpkms://`, `awskms:///` or
  `azurekms://` P-256 keys, credentials from the ledgers' chains (and Entra for Key Vault).
- `hushrun sigstore refresh` (`hushrun.sigstore.refresh/v1`): a TUF update of the Sigstore trust
  root into `$HUSHRUN_CACHE_DIR/sigstore/`, which readers verify again offline.
  `HUSHRUN_SIGSTORE_TRUSTED_ROOT`, `HUSHRUN_SIGSTORE_TUF_URL` and `HUSHRUN_SIGSTORE_TUF_ROOT`
  name other instances. The public-good trust root is vendored, with the TUF metadata that pins
  it.
- `hushrun_attest::verify_with`, and `Verified::signed_by` and `trusted_time`, for the control
  plane's server; `hushrun_ledger::credentials` exposes the GCP and AWS credential chains.
- The testkit's fake Sigstore (ID tokens, Fulcio, a timestamp authority) and fake KMS; the
  Python reference reads and writes bundles.
- The GitHub guide's keyless signing. ADR 0013.
- The hosted ledger's transparency log, H1 (spec L-11, ADR 0017, RFC 0001 §4.7). Contract
  changes first:
  - Events gain an optional `checkpoint` (E-4): the newest checkpoint of an HTTP ledger's log
    that the writer verified. `started` gains an optional `listings` (E-5): the signed listings
    the plan decided from. Readers that don't know them ignore them (E-8 step 3).
  - `hushrun.yaml` gains `transparency_log: {origin, key}` (T-9): the public half of the
    server's log key, an Ed25519 key that must not be a machine's.
  - With `transparency_log`, every create on an `https://` ledger must come with a receipt that proves
    it is in the log, every listing with the ledger's signed statement, and every checkpoint a
    command meets, its own or one inside an event, must be one history with the others;
    otherwise exit 6, which for two histories names both signed checkpoints. A listed key the
    ledger won't serve, or a rejected event's bytes the log doesn't hold, exit 6 too. Without
    it, hushrun warns once per command and checks nothing (the migration).
  - `plan --start` records its listings in its `started` events, and on an `https://` ledger
    `mark deployed` needs that `started` (exit 2 otherwise), as the recipes already do.
  - `hushrun ledger monitor [--state FILE]` (`hushrun.ledger.monitor/v1`,
    `docs/schemas/ledger-monitor.v1.schema.json`): replays an https ledger's log and checks every
    checkpoint and recorded listing against it; exit 5 when the ledger contradicts its log, with
    its signed statement as proof.
  - `repository gc`: on an https ledger that keeps a log, each deletion carries a signed GC
    statement (L-9), which the tombstone's leaf records.
  - `doctor` checks the log (`transparency log`): that `hushrun.yaml` names its key, and that the
    latest checkpoint verifies; it prints the `transparency_log` lines to add.
- The hosted ledger's transparency log, H2 (spec L-12, T-13, ADR 0020, RFC 0001 §4.7): an
  incomplete listing is refused before the decision, and a second history needs witnesses to
  collude. Contract changes first:
  - Logs gain a leaf kind, `map`, at the end of every batch: the root of the prefix map, which
    commits to the sorted keys of every `v1/events/<scope>/<digest>/` and
    `v1/deployed/<scope>/<stage>/`. Monitors from before this release stop at the first one
    (exit 6): upgrade them.
  - `transparency_log` gains `witnesses` (C2SP cosigner keys and their URLs), `quorum`, and
    `max_age` (T-13): the witnesses readers require. The server holds those it submits
    checkpoints to.
  - With witnesses in `hushrun.yaml`, every checkpoint a command reads at needs recent cosignatures by a
    quorum of them, and every listing of a map prefix a proof against the map its checkpoint
    commits to; otherwise exit 6. Without them, H1's checks and a warning once per command.
  - `hushrun ledger monitor` checks every map leaf (`map_mismatch`, an error), and reports the
    latest checkpoint's cosignatures (`witnesses`; `unwitnessed_checkpoint` and
    `unmapped_checkpoint`, warnings); `checked.maps` counts the maps. With witnesses in `hushrun.yaml`,
    a latest checkpoint without a recent quorum makes it exit 6 and keep its `--state`, after
    checking everything else.
  - `hushrun witness init` and `hushrun witness serve` (`hushrun.witness/v1`): a minimal C2SP
    witness a team runs itself, with its state in `hushrun.witness.state/v1`.
  - `doctor` adds `ledger witnesses`, and warns when `quorum` is half the witnesses or fewer.
  - A listing read at an older checkpoint than one the command already verified is refused even
    when that checkpoint is one the command saw before (L-11).
  - `attest --check` alone now configures the log on a ledger that keeps one, so its receipts
    are checked and its events carry a checkpoint (L-11, E-4); before, they weren't.
- Witnesses that verify the map (spec L-12, T-13, ADR 0021): a ledger that commits to a map
  leaving events out is refused before the decision too, where the monitor only finds it
  afterwards. Contract changes first:
  - `hushrun witness serve --verify-map [--ledger-url URL…]` reads each log's leaves from its
    ledger, with a reader token, keeps a replica of the log beside `--state` (the state file's
    `maps`, and a journal of keys in `<state>.maps/`), and cosigns a checkpoint only when the
    map it commits to follows from them. It answers 422 to a map that doesn't, and to two trees
    of one size, with evidence (`hushrun.witness.evidence/v1`) it prints and keeps, and it
    cosigns nothing more of that log; 503 when it can't check yet. Once it checked a log's
    maps, it refuses to serve that log without `--verify-map`.
  - `log/leaves` takes `size=`: the leaves of that tree, which may be the newest signed
    checkpoint before its witnesses had their turn (L-11).
  - Witnesses take `verify_map: true`, and `transparency_log` takes `map_quorum`: how
    many of the counted cosignatures must be by such witnesses (1 by default when one is
    named). Readers then need both counts (exit 6 otherwise); the monitor's `witnesses` gains
    `mapQuorum` and `mapFresh`, and `doctor` counts them. Hushrun versions before this one
    refuse both keys.
  - `HUSHRUN_LEDGER_TOKEN_COMMAND` now runs with `HUSHRUN_LEDGER_URL` set to the ledger's URL,
    for HTTP ledgers (L-10), so one command can print each ledger's token.
- `hushrun-tlog` gains `replica`, a witness's replica of a log, and the testkit's fake ledger
  witnesses that verify maps, `log/leaves?size=`, and leaves that don't hash to the checkpoint.
- `hushrun-tlog` gains the prefix map (a compacted sparse Merkle tree), range proofs of key trees,
  C2SP `tlog-cosignature` and `tlog-witness`; `tools/reftlog.py` computes their vectors from the
  definitions. The testkit's fake ledger keeps maps, has witnesses that are honest or collude, and
  can commit to a map that lies.
- `hushrun-tlog`, a new crate on ring only: RFC 6962 trees and proofs, C2SP signed notes and
  checkpoints, the signed-listing statement, and the monitor's replay. Its vectors come from
  `tools/reftlog.py`, an independent implementation, and match what Go's `sumdb/note` signs.
- `recipes/github/monitor.yml`: run the monitor every hour from your own CI.
- The testkit's fake HTTP ledger keeps a log, and can lie: hide keys from listings, show a token
  another history, or send receipts that prove nothing.
- `HUSHRUN_LEDGER_BASE` (T-4): one organization variable; each repository's ledger is
  `<base>/<repository id>`.
- `hushrun adopt` (`hushrun.adopt/v1`): a starter `hushrun.yaml` from the repository's language,
  Dockerfiles and deploy workflows, shaped by `--org`, and one workflow per stage that calls the
  reusable workflow; idempotent, with `--dry-run`.
- The reusable workflow `.github/workflows/hushrun-deploy.yml` (M14): the recipes' jobs, with
  build and deploy commands as inputs and cloud credentials through workload identity
  federation; `signing: sigstore` signs keylessly, as the calling workflow, and `signing: kms`
  with `signing-kms`.
- Terraform modules for ledgers on GCS, S3 and Azure in `deploy/terraform/` (L-6), with
  examples; CI validates them.
- ADR 0016, invariant I-9, and a CI job for Terraform.
- `https://` ledgers (spec L-1, L-10): the `hushrun-ledger-http/1` protocol, for the hosted
  ledger of RFC 0001 §4.7. Tokens come from `HUSHRUN_LEDGER_TOKEN` (new),
  `HUSHRUN_LEDGER_TOKEN_COMMAND`, or a GitHub Actions ID token whose audience is the ledger's
  URL; they are never logged, never sent to another host, and sent only to a ledger named in
  `HUSHRUN_LEDGER` or `--ledger`, never to one only `hushrun.yaml` names. `http://` works on
  loopback hosts only. Requests retry and time out as for cloud ledgers (L-4), honoring
  `Retry-After`.
- `hushrun doctor` checks an HTTP ledger's protocol, repository and URL (`ledger protocol` and
  `ledger url`), and its clock.
- The testkit's fake HTTP ledger; the ledger conformance suite, now in L-2's key shapes, runs on
  it too.
- Ledger layout: `plan --start` uploads the `hushrun.yaml` it evaluated to
  `v1/policies/<sha256 hex>.yaml` (L-2), named by the events' `policyDigest`, for the index.
  Readers that decide ignore it, its failures are warnings, and `ledger gc` keeps it.
- The GitHub Actions provider (M6): run identity and trigger, `$GITHUB_OUTPUT` with heredocs,
  step summaries and annotations, liveness of upstream runs and their queued runs through the
  REST API, matched to the digest by tree or by fetching the commit.
- `hushrun run` (JSON `hushrun.run/v1`): the plan's checks, or the stage's checks without valid
  evidence; retries, timeouts, commands after `--`, pinned images; exit 8 on failure (M6).
- `hushrun init` (`hushrun.init/v1`) and `hushrun doctor` (`hushrun.doctor/v1`) (M6).
- `action/setup`, recipes for staging, production and monorepos in `recipes/github/`, the
  GitHub guide, and `cargo xtask e2e` (M6).
- `hushrun artifact resolve` (A-1), with JSON output `hushrun.artifact.resolve/v1`: the
  reference to deploy for the plan's decision; copies by digest to the stage's location,
  records the copy (`origin: copied`), and falls back to a build with a permission hint (A-3)
  (M5).
- `hushrun artifact copy` and `hushrun artifact digest` (`hushrun.artifact.copy/v1`,
  `hushrun.artifact.digest/v1`) (M5).
- The OCI copy (A-2): OCI and Docker manifests and indexes, cross-repository mounts with a
  token scoped to both repositories, streamed and verified blobs, and digest checks after every
  push (M5).
- Registry credentials from the Docker configuration, with a timeout for credential helpers;
  `attest --artifact` and `mark --artifact` pin tags through the registry (M5).
- Cloud ledgers (M4): `gs://`, `s3://` and `az://` through `object_store`, with 10 s request
  timeouts, retries with jittered backoff, a 60 s budget for `plan`'s requests, and TLS on
  rustls with ring only.
- GCS workload identity federation (`external_account` credentials), AWS profiles with static
  keys, and `HUSHRUN_LEDGER_TOKEN_COMMAND` for any other bearer token (M4).
- `hushrun ledger gc --older-than <duration> [--dry-run]`, JSON output `hushrun.ledger.gc/v1`
  (M4).
- The ledger conformance suite runs on file, mem, an in-memory object store, and, in CI, on S3
  and Azure emulators and a GCS emulator; nightly on a real GCS bucket (M4).
- `docs/guides/ledger-access.md`: append-only access for CI on GCS, S3 and Azure (L-6) (M4).
- The planner (spec §8): `promote`, `refresh`, `full`, `wait`, `skip` and `blocked` from verified
  evidence, run attempts, upstream state, and reusable artifacts; a pure function, tested by a
  scenarios and property tests of I-1…I-8 (M3).
- `hushrun plan` with `--start`, `--lease`, `--wait-timeout`, upstream grace, `--out` and
  `--explain-json`; JSON output `hushrun.plan/v1` and the env keys of §10.2; exit 3 when a scope
  is blocked (M3).
- The plan as the single source: `--plan FILE` or `HUSHRUN_PLAN_JSON` for `attest`, `mark` and
  `guard`, with the revision check (exit 2), the run identity and `forced` taken from the plan
  (M3).
- `hushrun guard` (stale-revision guard, exit 4 with `--on-stale fail`) and `hushrun status`
  (`hushrun.status/v1`) (M3).
- Event format `event/v1`: DSSE envelopes (Ed25519) around in-toto Statements whose subject is
  the scope's source digest; the ledger layout `v1/events/…` and `v1/deployed/…` (M2).
- `hushrun keys`, `attest`, `mark`, `verify`, `ledger ls|show` and
  `policy validate|explain`, with JSON outputs `hushrun.keys/v1`, `hushrun.attest/v1`,
  `hushrun.mark/v1`, `hushrun.verify/v1` (M2).
- Full `hushrun.yaml` validation with `file:line:column` errors, a JSON Schema, and the `file://` ledger (M2).
- `hushrun digest`: source digest v1 of each scope, from a git revision (gix or the git CLI),
  the worktree as it would be committed, or a plain directory; `--explain`, `--manifest-out`,
  and `text`, `json` (`hushrun.digest/v1`), `env` and `dotenv` output (M1).
- Content-addressed object and stat caches under `HUSHRUN_CACHE_DIR` (M1).
- `tools/refdigest.py`, an independent reference implementation, and golden vectors for digests
  and scope patterns (M1).
- Workspace, CI on Linux, macOS and Windows, and release builds for six targets (M0).
