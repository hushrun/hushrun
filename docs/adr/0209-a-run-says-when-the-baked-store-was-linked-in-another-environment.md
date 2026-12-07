# 0209. A run says when the baked store was linked in another environment

- **Status:** proposed; built
- **Date:** 2026-12-07
- **Rules:** B-64 changed (a line for linked outputs the store holds in another link environment);
  B-37, B-27, B-63 read
- **Read with:** [0098](0098-baked-stores.md),
  [0199](0199-a-glibc-patch-release-is-the-same-link.md),
  [0207](0207-the-folder-gcc-keeps-its-temporary-files-in-is-not-the-link.md)

## Context

A store baked in CI was read in several sandboxes. One reused 273 of 328 crates where the others
reused 316. In that sandbox `/usr/bin/cc` is clang 18, which links with gcc 14's start files
(`crtbeginS.o`, `crtendS.o`), where CI's gcc 13 links with its own: every build script and proc
macro has another link environment E (B-37), and their outputs really are other bytes. hushrun was
right not to reuse them. But all the run said was `build: 273 of 328 crates reused (273 from the
baked store), 55 built`, and finding the cause took a day of comparing key logs from both
machines.

What a run can read about the store's side when a linked output misses:

- **The hint** (opened with the first key, B-27) lists what to hash and keeps E's question (the
  driver as rustc named it, the line, its variables). It holds no digest and names no block
  (`key::ReadList`), so it can't say which block it came from or what that block's E was.
- **The block's description**, which holds E's list (`link_environment`, so that two links that
  disagree can be laid side by side, B-34), is inside its pack, sealed with a secret derived from
  the block's own second key (B-27). Only someone who computes that key can open it, and a miss
  means this machine computed another one. That is what "opening the sealed descriptions on the
  lookup path" would have meant: decrypting with a key the lookup doesn't have.
- **Reconstructing the store's key** by putting a row's E in place of this machine's doesn't work
  either. The second key also holds the driver's and `ld`'s search folders (`link.folders`) and
  every place a `-l` may be found in them (`link.files`). Those follow the GCC installation (gcc
  14's `…/gcc/x86_64-linux-gnu/14` against 13's), so they differ in exactly this case.
- **The rows** of `baked.json` (B-63), which the run copies into its index of the rows it may
  open (`baked-rows`), carry for each linked output the SHA-256 of its description's
  `link_environment` as JSON, written by a bake from a machine's store. A bake from a backend
  writes none.
- **This machine's own E**, which the lookup computes from the hint's question (B-37), list and
  digest.

So the store's E list can't be named on a miss without changing what is stored. But whether this
machine's E is one the store's linked outputs were linked in can be decided, and what links here
can be shown.

## Decision

1. **The wrapper notes a linked miss.** When a program's, a proc macro's or a build script's
   lookup, in a run that reads a baked store, followed hints that gave second keys and found no
   block (none in the run's store, none the baked store's rows hold, none a relay fetched), it
   appends one line to `link-misses/misses.jsonl` in the session's folder: the class and the row
   digest (`baked::row_link_environment`) of each known E those hints led to. It also writes E's
   list once per digest (`link-misses/<digest>.json`, written to a temporary file and linked into
   place, so a second compile never writes over the first's). A library, an unknown E and a reuse
   note nothing. One function does it (`link_misses::note`), called from the lookup's two final
   misses, after every decision.
2. **The run's end says it once.** `link_misses::line`, called by `Session::finish`, reads the
   run's index of rows once and keeps, per class, the E digests of the rows of that class. A noted
   compile counts when none of its E is among its class's digests. A class with no such row (a
   store baked from a backend, or one with none of that class) never counts. When any count, the
   run says one line after its summary:

   ```text
   hushrun: build: 31 build scripts and 12 proc macros compiled here: the baked store's were all linked in another link environment (C driver, linker, start files, C runtime) than this machine's, where cc loads libclang-cpp.so.18.1, libLLVM.so.18.1, … and runs /usr/bin/ld, with start files in /usr/lib/x86_64-linux-gnu and /usr/lib/gcc/x86_64-linux-gnu/14
   ```

   "Where …" is drawn from the E most of the counted compiles had: the driver as rustc named it,
   the first two libraries it loads that aren't the GNU C Library's (a clang loads its own), the
   program its dry run names (`collect2`, or the `ld` a clang runs), and the folders of the start
   files the line names. A person compares those with the baking machine's (its image, or the
   same words from a run there).
3. **One definition of the row's digest.** `baked::row_link_environment` is what a bake writes
   into a row and what the wrapper notes. A bake's own private copy of it is gone.
4. **Nothing decides by it.** No key, no reuse, nothing stored, uploaded or baked changes. The
   hint, the pack and `baked.json` keep their bytes.

## Consequences

- A reuse costs nothing more: the note is made only on a miss with candidates, in a run that
  reads a baked store. A miss costs a stat, one appended line and, for the first compile of each
  distinct E, one small file. The run's end reads the index whole once, about 400 bytes a row.
- The line is evidence, not an inference about one crate. Each counted compile has an E that no
  linked output of its class in the store has, so whatever block the store holds for that crate
  was linked in another one.
- It names this machine's side only. Naming the entry of E that differs would need the store's
  list, which needs either the block's key or a copy of the list outside the pack (in the hint or
  a row): a change to what is stored, uploaded and baked, which this ADR doesn't make.
- E holds the link's whole dry run, the line's flags among them (B-37). So if every row of a class
  came from links whose lines differ from this machine's for another reason than the machine, the
  line blames the environment for what was the line. Comparing per class keeps that rare: a
  class's links share their shape (build scripts link the standard library alone).
- A store baked from a backend says nothing here, since its rows carry no E. A backend's rows
  could carry it later; the line would then count those stores too, unchanged.

## Alternatives considered

- **Open the store's description on the miss** by computing its key with a row's E: the key also
  holds the driver's search folders and what lies in them, which differ when the GCC version
  differs, so the key isn't found. Where it was, a pack would be decrypted on the lookup's path
  for a diagnostic.
- **Keep E's list, or the second key's parts, in the hint or in `baked.json`'s rows**: that names
  the differing entry outright, but it changes every hint's and row's bytes, so every baked image
  and every hint uploaded. It is worth considering on its own, not as part of a message.
- **A line per crate**: 43 lines that say the same thing.
- **Point at the key log** (`HUSHRUN_BUILD_KEY_LOG`): it tells which part of two keys differs, but
  only with both machines' logs side by side, and only for someone who already suspects the
  link. That is the day this line saves.
