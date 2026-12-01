# F46: documentation in a repository of one scope

**Pattern.** A crate at the root, whose CI runs `cargo fmt`, `cargo clippy` and `cargo test`, with
`README.md`, `CHANGELOG.md` and `docs/guide.md`; its `src/lib.rs` makes the README its docs
(`#![doc = include_str!("../README.md")]`), so its doctests read it.

**Mirrors.** starship and ripgrep, where a change to only the README or the changelog ran every
check (bench S4, 2026-11-30); and the many crates whose README is their docs.

**Expected after ADR 0171.** One scope, as before. The plan lists `CHANGELOG.md` and `docs/`,
which nothing init can read names or runs, with the lines of `hushrun.yaml` that would leave them
out, and writes none of it: init can't see a check that reads files it doesn't name. `README.md`
stays in: `src/lib.rs` names it.
