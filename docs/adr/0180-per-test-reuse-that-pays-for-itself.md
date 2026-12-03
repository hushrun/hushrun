# 0180. Per-test reuse that pays for itself

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-180 new; relies on C-31, C-32, C-34, ADR 0068, 0069, 0095, 0096, 0145

## Context

With `tests: reuse`, Cargo's adapter knows what a test binary read from rustc's dep-info for it
and for every workspace library it may link (ADR 0068, 0095, 0096). Before COMMAND, the plan makes
COMMAND's build itself (`cargo test --no-run --message-format=json`), asks `cargo metadata`,
`rustc -vV` and `rustc --print sysroot`, reads every dep-info, keys each binary and looks the keys
up. After COMMAND, the run asked all of it again to record what ran.

Measured on a laptop with a scratch clone of a mid-sized Rust workspace (mdBook), a one-line edit
to the core library that reaches most test binaries took 1.0 to 1.8 s longer with reuse on than
off, every pair of six; slowed to two jobs, 2.4 to 3.75 s longer. A run made nine more toolchain
starts than it needed (three `rustc -vV`, two `rustc --print sysroot`, two `cargo metadata`, one
more `cargo test --no-run`) and read every dep-info twice, while the two binaries it could reuse
took no time. A leaf edit saved 2.5 s. Recompiling, flags, the runner's own cost, parallelism and
hashing binaries were ruled out by measurement; what hushrun's own phases took was not known,
since nothing said.

## Decision

1. **The build is read once a run** (C-180). The plan keeps its reading of the build, with the
   stamp (size, modification time, device and inode) of every file it went by, taken before it
   read it: each artifact's dep-info, its executable and linkable file as Cargo names them with
   their hash (not the copy Cargo makes out of `deps/` on every build), each build script's saved
   output, each file the build made or a build script watches that it read, and the workspace's
   manifests and lockfile. After COMMAND the run takes it only when it was made for the same root,
   directory, scope's files and COMMAND's environment, every stamp is unchanged, and every binary
   the target runner started from Cargo's target or build folder is one the plan bound (rustdoc's
   doctests, which `cargo test` starts through the runner from a folder of their own, are none of
   the build's). Anything else, a rebuild by COMMAND above all,
   reads the build again in full, as before: any doubt costs time, never a wrong record.
2. **The toolchain is asked once a process.** The host triple and the sysroot don't change while
   hushrun runs: each is asked once, by what decides it (`RUSTC`, the `+toolchain`, the directory,
   COMMAND's environment's changes), whoever asks (the runner's variables, the plan's metadata,
   the keys' roots). `cargo metadata` is asked once while the manifests and lockfile it read keep
   their stamps. A run asks one `rustc -vV` and one `rustc --print sysroot`.
3. **Each phase says what it took, under `-v`.** The plan's build, `cargo metadata`, the dep-info
   read, the lookup, the reading after COMMAND (and whether it kept the plan's, or why not) and
   the store's write, each as it ends. What the research couldn't tell, where hushrun's own time
   goes, can then be read from any run.
4. **A run's time holds its plan.** The clock started at COMMAND, so a run with reuse left out the
   plan's build, COMMAND's own made first: a 49.9 s run said `passed in 36s` while a 47.5 s run
   without reuse said `passed in 46s`, and reuse looked faster than it was. The clock now starts
   before the plan, for the last line and the record's `durationMs` alike. What reuse **cost** is
   the plan's own time beyond its build and its reading of it, and the build read again after
   COMMAND when the plan's reading couldn't be kept; when that is more than the run's reuse saved,
   by a tenth of a second or more, the last line says `; reuse saved about 0s and cost about
   1.4s`.
5. **A run decides before the build whether planning pays.** Each run that plans records its cost
   beside `whole_ms`, and each test file its time when it ran (`check_cost`, `unit_duration`, two
   tables added in place). Before the plan's build, one pure function,
   `units::plan_mode(predicted_saving_ms, cost) -> Plan | StandDown { why }`, decides: the saving
   is what the test files whose read files all have the content they had took when they last ran
   here, less the audit's share; it stands down only when both are known and the saving is less.
   The planner and `hushrun why` call it, and the run's line says its `why`: `every test binary
   runs: reuse would save less than it costs here`. Nothing is stored that says a check stood
   down: the decision is made again from the recorded facts and the files each time, so a small
   change after a wide one plans by itself, and a stood-down run still reads and records its test
   files, so the next prediction has their times. `HUSHRUN_PLAN_COST_MS` sets the cost for a test
   suite, whose tiny fixtures would otherwise stand down by the speed of the machine.

6. **Doctests run as they do without hushrun.** rustdoc's source sets `RUSTDOC_DOCTEST_BIN_PATH`
   on a merged doctest binary only when it starts it with no runner; started through a runner,
   the binary runs every doctest in one process and warns that it does. hushrun's target runner,
   when it chains to no runner of the environment's, gives a binary in a folder rustdoc made
   (`rustdoctest…`) that variable with its own path, as rustdoc would have: the binary then starts
   each doctest itself, in a process of its own, outside the runner, as it would without hushrun.
   Behind a runner of the person's (an emulator for another target), it is left as it is: the
   binary would start each doctest outside that runner.

## What is given up

A stamp is not a hash: a build that rewrote a file to the same size, at the same modification
time and inode, would go unseen. rustc and Cargo write a new file for each artifact they make, so
that is a file rewritten in place within the clock's resolution, which no build does.

A store this hushrun writes has two more tables, which an older hushrun of the same schema sets
aside, as it does the tables ADR 0095 and 0096 added: a machine that goes back to 0.23 starts its
map again. Only Cargo's adapter stands down; the others plan as before, since their plans make no
build and cost little.

## Alternatives considered

- **A flag stored when a run stands down:** a verdict frozen at write time, which nothing would
  clear when the next change is small, and a second home for what the facts already say.
- **Predicting from `whole_ms` and the share of test files unchanged:** no time per test file, so
  a slow binary that changed and a fast one that didn't predict alike.

- **Hashing every file the reading read:** as slow as reading it again, the cost this removes.
- **Trusting the plan's reading without stamps:** a COMMAND whose build differs from the plan's,
  because something touched a source between them, would record what the plan saw, not what ran.
