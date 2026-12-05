# 0199. A glibc patch release is the same link

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-37 changed (a shared library of the GNU C Library by its interface and release),
  B-6 changed (the C runtime's places leave the key where E is known)
- **Relies on:** [0192](0192-blocks-free-of-the-folders-that-built-them.md)

## Context

A baked store built on a self-hosted runner's image (Ubuntu 24.04.5, gcc 13.3.0-6ubuntu2~24.04.1,
GNU ld 2.42, glibc 2.39-0ubuntu8.12) was pulled into two coding-agent sandboxes, mdBook, hushrun
0.25.1. In one, clippy reused 296 of 328 crates, the 31 workspace members and one more compiling
(ADR 0192 says why the members do). In the other, whose image has the same gcc and ld but glibc
**2.39-0ubuntu8.9**, clippy reused 253 of 328: the 31 members, about 37 build scripts and 8 proc
macros compiled, and the test build reused 234 of 296.

B-37 keys every linked output (a program, a build script, a proc macro) by E, the link
environment by content: the C driver, `ld`, every shared library those load, the start files
and the C library, each by SHA-256. B-6 keys the C runtime's places (`-lc`, `-lm`, … and what
their scripts name) by SHA-256 too. An Ubuntu security update of `libc6` rewrites `libc.so.6` and
the loader, so every build script and proc macro gets another key, though the update keeps the
2.39 ABI. A dependent names a macro without E (B-6), so nothing past the linked outputs compiled
again; but each of those compiles in every sandbox whose image is a security update apart from
CI's, as an image built a few weeks before or after CI's is.

What differs, measured: two `ubuntu:24.04` images (linux/amd64) with the same packages but
`libc6`, `libc6-dev`, `libc-dev-bin` and `libc-bin`, one at 2.39-0ubuntu8.12 and one at 8.9
(the package's changelog has none between them; 8.12 fixes seven CVEs in six places: `fopen`'s
`ccs=` handling, the resolver's search list, `$ORIGIN` in setuid programs, `nscd`, a power8
`strncasecmp`, gettext's `LANGUAGE`):

- Of the 786 files `libc6` and `libc6-dev` install, 276 differ: every shared library (`libc.so.6`,
  the loader `ld-linux-x86-64.so.2`, `libm.so.6`, the `gconv` modules, …) and the static
  `libc.a`. The start files (`crt1.o`, `Scrt1.o`, `crti.o`, `crtn.o`, …), `libc_nonshared.a`,
  every other static library and the linker scripts (`libc.so`, `libm.so`) are the same bytes.
- `libc.so.6`'s dynamic symbols are the same 3156 by name, version, binding, type, visibility,
  section and, for every object, size; only one function's size differs (`_IO_file_fopen`, 1885
  and 1920 bytes: the `ccs=` fix). The versions it defines and needs, its `DT_NEEDED` and
  `DT_SONAME`, and its banner's release (`stable release version 2.39.`) are the same; the banner's
  distribution words are not (`Ubuntu GLIBC 2.39-0ubuntu8.12`). `libm.so.6` and the loader:
  the same interface, other code.
- The same objects linked in each image gave **the same bytes**: a proc macro and a build script
  by rustc 1.94 (which links with `rust-lld` on x86-64 Linux), and a C program that calls and takes
  the address of `_IO_file_fopen` and copies `stdout`, as PIE and as non-PIE, each with GNU `ld`
  2.42 and with `rust-lld`. Both linkers write a reference to a shared library's function with size
  0, also as a canonical PLT entry; `stdout`'s copy takes its size (8) from the library.
- In E, as the old rule hashed it, about 60 of a build script's 100 entries differ, all of them
  glibc's shared libraries: `libc.so.6`, `libm.so.6`, `libpthread.so.0`, `librt.so.1`,
  `libdl.so.2` and the loader as each program on the way loads them (the driver, `collect2`, `ld`,
  the plugin, `rust-lld` and the toolchain's tools), each program's loader (`interpreter`), the
  loader the dry run names (`-dynamic-linker /lib64/ld-linux-x86-64.so.2`), and what the scripts
  `-lc` and `-lm` find name (`libc.so.6`, `libm.so.6`, `libmvec.so.1`, the loader). The dry run's
  text, the driver, `ld`, `rust-lld`, the start files, `libc_nonshared.a` and the scripts are the
  same. Over the 55 build scripts, proc macros and programs both stores held with other keys, the
  differing entries were these and no other.
- B-6's C runtime places (every place `-lc`, `-lm`, … could be found in, present or absent, by
  SHA-256) differ too: in `libc.so.6` and the loader, and in the static `libc.a`, which lies
  beside `libc.so` and which a dynamic link never reads. With E alone changed (below), every one
  of those keys still differed through this part: clippy reused 250 of 328.

So a patch release changes nothing a link writes. What can change a build script's or a proc
macro's behaviour or loadability, from the link environment?

- **What is copied into the output**: the start files, `libc_nonshared.a`, `libgcc.a`, a static
  `libc.a`. Their bytes are the output's bytes. Kept by SHA-256; they were the same here.
- **What the linker reads from a shared library it links against**: which symbols it defines, at
  which version, of which binding, type and visibility, whether a version is hidden (the default
  version decides which one a reference records), the `DT_SONAME` it records as `DT_NEEDED`, the
  libraries it needs (checked for undefined symbols), and, for a copy relocation, an object's size
  and alignment. Not a function's code, size or address. This decides the output's bytes and
  whether it loads: an output records only versions the library defines, so it loads against any
  library of the same interface.
- **How the programs on the way behave**: the driver, `ld`, `rust-lld` and the plugin are in E by
  content. The C library they load is code they call; two patch releases of one release give a
  linker program the same answers but where a bug was fixed. E already rests on that: one
  `libc.so.6` runs different `memcpy`, `strlen` and `strcmp` code on two CPUs (IFUNC picks one as
  it loads), and bugs have been specific to one of them, and E never held the CPU.
- **At run time** a build script and a proc macro load the machine's own C library, whatever E
  says: a block reused here runs against this machine's `libc.so.6` as one built here does.

A patch release can, in principle, change the result a C library function gives a linker
program, and so the bytes it writes: a fix that changes what `qsort` does with equal elements, for
one. That is no more a reason to hold a library by its bytes than the CPU is, and it is what the
audit (B-16) compares: it compiles a reused block again and compares the bytes.

## Decision

1. **A shared library of the GNU C Library is in E by its interface and release.** One that
   defines a version named `GLIBC_` and a digit is in E, wherever it is met (loaded by a program on
   the way, a program's loader, found by a `-l` or a script), by the digest of: its ELF header
   (class, byte order, OS ABI and its version, type, machine, flags); the release its banner names
   after `release version `, without the distribution's words before it; its `DT_NEEDED`,
   `DT_SONAME`, `DT_RPATH`, `DT_RUNPATH`, `DT_FLAGS` and `DT_FLAGS_1`; the versions it defines and
   those it needs; the digest of its `.note.gnu.property` and processor attributes; and each
   dynamic symbol by name, version, hidden or not, binding and type, visibility, and undefined,
   absolute, common or defined, with an object's, thread-local's or common symbol's size and an
   object's or thread-local's alignment as a linker derives it for a copy. Never an address or a
   function's size. The entry says so (`by`: `glibc-interface`). One function computes it
   (`linkenv::c_library_identity`), remembered per process by path and stat.
2. **B-6's C runtime places leave the key where E is known.** E already holds, for each name of
   the C runtime, the file `ld` takes (`.so` before `.a` while the link is dynamic), with what its
   scripts name, found again at every link and lookup, never remembered (B-37). A place `ld`
   doesn't take decides nothing; a file appearing earlier in the search changes E. The places
   stay in the hint, which B-11 checks, and in the key where E is unknown, as before.
3. **Everything else stays by SHA-256**: the start files, `libc_nonshared.a`, `libc.a`, the
   compiler runtime, the driver, `ld`, `rust-lld`, the plugin, and every shared library that
   defines no `GLIBC_` version (`libgcc_s.so.1`, `libz`, `libLLVM`, musl's `libc.so`, which defines
   no versions). On Apple's targets E is as it was: the SDK's `.tbd` stubs are the interface
   already, and `SDKSettings.json`, `SystemVersion.plist` and the `-platform_version` stay.
4. **No new form for E.** An entry without `by` serializes as before, so a link that meets no
   glibc library (macOS, musl) keeps its E. Every linked output whose E is known gets a new key
   once, since the C runtime's places leave it (on macOS, `-lSystem`'s); no block schema changes.

## Consequences

- Measured in the two images above, mdBook at the fixture's commit, rustc 1.94.0, the same folders
  in both, build reuse on, no backend: the 8.12 image ran clippy and the test build and baked its
  store (`hushrun build bake --out`); the 8.9 image ran them again over it
  (`HUSHRUN_BUILD_LOWER`, `HUSHRUN_BUILD_LOWER_UNTRUSTED=1`), with the key log on:

  | 8.9 image over the 8.12 bake | before | after |
  | --- | --- | --- |
  | clippy, reused of 328 | 248 (80 built) | 285 (43 built) |
  | test build, reused of 271 | 212 (59 built) | 233 (38 built) |
  | blocks made that the 8.12 store lacks | 84: 35 build scripts, 15 proc macros, 17 programs, 17 libraries | 25: 17 libraries, 8 programs |

  After, every build script and proc macro has the key it has in the 8.12 image. Of the 81
  compiles that weren't reused, 54 are audits (B-16 picks one in ten first reuses from a store
  accepted unverified), and none of them found other bytes; 25 follow from another cause, a file
  `font-awesome-as-a-crate`'s build script writes differently in the two containers
  (`fontawesome.rs`), which changes that library and the workspace crates that use it; 2 are
  `shlex`, which read a variable its key doesn't hold (`DEBIAN_FRONTEND`, which the images set) and
  so never left the 8.12 machine (`unkeyed-value`).
- With every reuse audited (`HUSHRUN_BUILD_AUDIT=every`) in the 8.9 image, each of the 572 compiles
  whose block the 8.12 bake held (35 build scripts, 15 proc macros, 9 programs, 513 libraries)
  compiled and linked again and was compared byte for byte with the baked block: none differed.
- A glibc release (2.39 to 2.40), a symbol added or removed, a version, an object resized, or a
  library that isn't glibc's still gives another key, as do the start files and the static
  archives by their bytes.
- Reading the interface costs about 1 ms for Ubuntu 24.04's `libc.so.6` (3156 symbols), once per
  process for each library and stat, at each link and lookup.
- If a patch release ever changed what a linker program writes, the audit (B-16) finds it: the
  same E with other bytes, which serves this machine's own link and suspends the key.

## Alternatives considered

- **The glibc version alone** (`gnu_get_libc_version`, or the highest `GLIBC_2.x` the library
  defines): blind to a distribution's patch that changes the interface (an object's size, a
  symbol taken away), which a linker would write differently. The interface is what the linker
  reads, so it is keyed; the release is kept beside it for the programs that load the library.
- **The banner with the distribution's patch level** (`Ubuntu GLIBC 2.39-0ubuntu8.12`): that is
  the SHA-256 again in other words, and would change nothing here.
- **Version strings for the driver and `ld`** in place of their bytes: they were the same bytes
  here, so nothing would be gained, and a rebuilt `ld` with the same version text (a distribution's
  patch, a local build) would be taken for the same program. Kept by content.
- **Every shared library by its interface**, not only glibc's: sound for what a linker reads from
  a library it links against, but a library a linker program loads (`libbfd`, `libLLVM`, `libz`)
  is code that decides what it writes, with no release contract like glibc's. Not done; the
  measured difference is glibc's alone.
- **The C runtime's places keyed by the same interface**, kept in the key with E known: tried
  first. It left the static `libc.a` among them, which a dynamic link doesn't read and a patch
  release rewrites, so every key still changed (250 of 328 reused). Keying only the places `ld`
  would take is what E does already; two definitions of that search would drift.
