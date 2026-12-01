# 0097. C and C++ build blocks through CMake's compiler launcher

- **Status:** proposed; phases 1 to 3 are built (local reuse, the run memo, sharing through the relay)
- **Date:** 2026-11-18
- **Rules:** B-50 to B-62 (draft); B-13, B-14, B-15, B-22, B-25 to B-34 read for C and C++
- **Amended by:** [0166](0166-a-sandboxs-fetch-of-go-packages-and-c-objects.md): `hushrun build
  fetch` fetches Go packages and C and C++ objects too

## Context

Build blocks reuse compiled Rust ([ADR 0076](0076-compiled-crates-are-reused-between-worktrees.md) and after) and pure-Go package
archives ([ADR 0093](0093-go-build-blocks.md)) between checkouts and machines. CTest already
reuses C and C++ *tests* ([ADR 0090](0090-ctest.md)), so a C or C++ check whose code changed still
compiles every translation unit again before CTest can leave anything out. A C or C++ build runs
one compiler process per translation unit, each reading hundreds of headers, and CMake, the build
system most C and C++ repositories that hushrun meets use, has a standard hook for starting the
compiler through another program (`CMAKE_<LANG>_COMPILER_LAUNCHER`), which ccache and sccache use.
Those two make the hook proven and the territory known; they also show the traps: ccache's fast
mode trusts a list of headers and misses headers that appear later, and both rewrite or tie paths
in ways a person sees.

The other candidates were weaker. TypeScript's cost is whole-program type checking, with no
per-unit compiler call to wrap, and hushrun already skips `tsc` as a check. Swift and Kotlin
compile per module inside their own drivers (Swift's own caching, Gradle's build cache); Zig
caches per compilation inside one process. C and C++ is the one where each unit is a separate,
expensive process behind a standard hook.

A spike (a launcher of about 900 lines, outside the repository) built abseil-cpp with its tests
(433 translation units of C++ with GoogleTest, 791 build steps) with CMake and Ninja, on macOS
(Apple clang 21, CMake 4.4.5, Ninja 1.13) and on Linux (GCC 12.2, CMake 3.25.1, Ninja 1.11), cold,
warm in another checkout path, and on a "second machine" (a fresh container at another path, the
store carried as a tar), beside ccache 4.14.3. The machine running it was shared and heavily
loaded (load average 300 to 500 on 10 cores), so CPU seconds are the steadier measure and wall
times are indicative. What it found decides most of what follows:

| abseil + tests, Release | wall | CPU (user+sys) | outcome |
|---|---|---|---|
| macOS, no launcher, cold (twice) | 167 s, 192 s | not recorded | |
| macOS, spike, cold, empty store | 130 s | 766 s | 431 stored |
| macOS, spike, another checkout, no prefix map | 150 s | 753 s | 140 reused, 292 tied to the first path |
| macOS, spike, another checkout, prefix map added | **11.9 s** | **52.8 s** | 433 reused |
| macOS, spike in preprocessor mode, cold | 207 s | 932 s | 431 stored |
| macOS, spike in preprocessor mode, another checkout | 23.3 s | 99.1 s | 433 reused |
| macOS, spike with places and probes, cold | 260 s | 841 s | 431 stored |
| macOS, spike with places and probes, another checkout | 16.7 s | 50.0 s | 433 reused |
| macOS, the same, every reuse compiled again and compared | 199 s | 766 s | 433 the same bytes |
| macOS, ccache (`base_dir`), cold | 158 s | 858 s | |
| macOS, ccache (`base_dir`), another checkout | 6.2 s | 31.0 s | 437 direct hits |

| abseil + tests, Release, Linux in Docker, `-j4` | wall | CPU | outcome |
|---|---|---|---|
| Linux GCC 12, no launcher, cold (`-j6`) | 330 s | 1941 s | |
| Linux, spike, cold, empty store (under the Mac's load) | 605 s | 2396 s | 431 stored |
| Linux, spike, a second container at another path, store from a tar | **15.2 s** | **55.9 s** | 433 reused |
| Linux, the same, every reuse compiled again and compared | 572 s | 2215 s | 433 the same bytes |
| Linux, ccache (`base_dir`), cold | 484 s | 1926 s | |
| Linux, ccache (`base_dir`), the second container | 17.4 s | 62.4 s | 438 hits |

- **Paths decide what travels, and debug info is not the main reason.** Without debug info, 292
  of 433 objects (34 of 165 library objects, 258 of 268 test objects) still hold the checkout's
  path, through `__FILE__` in abseil's logging and in GoogleTest's `TEST` macros; with GCC 12 on
  Linux, 127 of 433 are byte-identical between two paths as compiled. Two checkouts on one
  laptop therefore share a third of the build as compiled, and everything once the compile
  maps the checkout's folder to `.` (`-ffile-prefix-map`): with it, all 433 objects compiled
  again in the second checkout were byte-identical to the first's, and abseil's 359 tests passed
  in the second checkout built wholly from the first's objects. In a Debug build of
  abseil's 156 library units on macOS, objects byte-identical between the two paths: 1 as
  compiled, 117 with `-fdebug-prefix-map` (the other 39 hold `__FILE__`), 1 with
  `-fmacro-prefix-map` alone, 156 with `-ffile-prefix-map`, which is both.
- **ccache's fast mode serves stale objects, measured.** ccache 4.14.3 in its default direct mode,
  on a file that includes `"h.h"` with `-Ifirst -Isecond`: after `first/h.h` is created it still
  served the object built from `second/h.h`; after a file that `__has_include("opt.h")` asked
  about appeared, it served the object built without it. The spike, recording each place a header
  could have been found before the one it was and each name a `__has_include` asked about, built
  both again and reused the earlier object once the files were gone. On abseil that is about 300
  places and probes a unit beside its 888 reads, and costs 3 ms a hit (79 ms against 76 ms).
  Preprocessor mode is correct
  by construction for both, and costs a preprocessor run on every hit and every miss: 335 ms a hit
  against 76 ms in direct mode, 409 ms more a miss (22% more CPU cold).
- **A hit costs hashing what the unit read.** A unit of abseil's tests reads 888 files on average,
  80% of them under the SDK (headers and libc++), 4% under the toolchain. Hashing them all at every
  hit is most of the spike's 76 ms. ccache's 31 s against the spike's 53 s for the same warm build
  is most likely its inode cache (on by default), which answers a header's digest from its stat
  without opening the file. ccache also names the compiler by its size and date by default
  (`compiler_check = mtime`), which is fast and says nothing across machines.
- **The hook can sit in CMake's cache without depending on hushrun.** CMake caches a launcher
  read from the environment (`CMAKE_CXX_COMPILER_LAUNCHER:STRING=…`), on the first configure and on
  any later configure of a build folder whose cache has none (CMake 4.4.5 and 3.25.1). A launcher
  of `/bin/sh -c 'exec ${HUSHRUN_CC:+"$HUSHRUN_CC"} "$0" "$@"'` names nothing of hushrun's: with
  `HUSHRUN_CC` unset the shell replaces itself with the compiler, same arguments, same stdio, same
  status; Ninja's command text is the same in and out of a run, so `ninja -n` says "no work to do"
  both ways and nothing rebuilds when a person moves between plain `ninja` and `hushrun run`;
  CMake leaves launchers out of `compile_commands.json`, so clangd sees the compiler. The cost is
  one more shell a compile: 6.9 ms on macOS, where `/bin/sh` is bash (2.3 ms with `/bin/dash`),
  and too little to measure on Debian, where it is dash.

## Decision

1. **Entry: CMake's compiler launcher, as an indirection that is inert outside a run** (B-50).
   Wherever `hushrun run` sets `RUSTC_WRAPPER` (B-2), it also sets `CMAKE_C_COMPILER_LAUNCHER` and
   `CMAKE_CXX_COMPILER_LAUNCHER` for COMMAND to `/bin/sh;-c;[ -x "$HUSHRUN_CC" ] || HUSHRUN_CC= &&
   exec ${HUSHRUN_CC:+"$HUSHRUN_CC"} "$0" "$@"` (as built after review: first `exec …` alone), each
   only when the
   person's environment has none, and `HUSHRUN_CC` to a link `hushrun-cc` beside `hushrun-rustc`
   that points at the hushrun binary. What CMake caches is the indirection: no session path, no
   file of hushrun's, nothing that breaks if hushrun is removed. A launcher already in a build
   folder's cache (ccache, sccache, distcc) wins, and hushrun's never runs there. A build folder
   configured before hushrun is picked up at its next configure inside a run, CMake's own re-run
   after a `CMakeLists.txt` edit included; until then it compiles as before and the run says so
   once. Refused:
   - `CC`/`CXX`: CMake, Meson and autotools resolve and cache the compiler they name, CMake runs
     its compiler identification through it, and the Rust `cc` crate prints
     `rerun-if-env-changed=CC`, so every toggle would rerun every build script.
   - `PATH` shims named `cc`, `c++`, `gcc`, `g++`, `clang`, `clang++` (ADR 0080's way in for
     `ctest`): CMake and Meson cache the absolute path they find, which would be the session's
     folder or a file of hushrun's in the person's cache, and a later plain build would fail.
   - A launcher naming `hushrun-cc` directly: cached, so a later plain build fails once the link
     or hushrun is gone.
   - Rewriting or wrapping `build.ninja`: Ninja keys each output by its command's hash, so every
     move between a run and a plain build would rebuild everything.
   Meson (no launcher variable; it uses ccache or sccache only when it finds them at setup), plain
   Makefiles and autotools, and the Rust `cc` crate get nothing in this decision (phases 3 and 4).

2. **One source to one object, or exactly as asked** (B-51). The launcher handles a call with
   `-c`, one source of C or C++ (by extension, or `-x c`/`-x c++` before it), one `-o`, and any
   of `-MD`, `-MMD`, `-MF`, `-MT`, `-MQ`, `-MP`. Everything else is passed through untouched, and
   these are named: a link or anything without `-c`; `-E`, `-S`, `-M`, `-MM`; several sources;
   `@file`; precompiled headers made or used (`-x c-header`, `-x c++-header`, `-include-pch`, an
   `-include` whose `.gch` or `.pch` exists, a read file that is one); modules (`-fmodules`,
   `-fmodule-*`, `-fcxx-modules`, `.cppm`, `.ixx`, `@…modmap`); profiles read or written and
   coverage (`-fprofile-*`, `-fauto-profile`, `--coverage`, `-ftest-coverage`, `-fprofile-arcs`,
   `-fcoverage-mapping`); a second output (`-gsplit-dwarf`, `-save-temps`, `-ftime-trace`,
   `-fstack-usage`, `-fdump-*`, `-MJ`, `-fcrash-diagnostics-dir`); flags that load code or read
   files the depfile doesn't list (`-fplugin`, `-Xclang`, `-mllvm`, `--config`, `-B`); GCC's
   `-flto` without `-frandom-seed` (two compiles of one file differ, measured on GCC 12);
   Objective-C, Objective-C++, assembly and CUDA; any `DEPENDENCIES_OUTPUT`,
   `SUNPRO_DEPENDENCIES` or `CC_PRINT_*` the person set; a compiler that is itself a launcher
   (`ccache`, `sccache`, `distcc`, `icecc`, `buildcache`, by name or link
   target); MSVC and `clang-cl`; Windows. Every other flag is keyed by its text: the compiler is
   the authority on what it means, and the audit is the net for one that reads a file unseen.
   `-march=native`, `-mcpu=native` and `-mtune=native` are keyed by what the driver resolves them
   to and are never portable, as B-5 keys rustc's `native`.

3. **The key: hushrun's two keys, read directly, with the places a header could have been**
   (B-52 to B-54). Not ccache's direct mode, which trusts the list of headers; not preprocessor
   mode, which is 4.4 times slower a hit and 22% slower cold.
   - The **first key** is what was asked: the compiler's identity, the arguments in order with
     roots and bases replaced and `-o`, `-MF`, `-MT`, `-MQ` left out, the compile's folder from its
     root, the variables a compiler reads without an argument saying so, and what the launcher
     adds (prefix maps).
   - The **second key** is what was read: each file of the compiler's full dependency list, by its
     path from a root or base and its SHA-256; each **place**, a path where a header would have
     been found first had it existed (every folder searched before the one that held it, the
     including file's folder among them), as absent; and each **probe**, a literal name a read
     file asks `__has_include` or `__has_include_next` about, in every folder searched, as present
     or absent. The including file is known from clang's own record of the include graph, which
     it writes to a file when asked (`CC_PRINT_HEADERS_FORMAT=json`,
     `CC_PRINT_HEADERS_FILTERING=direct-per-file`, `CC_PRINT_HEADERS_FILE`; Apple clang 21 writes
     it, Debian's clang 14 doesn't); for GCC, a clang before 15, and every file a system header
     includes (which the graph leaves out), the source's own folder stands for every including
     file's. That gap is wide, not one case: every GCC build (every Linux distribution's) and
     every header a system header includes. A quoted include from a header in another folder
     gets no place in that header's folder, and a header added there is a stale reuse only the
     audit finds (owner decision 5).
   - **Not stored**: a read file holding `__TIME__`, `__DATE__` or `__TIMESTAMP__` (unless
     `SOURCE_DATE_EPOCH`, keyed, gives the first two a value); a probe whose argument isn't a
     literal; a read outside every root, base and system folder; a read file changed while
     compiling (B-11).
   - The **compiler's identity** is its content: the binary the call reaches (Apple's
     `/usr/bin/cc` and its siblings are `xcrun` trampolines, resolved with `xcrun -f` under the
     call's `DEVELOPER_DIR`, `SDKROOT` and `TOOLCHAINS`), for GCC also `cc1`, `cc1plus` and `as` as
     `-print-prog-name` names them, the driver's account of a compile with no flags (`-###`:
     target, resource folder, sysroot, implicit flags, configuration files), and the SDK's
     `SDKSettings.json`. Like Go's (B-43), it is memoised by path and stat. Unlike Go's, it does
     not hash the headers of the toolchain and the SDK up front: they are read files like any
     other, named from their **bases** (`{sdk}`, `{toolchain}`, the system include folders), and
     their digests come from a run memo that answers by stat, as ccache's inode cache does, which
     should bring a macOS hit from 76 ms towards ccache's (phase 2 measures it).

4. **Portability: the launcher maps the checkout's folders, in a run that shares and in one that
   doesn't** (B-55, B-56). It adds `-ffile-prefix-map=<root>=.` for each root in its given and
   resolved forms, longest first, as the `rustc` wrapper adds `--remap-path-prefix` (B-9); the
   addition is in the first key. `__FILE__`, assertion messages and debug info then name files
   from the repository's root (`./absl/log/log.cc`), and a debugger finds sources from the
   repository's root or with a source map. Without it, two worktrees on one laptop share a third
   of abseil and none of a debug build; ccache's own answer, `base_dir`, rewrites the compiler's
   arguments to relative paths and changes `__FILE__` the same way. A block whose bytes still hold
   a root, the home folder or a base's value is tied (B-24's rules, read for C). A person who
   wants absolute paths sets `build: cc: maps: off` (owner decision 4), and their blocks are tied
   to the checkout.

5. **A restored object looks freshly built** (B-57). The object is written under a temporary name
   in its folder and renamed into place, dated now. The depfile is written from the hint that
   made the key, with this checkout's roots, in the syntax the compiler writes (the target `-MT` or
   `-MQ` names, spaces escaped, `-MP`'s phony targets, `-MMD`'s system headers left out), never
   from the downloaded block. Messages are replayed with this checkout's roots. Ninja and Make
   then see an output newer than its inputs (measured: `ninja -n` has no work after a warm build,
   `ninja -t deps` names the second checkout's headers), and CTest's stale-program rule (ADR 0090,
   Amendment 8) compares an object dated now with its sources and a program linked after it.

6. **Trust as for Go, and nothing in the build checks an object** (B-59, B-60). Ninja, Make and
   the linker accept any file with the right name and format. A forged object is code that runs
   in every test program and binary linked from it, on a laptop and in CI. So every check is
   hushrun's: the downloaded object's SHA-256 and size are its record's; its format is the one
   the compile makes (Mach-O `MH_OBJECT` or ELF `ET_REL`, of the call's target architecture, LLVM
   bitcode for a clang `-flto`); `Shared::may_reuse` decides from its record (B-34); `audit::sample`
   misses on purpose one time in fifty, one in ten on a download's first reuse, and a difference
   suspends the key, reports `differs` and keeps the compile. The depfile is written from the
   files this machine hashed, so a forged hint can name a key no block has or one a forged block
   has, and nothing else. Messages from a downloaded block lose every control character but SGR
   colour. Format
   checks catch garbage, not malice: the audit is the only check of meaning, as for Rust.

7. **Every failure runs the compiler unchanged** (B-58). Before the launcher writes anything, any
   failure `exec`s the compiler with the arguments as given, so stdout, stderr and the exit
   status are the compiler's own. After it starts a compile of its own, the compiler's stderr is
   passed on line by line as it comes and its status returned, a signal re-raised. A restore
   that fails part way compiles as asked over what it wrote. A panic, a store that can't be
   written, a memo that can't be read, a relay that doesn't answer: each ends in the compiler.

8. **One relay, one store, one outbox, a third kind** (B-60). C and C++ blocks are kind `cc/1`,
   class `library`, through the same relay, records, vouches, outbox and withdrawals as `rustc/1`
   and `go/1`, with a manifest of their own per check (`open` and `close` of kind `cc/1`, the
   platform the target triple the driver names), and a fetch looked up only when the manifest
   names it. The server needs nothing new.

9. **State has one home each** (B-13, B-14, B-57). A block is absent, written under `tmp/`, or
   published by one rename; a hint is written whole under its first key; an outbox marker keeps
   B-29's states; the run memo's entries are written whole and answer only while their stat holds.
   The launcher entry in a person's CMake cache is not hushrun's state: it is inert text, and
   `cmake -U CMAKE_CXX_COMPILER_LAUNCHER` removes it.

## Consequences

- A CMake build of C and C++ inside `hushrun run`, with Ninja or Makefiles, reuses its objects
  between worktrees from the first phase, and between machines through the relay from the
  second, with no setting but build reuse being on.
- `__FILE__` and debug info name files from the repository's root inside a run. Programs that
  print `__FILE__` print a relative path; a debugger needs a source map or to start from the
  repository's root. This is the visible cost of reuse between paths, as for ccache's `base_dir`.
- A build folder configured inside a run keeps a one-line launcher in its cache. It costs a
  shell a compile outside runs too (about 7 ms on macOS, nothing measurable on Debian).
- A laptop and CI share C and C++ objects only between the same compiler, SDK or system headers
  and target. A macOS laptop and Linux CI share nothing; CI jobs of one image share fully, and a
  Linux laptop shares with CI only when its compiler and system headers are CI's by content.
- Precompiled headers, modules, coverage and profile builds compile as before until a later
  phase decides them. Objective-C, CUDA and MSVC compile as before.
- A hit is a few tens of milliseconds of hashing (30 ms on Linux, 79 ms on macOS before the run
  memo); a cold build pays one hashing pass after each compile (47 to 141 ms a unit in the spike,
  under 3% of a unit's compile).

## Alternatives

- **Preprocessor mode** (sccache; ccache's fallback): correct by construction for headers that
  appear later and for `__has_include`, and 4.4 times slower a hit; refused for direct reads with
  places and probes, which the spike showed catch the cases ccache's direct mode misses.
- **ccache's direct mode as it is**: fastest, and serves stale objects in two measured cases.
- **Hashing the SDK and toolchain headers once into the identity**, as Go's identity holds
  `pkg/include`: thousands of files no compile reads, hashed per SDK; refused for a run memo of
  the files actually read.
- **Leaving paths as they are and tying blocks**: no visible change, a third of abseil reused
  between worktrees, nothing in a debug build; offered as the setting `maps: off`.
- **Delegating to ccache or sccache** behind hushrun's relay: their stores can't be vouched for,
  withdrawn or audited by hushrun's rules, and their keys hold no compiler identity by content
  across machines.

## Build plan

Each phase is one builder's work and ends green on macOS and Linux.

1. **Local reuse between worktrees.** `hushrun-cc` (name check like `hushrun-rustc`), B-50's
   environment, B-51's parser with a table test per refused flag, the identity and its memo
   (B-52), both keys with places and probes (B-53, B-54), the clang include graph, prefix maps
   (B-55), place and portability (B-56), restore (B-57), fallback (B-58), the audit's local
   comparison, the run's lines (B-61), without a session (B-62). Tests: abseil-like fixture at two
   paths; shadowing header and `__has_include`; a panic and a store that can't be written leave
   the compiler's stdout, stderr and status byte for byte; CTest's stale-program rule after a
   restore; a plain `ninja` after a run has no work.
2. **The run memo for bases**, so a hit costs about what ccache's does: digests of files under
   the SDK, toolchain and system folders answered by stat across the run's processes.
3. **Sharing through the relay**: kind `cc/1` (B-60), format checks of a downloaded object, the
   manifest per check and platform, prefetch, vouches, reports and withdrawals, `audit::sample`
   and `Shared::may_reuse` called as Go calls them; a Linux→Linux test at two paths through the
   fake backend.
4. **Wider entry**: response files (read, keyed by content), Objective-C and Objective-C++,
   GCC's include graph, Meson (owner decision 6), the Rust `cc` crate (owner decision 7).
5. **Precompiled headers and coverage**: a PCH as a block keyed by its own reads, and its users
   keyed by the PCH's key, not its bytes; `-ftest-coverage` with its `.gcno` as a second output;
   profiles read (`-fprofile-use`) keyed by content.

## Phases 1 and 2 as built (2026-11-19)

Built in `crates/hushrun-build/src/cc/` (`hushrun-cc`), with the recommended answers to the owner
decisions below standing in until the owner decides: kind `cc/1`, the launcher line written to
CMake caches, `HUSHRUN_CC`, prefix maps on, the source's folder standing in for GCC's including
file. Where the build differs from the decision above or the draft rules, the rules now say what
is built:

- **The checkout's root** is the nearest folder at or above the one `hushrun run` runs in that
  holds `.git`, in the form the shell named it (`PWD`) and its resolved form.
- **More calls pass through** than B-51 first named: `-ivfsoverlay`, serialized diagnostics and
  index stores (Xcode's second outputs), `-aux-info`, optimization records, `-dependency-file`,
  `-iprefix` and its kin, `-I=` and `-I-`, a source on stdin, a positional the parser can't place,
  two `-o`, `-Wp,-M…`, and preprocessed, Fortran and LLVM IR inputs. CMake's own configure checks
  (`CMakeFiles/CMakeScratch`, `CMakeTmp`) run as asked and count nowhere: their folders have random
  names, and storing them would only fill the store.
- **The identity** is asked per language and per set of driver flags (the target, the sysroot,
  `-stdlib=`, `-nostdinc` and its kin, `--gcc-toolchain=`), and its memo also holds the folder
  `xcode-select` chose, since `/usr/bin/cc`'s stat doesn't change when it moves. One process of a
  cold build asks the driver; the others wait for its memo. The system folders come from the
  driver's `-E -v`. `-march=native` is keyed by the driver's whole `-###` text with it.
- **The hint** is written as a table of folders and names, with folders absent the same names in
  one entry: a unit of abseil's tests read about 1,100 files and recorded some 13,000 places, 570
  KB as plain paths, about 80 KB now. A lookup checks places a folder at a time: a missing folder
  holds none of them, a folder asked about many names is listed once, and a name that matches one
  there ignoring case counts as present (at worst a compile on a file system that keeps case).
  Places are over-counted, never under, where the includer is known: every folder a read file's
  path matches is taken as the one that held it, and every including file's folder clang names
  counts for both quoted and angled includes. Where it isn't (GCC, clang before 15, what a system
  header includes) the source's folder stands in, and places are under-counted there (decision
  5).
- **On a compile**, the person's depfile is the compiler's own text: the launcher's own `-MF`
  carries the call's `-MT`, `-MQ` and `-MP`, and for `-MMD` the reads in system folders are left
  out. A depfile that can't be written runs the compiler again as asked. A restore that fails
  before any message replaces the process with the compiler.
- **Not stored** also: a read whose name ends in `.gch`, `.pch` or `.pcm` (`pch`). `__TIME__`,
  `__DATE__` and `__TIMESTAMP__` are looked for as words anywhere in a read file, comments
  included. The SDK's own fallback `#define __has_include(x) 0` is not a computed probe.
- **Compressed debug sections** (`-gz`, `--compress-debug-sections`) tie the block: a root in them
  is not in the object's bytes.
- **The run memo** (phase 2) keeps one entry per folder of files under the SDK, the toolchain and
  the system folders, in the run's session folder: each file's stat, SHA-256 and what the second
  key needs of its text. Files under the checkout are hashed every time.
- **Seams for phase 3** (since filled, below): `Kind::Cc` existed and the relay left `cc/1`
  lines out of every manifest; a C block had no record of where it came from and no outbox
  marker; a block with a record was not reused; the log kept each object's platform and why it
  stays on the machine.

Measured on the same Mac as the spike (Apple clang 21, CMake 4.4.5, Ninja 1.13, `-j10`, load
average 90 to 175 on 10 cores), abseil-cpp with its tests, Release, a release build of hushrun
(without LTO), each figure the whole `hushrun run build -- sh -c 'cmake … && ninja …'`, configure
included:

| run | wall | CPU (user+sys) | per object |
|---|---|---|---|
| cold, checkout A, empty store | 123 s | 748 s | 432 stored, 5 configure checks as asked |
| warm, checkout B, phase 1 (every header hashed), three runs | 12.4 to 13.0 s | 55.1 to 55.3 s | 433 reused, 68 to 70 ms a hit |
| warm, checkout B, phase 2 (run memo), three runs | 9.9 to 10.7 s | 38.6 to 38.8 s | 433 reused, 22 to 25 ms a hit |
| ccache 4.14.3 (`base_dir`), cold, A | 133 s | 790 s | |
| ccache, warm, B, three runs | 9.1 to 9.5 s | 32.4 to 32.9 s | 437 direct hits |

`hushrun run x -- true` in that checkout costs 6.0 s of wall and 5.6 s of CPU on its own (hashing
the repository's 24 MB for the check's key), so the launcher's share of a warm build is within a
second or two of ccache's. A hit is the launcher's own measure (`took_ms` in the run's log), from
its start to its line. The store held 117 MB of objects and 35 MB of hints. The same tests pass on
Linux (GCC 12.2, CMake 3.25.1, Ninja 1.11) in Docker.

## Phase 3 as built (2026-11-19)

Sharing through the relay, in `cc/launcher.rs` (the launcher's side), `cc/share.rs` (its waits and
the run's mark that the relay is down), `cc/checks.rs` (B-59's checks of bytes) and the relay
(`build_relay.rs`). The server needs nothing new: open, lookups, hints, begin, commit, close and
reports already took any kind `is_kind` reads, and kept manifests per kind. Where the build
differs from decisions 6 and 8 or the draft rules, the rules now say what is built:

- **The compiler's identity was not portable.** GCC's `-###` names a new temporary file each time
  it is asked (`/tmp/ccT2YAtc.s`), so the same GCC had another identity in every store, and no
  object could be reused on another machine (phase 1's tests reuse within one store, which
  memoises the identity, and missed it). Those names are `{temp}` in the identity now, and in
  what `-march=native` resolves to.
- **Nor were a block's messages.** GNU as names the compiler's temporary output when it warns
  (`/tmp/ccwUJrhb.s: Assembler messages:`, abseil's `symbolize_test`), so two machines' blocks of
  one compile were other outputs, and the shared store refused the second one's upload as
  differing (shared `observe` would have reported it). A block's messages hold such a name as
  `{temp}`, and a reuse shows `{temp}.s` where a compile showed a name that was gone when it
  ended.
- **The manifest is asked when a compile asks.** The `cc/1` platform is the target triple the
  compiler's driver names, which only a compile knows, so the relay sends `open` of kind `cc/1`
  for a triple when the first launcher compiling for it asks (at most eight triples a check), and
  a question waits at most half what this machine's last compile of the first key took, and at
  most a second, for the check's own `open` and that manifest. On a cold build the first compiles
  pay that once; every later question about a first key the manifest doesn't name is answered at
  once, without the network.
- **What the launcher asks.** It follows its own hints first, then hints downloaded earlier (in a
  run that shares or would), and asks the relay for the first key's hints (`CcHints`) only when
  it has none, in local mode `on`, for a triple the protocol carries and B-59 can check; a second
  key they lead to that the store lacks is fetched (`CcFetch`, up to eight keys) as a `rustc`
  wrapper's is. The first question about a first key the manifest names starts the prefetch of
  what it names (hints, then blocks) and waits for its lookups. A downloaded hint is followed only
  within 20,000 reads, 500,000 places and 100,000 probes, since what it names sets a lookup's cost.
- **Checks of a block** (B-59): every block, built here or not, is served only when
  `Shared::may_reuse` says so and its object's size and SHA-256 are its record's (the hash the
  restore made already, so a local hit costs nothing more). The format check is a download's: a
  block built here that isn't an object of the compile's kind (clang's bitcode without `-flto`, a
  target this version can't check) is stored with the reason `not-an-object` and stays on the
  machine, and a download for a target this version can't check is never served, and not
  reported. A download that fails is reported `rejected`, its first key suspended for the kept
  days, and removed; the compile that follows stores nothing under the suspended key.
- **The audit** picks a reuse one time in fifty, a download's first reuse here one time in ten
  (the record notes the first reuse), every one in local `observe` and with `every`. A
  difference with a block built here suspends the first key until `hushrun build clean`, as in
  phase 1; with one only downloaded it suspends it for the kept days, reports `differs`, and the
  compile takes the downloaded block's place (B-32). A compile that finds a downloaded block of
  its key already there compares it the same way, and where they agree the block is from then
  on also built here.
- **The relay is down for the run** once a question gets no answer within its wait (half the
  compile's last time and 2 seconds, at most 30 seconds) and a quick question about the run gets
  none either: a file in the session's folder, which the Go cache program's own mark also stands
  for, since it is the same relay.
- **Uploads**: a block stored with no reason to stay is told to the relay (`CcBuilt`), which
  gives it an outbox marker when the policy lets the run write and the record says this run's
  host, org and credential built it; one whose only reason is `tied` is bound (B-24) and goes up
  from a CI job's own ID token only. Its hints go up after its commit, sealed with the first key,
  as a `rustc` block's do. A check closes once per triple, under a run made from the check's and
  the triple, with a manifest of its objects in the order the launcher logged them, leaving out
  objects that stay on the machine (a reuse's reasons come from the block's record) and CMake's
  configure checks.
- **The summary** says how many objects came from the shared store, and, in a run that shares,
  how many compiled here stay on this machine and why
  (`build: c/c++: 3 objects compiled here stay on this machine (2 tied, 1 native-cpu)`).
- **Only the blocks the manifest pairs with the first key are fetched.** A hint gives two keys,
  the portable one and the one a tied object would have; asking for the second, never in a
  portable build's manifest, cost a lookup a compile on a machine that reuses.
- **Not built**: `hushrun build fetch` (B-36) fetches `rustc` blocks alone, as for Go; a sandbox's
  C and C++ objects are not prefetched for later runs.

Tested end to end through the fake backend (`crates/hushrun/tests/build_cc.rs`): two machines at
different paths, the second reusing all three objects byte for byte; a download forged three
ways (its bytes not its record's, garbage under a matching record, an object of another machine
under a matching record), each rejected, reported, suspended and compiled; an audit that finds a
download differing reports it and serves the compile; a frozen relay costs a build one wait;
downloaded messages keep their colour alone. The relay's tests show a first key the manifest
doesn't name asks the server nothing, a cold build's questions wait for the manifest once, and
only a caller the policy lets write uploads, a bound object from a job alone.

Measured on Linux (GCC 12.2, CMake 3.25.1, Ninja 1.11, `-j4`) in Docker on the same Mac, otherwise
idle (load average about 1), abseil-cpp with its tests, Release, a release build of hushrun,
`HUSHRUN_BUILD_AUDIT=none`, through the fake backend: A in one container, B in a second container
that shares only A's network, at another path, with an empty store. Each figure is the whole
`hushrun run build -- sh -c 'cmake … && ninja …'`, configure included:

| run | wall | CPU (user+sys) | per object |
|---|---|---|---|
| plain, cold, A | 215.3 s | 854.6 s | |
| `hushrun run`, cold, A, empty store, sharing | 218.0 s, 215.6 s | 863.2 s, 852.7 s | 432 built and 431 uploaded (one source CMake compiles twice is reused) |
| `hushrun run`, B, empty store | 7.5 s | 21.0 s | 431 reused (430 downloaded), 2 built |
| the same B again | 4.6 s | 15.0 s | 433 reused |

A cold build that shares costs what one that doesn't does: the uploads and the one `cc/1` open
are all it adds, and no compile asks the server anything. B's run made one lookup of hints and
one of blocks (the prefetch), and downloaded 22.3 MB of packs for 191 MB of objects. Of the two
B built: one is abseil's `symbolize_test`, whose 3 MB object packs to 50 KB, past C5's rule that a
pack unpacks to at most 64 times its size, so no machine ever downloads it; the other was asked
for before the link's rate was known, when B-26 answers a fetch not yet under way with a miss. A
run before the last fix, with a lookup for each tied key, took 6.1 s and 17.6 s with 432
lookups.

## Review fixes as built (2026-11-19)

Two independent reviews read phases 1 and 2 and phase 3. Each finding below has a test that
failed on the code before its fix. Where the build differs from the decision above or the draft
rules, the rules now say what is built.

**Stale reuses.**
- **The include search** keeps the compiler's order. A folder given both with `-I` and as a system
  folder (`-isystem`, or a driver folder such as GCC's `/usr/local/include`) is searched only at
  its system place, since GCC and clang drop that `-I`. `-idirafter` comes after the driver's
  system folders and `C_INCLUDE_PATH`'s. Two forms of one folder count as one. A relative
  `-include` is looked for in the compile's folder first, and a framework's `PrivateHeaders` have
  places.
- **Reads no depfile names.** A read file with an assembler `.incbin` or `.include "…"` is not
  stored (`incbin`), as ccache refuses it. Nor is one calling `__has_embed` (`has-embed`), whose
  answer depends on whether a file is there and whether it is empty. Probing it with that
  three-way state is the next step if a repository needs it.
- **A place that appeared during the compile.** One that exists when the block is stored, isn't
  a read, and is dated since the compile's start is `changed`. So is a probe there now, or one
  absent from a folder changed since. An older one is still left out: it is the over-count
  naming a folder the compiler didn't search for that header.
- **A root in a wide string** (`L"…"`, `u"…"`, `U"…"`) is searched for in UTF-16 and UTF-32,
  each byte order. A block whose `-D` values hold a root is tied whatever the object holds, since
  code can turn a macro's value into bytes no search finds (a hash, an array). This was the most
  serious finding: phase 3 would upload such a block as portable. `portable`, which the launcher
  tells the relay and the outbox follows, comes from the same reasons. The cost is that a
  project defining its source folder for every unit (`-DSRC_DIR="${CMAKE_SOURCE_DIR}"`) reuses
  those objects only at the same path, and from CI.
- **A time macro in the arguments** (`-DBUILD=__DATE__`) is `time-macro`.
- **A `..` after a symbolic link** in a read's path stays in the path, so the key hashes the file
  the compiler opened.

**What the compiler would have done.**
- `-MMD` leaves out only reads under the driver's own system folders that lie under no user
  folder. Headers of `-isystem`, `-idirafter` and `C_INCLUDE_PATH` folders stay listed, since
  which folder found a header only the compiler knows: one extra file costs a stat, one missing
  file misses a rebuild. One function serves the compile's depfile and the hint's.
- With `-H` or `--trace-includes`, the include graph's variables aren't set: clang would write
  the tree to stderr as the graph's JSON.
- A rerun after a depfile that couldn't be written keeps its stderr, and passes on only what the
  first compile hadn't said.
- A restored object and depfile take `0666` less the umask. The temporary file has one name per
  output, so the next write replaces what a killed launcher left. A session folder that is gone
  isn't made again.
- **Colour**: decided, documented, not changed. A compile of the launcher's own pipes stderr, so
  a compiler that colours only on a terminal writes no colour under Make on a terminal, as under
  Ninja. Giving the compiler a terminal would store coloured messages that a later reuse under
  Ninja would replay. `-fdiagnostics-color=always` is keyed and keeps colour.

**The compiler's identity.** Its memo now follows clang's configuration files, GCC's specs, and
a distribution's `libLLVM` or `libclang-cpp`. Each is hashed into the identity and kept by its
stat. So are clang's binary folder (a configuration file made beside it) and GCC's install
folder (a specs file made there). `CLANG_NO_DEFAULT_CONFIG`, `CCC_OVERRIDE_OPTIONS`,
`GCC_EXEC_PREFIX` and `COMPILER_PATH` are in the memo's name. The SDK and the system folders are
kept both as the driver names them and resolved: on a Mac whose SDK is the link `MacOSX.sdk`,
nothing was stored before. `-march=native` is memoised per run, never in a store a network share
could give another processor.

**More passed through**: `-gsplit-dwarf=`, `-fcallgraph-info=`, GCC's `json-file` and
`sarif-file` diagnostics, `-fdiagnostics-add-output=` and `-set-output=`, and an assembler
listing or depfile.

**CMake.**
- The indirection now checks that `HUSHRUN_CC` names a program it can run. A build folder
  configured in a run no longer fails every compile with 127 once the run's link is gone.
- The run names a CMake older than 3.17 (which reads no launcher from the environment) instead
  of advising a reconfigure.
- The run says when a project's `RULE_LAUNCH_COMPILE` runs before the indirection, where a
  ccache takes `/bin/sh` for the compiler. hushrun's launcher still runs behind it. Not setting
  the launcher there would need the generated rules, which exist only after the configure that
  caches it.

**Sharing.**
- **A reuse is in the manifest.** A reuse's line carries its first key and its triple. Before,
  a run that reused everything closed no `cc/1` manifest, and after an incremental build the
  server kept the older one, so the changed object was never fetchable.
- **Audits compare bytes, not keys.** Two keys can differ for an honest block, because a compile
  here is tied by this checkout's root.
- **Downloaded messages stay filtered.** A downloaded block becomes built here only when all its
  files are this compile's. Otherwise the compile's messages replace the downloaded ones, which
  were being served raw after an audit agreed on the object.
- **C1 controls** are taken out of downloaded messages, both as UTF-8 and as single bytes.
- **Tied objects (decision on finding 5).** A CI job's close names its `tied` objects. A job
  uploads them (B-24), and a fetch asks only for keys a manifest pairs, so before they went up
  and could never come down. We chose this over not uploading them: CI jobs of one repository
  share paths (containers, GitLab's `/builds`, self-hosted runners), which is where a bound
  block is useful, as it is for `rustc`. On GitHub's hosted runners the checkout is under
  `$HOME`, so such objects also carry `home-in-output` and stay on the machine anyway.
- **Missed notices are recovered.** At the check's end, the relay reads the run's log for objects
  that should have gone up but that no launcher told it about. That happens after a launcher
  marks the relay down. Each gets the outbox marker its launcher would have given it.
- **Smaller fixes.**
  - A pack no longer carries the uploader's `compile_ms`.
  - A downloaded hint is followed only when every path it names is under the roots, bases or
    system folders.
  - A suspension for the kept days never shortens a longer one; the check and the write are
    under one lock.
  - A late `cc/1` open is kept only for the check that asked.
  - `{temp}` replaces only names in a temporary folder.

**Not changed**: the summary's "stay on this machine" line still counts in a run with a relay,
not only in an org that shares. The finding was reasoned, not reproduced, and the line is what
the relay's log says.

## Decisions for the owner

The owner decided 2 and 4 on 2026-11-19, both as recommended. The others are still open; each is
built as its recommendation says until decided.

1. **The kind's name.** Open. Recommended `cc/1`: one kind for C and C++, clang and GCC, as `CC` and
   the `cc` crate name them; the compiler's identity is in every key, so nothing is gained by one
   kind per compiler, and `c++` is not a kind `is_kind` reads.
2. **A line in the person's CMake cache.** Decided 2026-11-19: yes, as built. Recommended yes: a
   build folder configured inside a run keeps the inert launcher for good. It is the one way found
   to reach CMake builds with no setting while a plain build stays the compiler's, byte for byte.
   The alternative is to set it only in CI, where build folders are thrown away, and have a person
   opt a folder in (`hushrun build cc on <folder>`, which would write the cache entry itself).
3. **The variable's name, frozen in caches.** Open. Recommended `HUSHRUN_CC`. Once a cache holds the
   indirection, renaming the variable leaves those folders without reuse until reconfigured.
4. **Prefix maps by default.** Decided 2026-11-19: on by default, as built. Recommended on, mapping
   each root to `.`, as the `rustc` wrapper maps the workspace: without them a third of a release
   build and almost none of a debug build travel between two worktrees of one laptop. The cost is
   visible: `__FILE__` and debug info name files from the repository's root. `build: cc: maps: off`
   in `hushrun.yaml` (or the person's settings) keeps absolute paths and ties every block that holds
   one.
5. **GCC's including file.** Open. Recommended: accept the source's folder standing in for it, with
   the audit as the net, and measure before doing more. The exact graph would need `-H`, whose lines
   GCC writes to stderr among the diagnostics and the wrapper would have to take out. The gap is
   wider than "one case": it is every compile by GCC or a clang before 15, which is every Linux
   distribution's GCC build, and with any clang every file a system header includes. A branch that
   adds `include/foo/config.h`, shadowing the `gen/config.h` a quoted include in `include/foo/a.h`
   found, gets a stale reuse that only the audit (one in fifty) finds. A unit test pins today's
   behaviour (`without_a_graph_the_source_s_folder_stands_for_every_including_file_s`).
6. **Meson.** Open. Recommended: not until someone asks. Meson has no launcher variable; the same
   indirection through `CC` and `CXX` at `meson setup` would work, but those variables reach every
   other tool COMMAND starts.
7. **The Rust `cc` crate** (ring, zstd-sys, mimalloc in this repository). Open. Recommended: a spike
   in phase 4 before deciding. The way in that looks safe is `PATH` shims named `cc` and `c++` that
   act only under a cargo build script (the crate leaves `PATH` out of `rerun-if-env-changed`, so no
   build script reruns); the risk is a build script that runs CMake (the `cmake` crate), which would
   cache the shim's path in its `OUT_DIR`.
8. **Precompiled headers.** Open. Recommended: pass through until phase 5, and build it only if a
   real repository asks. Keying a PCH's users by the PCH's key, not its bytes, is new machinery.
9. **The local store's size.** Open. Objects are stored as compiled: 137 MB for abseil with its
   tests, where ccache keeps 48 MB compressed. Recommended: keep B-13's layout (a reuse clones,
   which a compressed store can't) and B-14's expiry, and revisit with numbers from real
   repositories.
10. **The shell.** Open. Recommended `/bin/sh` everywhere: on macOS it is bash (7 ms a compile) and
    `/bin/dash` would cost 2 ms, but a cache that names `/bin/dash` breaks on Linux systems without
    it, and CMake build folders do get copied between machines.
