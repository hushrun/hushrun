# 0206. A baked store's word is waited for by the first compile that needs it

- **Status:** proposed; built
- **Date:** 2026-12-06
- **Rules:** B-63 changed (when a run checks its baked store, and who waits for it); B-64, B-26
  read
- **Amends:** [0098](0098-baked-stores.md) decision 4 ("as the run's check begins, before COMMAND
  starts, the relay waits for `open` and looks every pack up")
- **Read with:** [0144](0144-no-time-limit-decides-what-a-build-reuses.md),
  [0202](0202-reads-from-a-sandbox-whose-network-adds-the-credential.md)

## Context

In an agent sandbox benchmark on mdBook (0.25.2, a baked store of 599 blocks pulled into
`HUSHRUN_BUILD_LOWER`, the org sharing), the first check of a changed commit is `hushrun run
--scope code fmt -- cargo fmt --all -- --check`. `cargo fmt` compiles nothing and takes 0.2 to
0.7 s alone; under hushrun it took 2.0 to 2.5 s in sandboxes holding an agent token, and 8.5 s in
Claude Code on the web, whose network adds the credential (`HUSHRUN_AUTH=proxy`) and makes every
request slower. The run printed the baked store's note (`the baked store: its blocks bound to the
folders of the CI job that built them are for …: they compile here`), which only the store's
decision says.

The relay itself never held COMMAND back: it sends the check's `open` in the background, and a
wrapper's question waits for it (B-26, ADR 0144). The baked store did. Before COMMAND,
`build_session::give_lower` asked the relay to check the store (`Relay::check_baked`), and that
waited for:

1. the check's `open`;
2. the lookups of every row of the store, without fetching, a few hundred addresses a request,
   eight at once;
3. then an `open` for each part of each check the store names, one after another, to learn
   whether its manifest was replaced.

Three round trips at least, before a command that never asks for a block. The fake backend
reproduces it: with `open` answering after 10 s, `sh -c 'exit 0'` in a sandbox whose network adds
the credential took 20.3 s, the check's `open` and then the part's, and said the same note.

What the wait protected is real: the server's word on the store is its evidence (B-63), and a
compile that reads the store before the word would reuse what nobody vouched for, or skip what
the server vouches for. But only a reader of the store needs it: the `rustc` wrapper, the Go
cache program, the C and C++ launcher, the TypeScript helper and the Xcode service, at the moment
they look in it. They all read it through three methods of `session::Current` (`lower_for`,
`reuse_pick`, `may_reuse`), and they all already talk to the relay, whose answers may take as long
as the backend does (heartbeats, ADR 0144).

## Decision

1. **With a relay, the relay decides the baked store off COMMAND's path.** `give_lower` gathers
   what decides it (`LowerDecision`: the run's variables, the store named, the run's store and
   session folder, repository, folder, Go's platform, the signers, CI or not) and hands the
   decision to the relay (`Relay::decide_lower`), which makes it on a thread of its own: the same
   check (`check_baked`), the person's say-so asked of its authority (`writes_trusted`), the state
   (`lower_state_signed`), and the rows the run may open (`session::settle_lower`, the one
   definition `Session::set_lower` settles a state by too). COMMAND starts at once. A run with no
   relay asks no backend, and decides before COMMAND as before.
2. **The signature is checked before COMMAND.** It is offline (B-67): its hint files go in the
   session's folder while the run owns it, and why a signature isn't evidence is said in every
   run, whether or not anything reads the store. The decision takes the checked signature.
3. **One home each side.** In `session.json` the store is an `Underneath`: `none`, `reads` (decided
   as the run began) or `ask_relay` with the check's run id. In the relay it is the check's
   `Lowering`: `NotAsked`, `Deciding`, `Decided(reading)`, moved out of `Deciding` in one place
   (`Relay::lower_decided`), for its own check only. `give_lower` starts the decision first and
   writes `ask_relay` with the run id it gets; a relay that serves no check is a line, and a
   session that can't be written gives the decision up (`Relay::cancel_lower`).
4. **Nothing of the decision reaches the run before its check is known to be on.** The decision
   changes nothing as it goes: `check_baked` records no lookup (`Relay::lookup_asked` asks,
   `Relay::record_lookup` records), writes no replaced mark and says no line, and the rows go into
   an index in a folder of its own in the store's `tmp/` (`baked::Scratch`, removed when the
   decision goes, swept a day after a crash). What it found (`LowerDecided`: the reading, the
   lines, the replaced mark to write, the lookups' answers) is published under the relay's lock,
   only if its check is still the relay's and still deciding: the lookups recorded (what was found,
   failures counted toward a rest), the mark written, the index moved into the session's folder by
   a rename, which creates nothing, and the lines said. The check's end takes the check under the
   same lock before the session's folder goes, so a publication comes wholly before it or not at
   all: a decision that ends after its check leaves no file, no mark, no count and no line.
5. **The first reader that needs the store waits for it there, through its own client.**
   `Current::reading`, which `lower_for`, `reuse_pick` and `may_reuse` call, settles `ask_relay` by
   asking the relay `lower` for its check's run, once per process, keeping the answer (a
   `OnceLock`, so the Go cache program's threads ask once). Each reader asks through the client it
   asks everything else with, its wait and its mark of a relay that failed included: the launcher
   and the TypeScript helper through `cc::share::ask` (`cc-relay-down`, and a test's
   `HUSHRUN_CC_RELAY_WAIT_MS`), the Go cache program and the Xcode service through theirs, the
   wrapper through its port. The relay answers once the decision is made, with heartbeats until
   then: a compile waits as long as the backend takes, as it waited before COMMAND (ADR 0144, no
   time limit). Another check's question gets no store. A relay that can't be asked or answers
   anything else is no store read: nothing is reused from it, the compile runs, and the reader's
   mark is set, so a frozen relay costs a build one wait.
6. **Every path leaves `Deciding`.** The decision's thread publishes through a guard dropped on
   every end; a panic or a thread that can't start publishes no store, with the line `build: the
   baked store isn't read in this run: its check with the backend stopped before it decided`.
7. **Its lines are said when it was made in time.** The decision's lines (its notes, a newer
   manifest at its source, an index that couldn't be written, a panic) are said when its check is
   on as it ends. One still under way when the check ends says nothing: no reader needed it, and
   what it would have said is about a store nothing read. So a `cargo fmt` no longer says the
   baked store's note; a build still does.

## Why this is safe

- **Same decision, same inputs.** The code that decides is the code that decided, moved, with
  the same inputs gathered before COMMAND; only when it runs changed. The server's word is still
  per block, still for the very bytes of `baked.json` read, still waited for without a time limit.
- **Nothing is reused before the word.** Every reader of the store goes through
  `Current::reading`, which blocks on the decision; there is no path to the store's rows but the
  index the decision publishes.
- **A decision nobody waits for leaves nothing.** Until its publication it has written only its
  own folder in the store's `tmp/`; a publication refused for a check that ended removes that
  folder, so the session's folder the run's end removed stays removed, and no mark, count or line
  of it reaches the run.
- **A failed or slow `open` behaves as it did for a compile.** `check_baked` fails or waits as
  before; the compile that needs the store waits on the relay meanwhile, and a failure is the same
  "no answer" state, read the same way.
- **Sharing is decided as before.** `open` still goes as the check begins; what it answers, and
  what a run with `open_decides` waits for (whether it has a session at all, ADR 0202), are
  unchanged.

## Consequences

- With `open` answering after 10 s on the fake backend, a command that compiles nothing takes
  0.21 s instead of 20.3 s; a build with `open` answering after 2 s reuses both crates from the
  baked store, its first compile waiting the 4 s of the two `open`s inside cargo.
- In the benchmark's sandboxes, `cargo fmt` should lose the store's whole check: roughly the
  difference between 8.5 s and the results lookup in Claude Code on the web, and most of the
  1.5 to 2 s in the others. A build loses nothing and gains the overlap of the check with cargo's
  own start (its fresh units, build scripts that compile no crate of the store).
- A run whose results lookup was given up (`open_decides`) still waits for `open` before COMMAND:
  whether it has a session at all, and so what COMMAND's environment holds, is that answer's. Not
  waiting there would need every reader to pass through a session that turns out not to exist,
  and is left for its own change.
- A wrapper of a run with a relay pays one local request to the relay, once per process, the
  first time it looks in the baked store.

## Alternatives considered

- **Rewrite `session.json` from the decision's thread.** The file is the main thread's to write
  (`set_share`, `set_unreached`, `set_stub`), whole, and a second writer would race it; readers
  would also have to poll a file, with nothing to tell a slow decision from a dead parent. The
  relay's socket already carries heartbeats for exactly that.
- **Settle the store in `session::current`, at every wrapper's start.** It would make cargo's
  probes (`rustc -vV`, `--print`) and every compile that never looks in the store wait too.
- **Answer the rows over the socket.** The rows are already the session's index, written once by
  the decision; the answer carries the reading alone (small: `openable` is never serialized).
- **Keep the check before COMMAND but bound it.** A time limit would make what is reused depend
  on the network's speed, which ADR 0144 rules out.
