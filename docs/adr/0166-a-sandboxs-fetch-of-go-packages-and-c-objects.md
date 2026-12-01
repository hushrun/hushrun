# 0166. A sandbox's fetch of Go packages and C and C++ objects

- **Status:** proposed; built (the CLI). The backend needs nothing new.
- **Date:** 2026-11-30
- **Rules:** B-36 changed; B-45 and B-60 say what a run from a fetch asks; relies on B-28, B-30,
  B-34, B-44, B-59, B-63 and ADR 0144
- **Amends:** [0093](0093-go-build-blocks.md), [0097](0097-c-and-c++-build-blocks.md),
  [0142](0142-results-that-wait-and-what-a-sandbox-fetches.md)

## Context

`hushrun fetch`, which a sandbox's setup script runs while it has the network, keeps the newest
result of each check and, through `hushrun build fetch` (B-36), compiled Rust, so that later
phases with no network reuse them. Go packages and C and C++ objects weren't fetched: in a sandbox
that goes offline they compiled from scratch, even where the org shares them. ADRs 0093, 0097 and
0142 each said so, and the agent clouds' status note gave the reason as "the existing fetch path
is Rust-only and extending the relay to Go/C++ fetches was out of reach".

Why it looked out of reach, and what was actually missing:

- **Rust's fetch predicts nothing.** It doesn't run or ask the compiler. It sends `open` for the
  repository and platform (per check named, or with none for the repository's newest build of
  any check), takes the `rustc/1` manifest the backend answers, the (first-key address, block
  address) pairs the newest build's `close` sent (B-30), and downloads the hints and blocks those
  pairs name that the store lacks. A later wrapper computes its first key from what cargo asks,
  follows a saved hint to a second key, and finds the pack.
- **Go and C look as if they need the build.** Go's cache program is asked by action id only while
  `go` runs, and the launcher sees a compile only when CMake or Make runs it; a C block's platform
  is the target triple the compiler's driver names, which only a compile knows (B-60). Nothing
  outside a build can compute those keys.
- **But nothing needs to compute them.** The backend already keeps a manifest per repository,
  check, platform and kind (build-v0 §3): each check with a Go command closes a `go/1` manifest
  for `GOOS_GOARCH` (B-45), and each C or C++ build one `cc/1` manifest per triple (B-60). An
  `open` without a check answers the repository's newest manifests of any check for that kind and
  platform. A Go block's first key is its key (Go's action id and hushrun's toolchain identity),
  so its pairs name exactly the archives a later `get` asks for. A `cc/1` pair names the first
  key's hints and the block it led to. `hushrun build bake --from backend` (B-63) already sent
  these `open`s and downloaded what they named, for `GOOS_GOARCH` from `go env` and the triple
  the C compiler names with `-dumpmachine` (the same string the driver prints as `Target:`, for
  clang and GCC).
- **What was missing was the CLI's**, in four places: `build fetch` sent the `rustc/1` `open`
  alone; `saved.json` gave a row no kind, and the relay that reads a fetch registered every pack
  as `rustc/1`; that relay answered every C question "no", since it asks no manifest; and a run
  from a fetch gave a Go module no cache program, so Go never asked.

## Decision

1. **What is fetched.** Beside each check's own `open` (the `rustc/1` manifest), `build fetch`
   sends an `open` for the manifest alone of each other kind a run here could ask for: `go/1`
   for `GOOS_GOARCH` where the folder is a Go module's, `cc/1` for the triple `$CC -dumpmachine`
   (else `cc`) names. Of each manifest it downloads what B-30's prefetch would: what the store
   lacks, libraries (Go archives and C objects are class `library`), never programs. That is the
   blocks of the newest build of each check named (or of any check), from the first scope the
   caller reads: for a trusted scope, the default branch's (build-v0 §3). Whether that build
   passed doesn't enter: a manifest is addresses, and a wrong one costs downloads, never a wrong
   reuse.
2. **How it is named and trusted: as Rust's.** Each block is the backend's row for its address,
   which carries the kind's word; the pack stays sealed with the block's key (B-28). The fetch is
   the server's word at the time of the fetch, with the setup's credential, as for `rustc/1`; a
   later run opens each pack only when a compile brings the key, and checks it as any download
   (B-28's SHA-256, size, seal and outputs; B-44's byte checks of a Go archive; B-59's format
   checks of an object), audits a fetched block's first reuse one time in ten, and reuses it under
   B-34's rule for a run that can reach no server. Signers (B-67) are evidence for a baked store,
   which reaches a run with no server's word; a fetch reaches it only with one, so nothing is
   added for them.
3. **One record of what a fetch kept**: `prefetched/saved.json`, schema
   `hushrun.build-prefetched/v2`, written with its packs in a new folder renamed in whole (as
   before). It holds the policy, every row with its kind, the sealed hints of every kind (their
   addresses carry the kind's word, so they can't collide), and the `cc/1` manifests, each triple
   once with the pairs of every check's, which a later relay decides by where a live one would
   ask the server. A `v1` fetch is read as `rustc/1` rows and no manifest. Its expiry is judged
   when read (24 hours from `fetchedMs`, by this machine's clock); the sweep removes it after.
4. **A run from a fetch** registers each pack under its kind, takes the saved `cc/1` manifests as
   the check's, and gives a Go module's COMMAND Go's cache program, as any run that shares (B-39).
   It asks nothing and closes nothing. A Go archive or a C first key the fetch doesn't name is a
   miss at once, and compiles.
5. **Every path converges.** A kind whose `open` fails (an older backend that doesn't know the
   kind, a 5xx, no answer) costs only that kind: the fetch keeps the rest, names the kind, the
   platform and the answer in one line (`not_fetched` in JSON), and exits 0. A second fetch
   replaces the first whole and downloads nothing the store holds. A fetch that dies leaves
   `prefetched.<unique>.tmp`, which nothing reads and the sweep removes after an hour, and packs in
   its run's `incoming/`, which the next relay's start removes. Nothing is trusted from a pack
   until it is opened and checked, so no state of a dead fetch is half trusted.
6. **Limits, as Rust's**: at most 16,384 pairs per kind and `open` (the backend's), the disk floor
   (B-22), no programs, no pack that unpacks past 64 times its size (B-28), one C triple (the C
   compiler's own), no time limit (ADR 0144). In shared `observe`, which reuses no download, no
   kind is kept.

## Consequences

- An agent's sandbox whose setup runs `hushrun fetch` (or `hushrun build fetch`) reuses, after it
  goes offline, the Go packages and C and C++ objects the org's newest builds of the repository
  used, as it already did Rust's. Measured only through the fake backend: three C objects and a
  Go command's packages reused with the backend cut, byte for byte for the objects.
- Each fetch in a folder where a C compiler answers sends one more `open`, also in a repository
  with no C: its manifest is empty and nothing is downloaded.
- A Go or C build that differs from the newest one the backend keeps (another branch, other
  `GOFLAGS`, another compiler, a cross compile) asks for keys the fetch doesn't hold: those compile,
  and what was fetched costs disk until the sweep.
- A Go module's run from a fetch now runs Go's cache program, whose local side is Go's own cache
  (B-41): what plain `go` would compile is the same.
- The backend needs nothing new. An older backend that refuses `go/1` or `cc/1` in `open` costs
  those kinds and a line.
- `build fetch`'s text names what it kept of each kind (`Fetched 2 compiled crates, 31 Go
  packages, 3 C and C++ objects (…) and 12 hints …`), and its JSON gains `kinds` and
  `not_fetched`; `blocks`, `bytes` and `hints` are the totals as before.

## Alternatives considered

- **Every block the repository's trusted scope holds of the kind.** Unbounded, mostly stale, and
  the backend has no listing for it.
- **Running the build in the setup phase** (a dry `go build`, a CMake configure) to learn the keys:
  the setup would pay the build it means to save, and a configure has side effects in the
  checkout.
- **A new endpoint** naming the blocks of the newest passing run of each check: what `open`
  answers already serves, and a run's pass or fail says nothing about whether its blocks are
  right; refused as a server change for no gain.
- **Pointing sandboxes at a baked store** (`build bake --from backend`, B-63) instead: it holds Go
  and C already, but a run trusts it offline only on a signature or a person's say-so, which an
  agent's sandbox has neither of by default; the fetch is the server's word, taken while it could
  be asked.

## Decisions for the owner

Each is built as recommended until decided.

1. **The extra `cc/1` `open`** in every fetch where a C compiler answers. Recommended: keep it; one
   request with an empty answer is cheaper than guessing whether a repository builds C.
2. **Go's cache program in a run from a fetch** even when the fetch holds no Go package.
   Recommended: yes, as in any run that shares; the program keeps Go's own cache as the local side.
3. **No cap on a fetch's bytes** beyond the disk floor, as for Rust. Recommended: none until a
   sandbox's numbers say otherwise.
