# 0200. Clippy's driver under one name on every machine

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-161 changed (the driver's path cargo hashes); relies on B-2, B-17
- **Relies on:** [0080](0080-a-test-as-the-unit.md) (programs on COMMAND's `PATH`),
  [0112](0112-rust-doctests-checks-and-clippy.md) (clippy's driver),
  [0192](0192-blocks-free-of-the-folders-that-built-them.md)

## Context

[ADR 0192] left one kind of block bound to a machine: clippy's compile of a workspace member.
Measured in three sandboxes, a toolchain at another path than CI's (`/home/runner/.rustup`,
`/usr/local/rustup`, `/opt/rustup`) made every member compile again under `cargo clippy`, with the
same toolchain: 31 of the 75 compiles one sandbox still made, and nearly all of the 32 of 328
another made.

How the path gets in:

- `cargo-clippy` starts `$CARGO check` (or `fix`) with `RUSTC_WORKSPACE_WRAPPER` set to the
  `clippy-driver` beside its own executable: `env::current_exe().with_file_name("clippy-driver")`
  (clippy 0.1.94 and 0.1.100, `src/tools/clippy/src/main.rs`, `ClippyCmd::path` and
  `ClippyCmd::into_std_cmd`). `current_exe` resolves links on Linux (`/proc/self/exe`), and rustup
  starts the toolchain's own `cargo-clippy`, so the value is where the toolchain really lies.
- Cargo reads the variable as text, made absolute against its working folder and never resolved
  (cargo 0.95, `src/cargo/util/context/mod.rs`, `maybe_get_tool`), and for a unit whose package is
  a workspace member hashes that `PathBuf` into the hasher both `-C metadata` and
  `-C extra-filename` come from: `if build_runner.bcx.ws.is_member(&unit.pkg) { if let Some(path)
  = &build_runner.bcx.rustc().workspace_wrapper { path.hash(&mut shared_hasher); } }` (cargo 0.95,
  `src/cargo/core/compiler/build_runner/compilation_files.rs`, `compute_metadata`; the same in
  cargo 0.101, the current stable, `src/compiler/build_runner/compilation_files.rs`). Its comment
  says why: "This ensures that the clippy artifacts are separate from the `check` ones."
- A member's metadata then enters each member that depends on it, and hushrun's first key holds
  `-C metadata` and `-C extra-filename` as rustc's arguments. The driver itself is keyed by its
  bytes (B-161), never by its path, so the metadata is the only place the toolchain's path is.

### The options

**(a) Key a member with the metadata normalised, and rename what is put in place.** Not sound:

- hushrun sees only the hash. Cargo mixes the wrapper's path into one SipHash with the package's
  id, features, profile, mode, target kind, the dependencies' metadata and more; nothing can take
  the path back out, and recomputing the hash would mean recomputing cargo's unit graph.
- Leaving `-C metadata` out of the key is wrong on its own terms: it is what tells apart two
  compiles whose arguments otherwise match (one crate built for the host and for the target on the
  same triple, say). Two such compiles would share a block, and the graph would hold two crates
  with one `StableCrateId`, which rustc refuses.
- What a block's outputs hold depends on it. rustc derives the crate's `StableCrateId` from
  `-C metadata` (`rustc_span::def_id::StableCrateId::new`) and writes it and `-C extra-filename`
  into the `.rmeta`'s root (`rustc_metadata::rmeta::CrateRoot`: `extra_filename`,
  `stable_crate_id`); the crate's hash (SVH) holds the `StableCrateId` too
  (`rustc_middle::hir::map::crate_hash`). A dependent records each dependency's SVH and
  `extra_filename`, and finds a dependency of a dependency, which `--extern` doesn't name, by
  `lib<name><extra_filename>` with that SVH (`rustc_metadata::locator`, `exact_paths` empty when a
  hash is given). A block put in place under this machine's file name would carry the building
  machine's `StableCrateId` and `extra_filename`: the outputs would not be what this machine's
  compile writes, and a crate compiled here next to one put in place would find its dependency's
  file by another name.

**(b) Give cargo a path that is the same text everywhere.** Sound, and built (below). The driver
that runs is the same file; only the text cargo hashes changes, and it still differs from a plain
`cargo check`'s (no wrapper) and between two drivers, which is what cargo's hash is there for.

**(c) Install the toolchain at CI's path.** Works and needs nothing of hushrun, but every sandbox
image would have to match CI's folders, and a person's machine never does. Left to the person.

Checked on clippy's side: a `clippy-driver` started through a link finds `librustc_driver` by its
`@loader_path/../lib` (macOS: dyld resolves the main program's links; Linux: glibc's `$ORIGIN`
comes from `/proc/self/exe`, resolved) and its sysroot from where that library is, so it runs as
from the toolchain (`clippy-driver rustc --print sysroot` through a link names the toolchain).
`cargo-clippy` itself can't be moved: on Linux `current_exe` resolves a link, and a copy would
need the toolchain's `lib` beside it. But it starts `$CARGO`, which is the lever.

## Decision

1. **hushrun's `cargo-clippy` on COMMAND's `PATH`.** In a run whose COMMAND gets hushrun's
   wrapper (B-2), on Unix, in a folder with a `Cargo.toml` at or above it, the session's folder of
   programs (ADR 0080's `programs`, with its marker) holds `cargo-clippy` and comes first on
   `PATH`. Cargo looks for `cargo-clippy` on `PATH`, with its own home's `bin` first only when that
   isn't on `PATH` already, and rustup adds its home's `bin` only when it is missing (rustup 1.29,
   `env_var::insert_path`), so the program is found where the toolchain's would have been.
2. **Started by cargo, it starts the real one.** The first `cargo-clippy` on `PATH` as COMMAND had
   it, past folders of programs, with `CARGO` naming hushrun's program and `HUSHRUN_CLIPPY_CARGO`
   the cargo that started it (`CARGO`, else `cargo`).
3. **Started by the real one as its cargo, it starts that cargo**, in its own place (`exec`), with
   `CARGO` and `HUSHRUN_CLIPPY_CARGO` as they were before step 2 and `RUSTC_WORKSPACE_WRAPPER`
   replaced by `/tmp/hushrun-clippy-<the first 32 hexadecimal digits of the driver's
   SHA-256>/clippy-driver`: a link to the driver's resolved path. The digest is read once per
   install, through B-161's memo in the store's compiler memos.
4. **The link is this user's alone.** Its folder is made with mode `0700`, or used only when it is
   a folder (not a link) owned by this user that neither its group nor others can write to; the
   link is made under a temporary name and renamed over the old one. So no one else can point it
   elsewhere between its check and the driver's start, and two toolchains with the same driver at
   two places, used at once, only point it at identical bytes in turn.
5. **Any doubt leaves cargo-clippy's value.** A wrapper that isn't a `clippy-driver`, a driver that
   can't be read, a folder that can't be made or isn't as above: the variable stays as
   `cargo-clippy` set it, and the members are keyed as before. Nothing is ever reused wrongly by
   this: the path is in no key but through cargo's metadata, and the driver is keyed by its bytes.

`/tmp` is the one folder whose name is the same on every Unix machine and that a user can write
to; `TMPDIR` and the store are not the same text in two places.

## Consequences

- Measured on this Mac, mdBook at its `main`, a run that shares nothing, audit off
  (`HUSHRUN_BUILD_AUDIT=none`): the same 1.94.0 toolchain cloned into two rustup homes (A and B),
  `cargo clippy --all-targets` at checkout A with toolchain A, then at checkout B with toolchain
  B, one store:
  - before: B reused 261 of 276, compiling 15: the 14 compiles of the 12 workspace members
    (libraries, the binary, two examples, the test suite) and `font-awesome-as-a-crate`.
  - after: B reused 266 of 276, compiling 10: `font-awesome-as-a-crate` and the 9 member compiles
    that depend on it through `mdbook-html`. The 5 other members (`mdbook-core`,
    `mdbook-markdown`, `mdbook-preprocessor`, `mdbook-renderer`, `mdbook-summary`) are reused.
  - control, before the change, checkout B with toolchain A (the same path): the same 10. So the
    toolchain's place now costs nothing. The 10 are mdBook's own: `font-awesome-as-a-crate`
    0.3.1's build script writes its match arms in a `HashMap`'s order, so its generated source
    differs in every build (same bytes, sorted), and everything above it compiles again.
- Cost: a no-op `cargo clippy` took 196 to 207 ms through hushrun's program and 180 to 184 ms
  without (debug build of hushrun): two more starts of hushrun and `/bin/sh` per `cargo clippy`.
  The driver is read once per install, as B-161 already reads it.
- Keys change once for every member's clippy compile, here and in CI: those compile once more and
  are stored again, then match across machines with the same driver.
- A plain `cargo clippy` outside a run gives cargo the toolchain's path, so its members get other
  file names in the target folder than in a run: both sets stay, and neither recompiles the other.
- Build scripts of members see the link in `RUSTC_WORKSPACE_WRAPPER`, as cargo passes it on; it
  starts the same driver for as long as `/tmp` keeps it, and every `cargo clippy` in a run checks
  it again.
- Windows is unchanged (no links there); a `cargo` that finds another `cargo-clippy` first (its
  home's `bin` ahead of hushrun's folder) is unchanged too.

[ADR 0192]: 0192-blocks-free-of-the-folders-that-built-them.md
