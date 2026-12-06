# 0206. The folder gcc keeps its temporary files in is not the link

- **Status:** proposed; built
- **Date:** 2026-12-06
- **Rules:** B-37 changed (gcc's temporary files in the dry run's text)
- **Relies on:** [0199](0199-a-glibc-patch-release-is-the-same-link.md)

## Context

A store baked on a CI runner's image (Ubuntu 24.04.5, gcc 13.3.0-6ubuntu2~24.04.1, glibc
2.39-0ubuntu8.12) was pulled into three coding-agent sandboxes, mdBook, hushrun 0.25.2. After an
edit to `mdbook-core`, clippy reused 308 of 328 crates in two of them: the 20 that compiled are
`mdbook-core`, what depends on it and `font-awesome-as-a-crate` (whose build script writes its
output in `HashMap` order). In the third it reused 265 and compiled 63. That sandbox differs from
CI in its glibc's patch build (8.9), its user, its home, cargo and rustup homes and checkout, and
`TERM`, `NO_COLOR` and `FORCE_COLOR`, and ADR 0199 had already made the glibc patch build the same
link.

Measured in linux/amd64 containers built from the CI runner's own image, the baked store read with
`HUSHRUN_BUILD_LOWER` and `HUSHRUN_BUILD_LOWER_UNTRUSTED=1`, the audit off, no backend, the same
edit, with `HUSHRUN_BUILD_KEY_LOG`:

| The container | clippy, reused of 328 |
| --- | --- |
| CI's user, folders and glibc | 308 (20 built) |
| glibc 8.9, user `ubuntu`, `/home/ubuntu`, `/usr/local/cargo`, `/usr/local/rustup`, checkout `/agent/repos/…`, `TERM=dumb`, `NO_COLOR`, `FORCE_COLOR` | 308 (20 built) |
| the same, with `TMPDIR=/tmp/agent-tmp` | **265 (63 built)** |

With `TMPDIR` alone set to a folder other than `/tmp`, the 43 more are every build script (31)
and every proc macro (12) of the build, and nothing else: each found its hint, and its second key
differed in one part, the link environment E (B-37), and in one entry of E, the C driver's dry
run. gcc names its temporary files in `TMPDIR` (libiberty's `choose_tmpdir`: `TMPDIR`, `TMP`,
`TEMP`, then `/tmp`), and does so in a dry run too:

```text
/usr/libexec/gcc/x86_64-linux-gnu/13/collect2 … "-plugin-opt=-fresolution=/tmp/agent-tmp/cc9ATJJs.res" …
```

B-37 hashes the dry run's whole text with gcc's temporary file names made fixed
(`ccXXXXXX.res`), but the folder before the name was kept as it was. So a machine whose `TMPDIR`
is another folder has another E for every linked output, at its links and at its lookups alike (a
lookup runs the dry run on this machine, from the line the hint kept). Nothing that depends on a
build script or a proc macro compiled again, since a dependent names a proc macro by what it was
built from and a build script's output is keyed by what it wrote, so the cost was those 43
compiles in every sandbox that sets `TMPDIR`, as many do (a per-user or per-session folder).

The file is gcc's own: the resolution file the LTO plugin would write, for a link without inputs
not even made. The link reads nothing from that folder that decides its bytes; rustc's own
temporary folder lies in the output folder (`{hushrun:out-dir}/rustcXXXXXX`), which B-8's roots
already replace.

## Decision

1. **gcc's temporary files are written in `/tmp` in E's text, whatever absolute folder holds
   them.** Where the dry run names a file `ccXXXXXX.` (six letters or digits, a dot), the
   absolute folder before it, from the last space, `=`, `,` or quote, is written `/tmp`, as the
   name is written `ccXXXXXX` already. One function does it (`linkenv::fixed_temporary`), for
   the text E hashes at a link and at a lookup.
2. **`/tmp`, not a placeholder.** A machine with `TMPDIR` unset or `/tmp` has the E it had, so no
   store and no baked store loses a block to this change.
3. **Nothing else of the text changes.** A folder that isn't absolute where it starts (`-Tlib/…`)
   is left as it is; rustc's temporary folder stays as B-37 and B-8 write it.

## Consequences

- Measured in the same containers with a hushrun built from this change: over the same baked
  store, the sandbox's shape with `TMPDIR=/tmp/agent-tmp` reused every build script and proc
  macro, each with the key it had where it was baked. Over a store that build baked in CI's
  shape, CI's shape and the sandbox's (with `TMPDIR` set and a terminal on standard input)
  each reused 307 of 328, the same 21 compiling (the 20 above, and `shlex`, which B-24 kept on
  the baking machine for a value no proof had cleared without a backend).
- An E computed where `TMPDIR` is unset or `/tmp` is the same as before: nothing is rebuilt by
  the update where it isn't set.
- A `TMPDIR` whose path holds a space, gcc quotes the whole word: the folder is cut at the space,
  so such a machine keeps another E than CI's (as every machine had before), never a wrong one.
- If gcc ever read a file from that folder that decides what the link writes, two machines
  would share an E that their links don't: the audit (B-16) compares the bytes of a reused block
  with a fresh link, and suspends the key.

## Alternatives considered

- **The link's `TMPDIR` as a root or a base (B-8)**: a lookup runs this machine's dry run, whose
  gcc names this machine's folder, while the hint's line names the linking machine's; and a
  `TMPDIR` inside a checkout would make a root inside a root. Writing the one file gcc invents
  is narrower.
- **A placeholder (`{hushrun:temporary}`)**: the same reuse between machines, but every E changes
  once, everywhere, for nothing gained.
- **Running the dry run with `TMPDIR` unset**: the dry run must see the link's own variables
  (`SDKROOT` reaches it on macOS), and a driver that reads `TMPDIR` for anything else would then
  be asked another question than the link's.
