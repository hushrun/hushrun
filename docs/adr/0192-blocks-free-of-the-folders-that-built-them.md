# 0192. Blocks free of the folders that built them

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-8 changed (a root derived from another: cargo's profile folder), B-9 changed (a
  macro's debug map in a run that shares nothing), B-37 read (the loader paths a nested cargo
  inherits)
- **Relies on:** [0077](0077-portable-build-blocks.md), [0098](0098-baked-stores.md)

## Context

In three coding-agent sandboxes, on mdBook, 66 to 103 of about 300 crates still compiled with the
shared store or a baked store CI made, and every sandbox printed B-76's note: the store's blocks
bound to the folders of the CI job that built them are for `HOME=/home/runner (here …)`,
`CARGO_HOME=…`, `RUSTUP_HOME=…` and the checkout. The note lists every folder that differs; it
says nothing of which blocks, if any, depend on them. So we measured which compiles miss, and why.

mdBook at its `main`, built at checkout A with CI's folders (`HOME=/home/runner`,
`CARGO_HOME=/home/runner/.cargo`, `RUSTUP_HOME=/home/runner/.rustup`,
`/home/runner/_work/<name>/<name>`), baked from A's store, then built at checkout B with a
sandbox's (`/home/ubuntu`, `/usr/local/cargo`, `/usr/local/rustup`, `/agent/repos/<name>`), the
same toolchain (1.94.0) and the same system, audit off, with the key log of every compile on
both sides:

- **Linux** (Debian 12, arm64): 618 of A's 626 blocks were portable. B compiled 31 of clippy's
  330 crates and 8 of the test build's 296. No block was bound to a folder of the machine by
  what its outputs hold.
  - Clippy's 31 are every workspace member. Cargo hashes `RUSTC_WORKSPACE_WRAPPER`'s path into a
    workspace member's `-C metadata` (one checkout, the same wrapper at two paths: two values),
    and `cargo clippy` sets it to the `clippy-driver` beside itself in the toolchain, so each
    member's `-C metadata` holds the rustup home. That value changes the crate's hash and its
    symbols: another input, not a folder in an output.
  - The test build's 8: two build scripts and two proc macros that a cargo started by one of
    mdBook's tests compiled. `cargo test` runs a test with `LD_LIBRARY_PATH` holding
    `target/debug/deps`, `target/debug` and the toolchain's library folder; a cargo the test
    starts passes it on. A registry crate's compile runs in its package's folder, so the
    checkout is no root there, and `target/debug` was neither a root nor a base: the link
    environment was unknown (B-37), and the first key held the folder, and the home folder in
    it. They never left A, and B computed other keys. Two libraries that use those macros
    followed (`extern`), and two test programs bake their checkout (`tied`).
- **macOS**, in a run that shares nothing (no backend here): every build script and proc macro,
  63 blocks, was bound to the toolchain and the home folder: B-9 keeps their debug map in such a
  run, and the map named the standard library's objects by where this machine keeps the
  toolchain (hushrun's view without sources, under the home folder). B compiled 69 of 301
  (clippy's 31 members and 38 of those) and 29 of 275 (11 of those, and 18 programs, which B-21
  ties in a run that shares nothing).

What the sandboxes add: their images aren't CI's, so the link environment (B-37: the C driver,
`ld`, the start files and the C library, by content) differs, and every build script, proc macro
and program gets another key there. Measured with B on Ubuntu 24.04 over A's Debian bake, with
this ADR's changes: clippy compiled 76 of 330 (the 31 members, 37 build scripts, 8 proc macros),
about what Cursor's sandbox compiled (75 of 328), and the test build 29 of 296 (6 build scripts,
5 proc macros, 18 programs); no library. That is right: a build script linked against another C
library may not even start, and a dependent names a macro without its link environment (B-6), so
nothing past the linked outputs compiles again.

The tools considered, against what was measured:

- **More `--remap-path-prefix`** (the home folder, the rustup home, the toolchain, the target
  folder): rustc already writes the standard library as `/rustc/<commit>/…`, and B-9 remaps the
  cargo home, the workspace and `OUT_DIR`. No measured library holds another folder, so more
  remaps would change no key; and a remap reaches neither what a linker writes (the debug map),
  nor an `env!` value, nor a path a proc macro makes. Not added.
- **Rewriting paths when a block is put in place**: the dep-info and the messages are already
  written with this folder's paths (B-12); a build script's output is cargo's and never stored;
  a binary can't be rewritten without changing lengths, offsets and signatures. Not added.
- **Keys that name folders by role, not by text**: they do (B-8). What was missing was a folder
  that wasn't a root, and a link that named the toolchain.

## Decision

1. **Cargo's output folder for the profile is a root** (`profile-dir`): the folder above a
   compile's first `-L dependency=` folder when that one is named `deps`, as cargo lays out
   `target/debug` and `target/<triple>/debug`. Like every root it is replaced by its placeholder
   in keys and hints, searched for in outputs (where it finds nothing another root doesn't), and
   part of a tied block's place. So the loader paths a nested cargo inherits are rooted (B-37 can
   tell its link environment by content) and are the same text in every checkout. A folder it
   shares with a `CARGO_BIN_EXE_<name>` value keeps that name, so an integration test's keys are
   as they were. It is the one root derived from another, and only by cargo's own layout; a
   layout without `deps` (one folder per dependency) has none, as before.
2. **A macro's debug map names the standard library from its dependency folder.** On an Apple
   target, in a run that shares nothing, a proc macro and a build script keep their debug map, and
   their compile sees the toolchain through `<first dependency folder>/.hushrun/sysroot-<compiler>`,
   the link a movable program already gets beside its outputs (`compiler::sysroot_link`). The
   map's prefix (`-oso_prefix`) is that folder, so the map names the standard library's objects
   `.hushrun/sysroot-…/lib/rustlib/…`: no toolchain, rustup home or home folder, and the block is
   portable on the same terms as a run that shares makes it. A marker in the first key
   (`hushrun:standard-library-from-deps`) keeps a block of the old kind from being taken for one.
   It costs the file and line of a backtrace's frames inside the standard library's own objects,
   printed from such a build script or macro (`/rustc/<commit>/…`, a source no compile here sees);
   the crate's own frames keep theirs, and a run that shares drops the whole map already.
3. **What stays where it was built, and why** (B-24, unchanged):

   | Block | Kept by | Why it can't move |
   | --- | --- | --- |
   | A program or test that bakes its checkout (`env!("CARGO_MANIFEST_DIR")`, `CARGO_BIN_EXE_<name>`) | `tied` | It reads that folder when it runs: elsewhere it would read the building machine's files. |
   | A crate whose bytes hold the cargo home or the home folder (`env!("CARGO_MANIFEST_DIR")` in a registry crate, a path a build script wrote into generated code) | bound | The folder is used at run time; it is reused where that folder is the same text. |
   | Outputs that can't be searched (`-C lto`, `-C embed-bitcode=yes`) | `tied`, `unsearchable` | They may hold a folder no search saw. |
   | A program on macOS in a run that shares nothing | `tied` (B-21) | It keeps its debug map naming its objects by path; a run that shares gives it a bundle and moves it. |
   | Clippy's compile of a workspace member | another first key | Cargo's `-C metadata` holds the `clippy-driver` path, so the toolchain's place; reused only where the toolchain lies at the same path. |
   | A linked output on another system image | another second key | Another link environment (B-37) is another link. |

4. **No bake or server change.** `baked.json` is as it was. A bake from a machine's own store now
   carries the blocks that became portable; a CI bake carried them already, and its sandboxes now
   compute the same keys for them.

## Consequences

- Measured as above, audit off, `HUSHRUN_BUILD_LOWER` on A's bake:
  - Linux: the test build at B reused 294 of 296 (288 before), compiling only the two test
    programs that bake their checkout; clippy reused 299 of 330, as before.
  - macOS, sharing nothing: clippy at B reused 269 of 301 (232 before), the test build 256 of
    275 (246 before); left are clippy's 31 members, one build script that links a system
    library (`read-in-shared-folder`, which only CI may send), and the test programs B-21 ties.
- Keys change once for the compiles that name the profile's folder, for tied blocks (whose place
  lists every root), and for Apple proc macros and build scripts in runs that share nothing: those
  compile once more and are stored again.
- Clippy's workspace members stay the largest share in a sandbox whose toolchain lies elsewhere
  than CI's. Cargo hashing the wrapper's content, or a stable name for it, instead of its path
  would free them; a sandbox can also install the toolchain at CI's path (its real path: cargo
  takes the driver's path from the running `cargo-clippy`, links resolved).
- B-76's note still names every folder that differs, though only the blocks of the table above
  depend on them; saying which would need `baked.json` to say which blocks are bound, a schema
  change for another time.
