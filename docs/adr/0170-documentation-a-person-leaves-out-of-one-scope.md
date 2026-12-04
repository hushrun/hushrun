# 0170. Documentation a person leaves out of one scope

- **Status:** accepted; built; items 1, 2, 3, 5 and 6 amended by
  [0181](0181-documentation-init-leaves-out-of-one-scope.md): init writes the exclusion
- **Date:** 2026-11-30
- **Rules:** C-15 changed (the plan's items; **Documentation in one scope**, new)
- **Amends:** [0037](0037-any-language-from-cis-own-files.md) (item 4, scopes)
- **Amended by:** [0181](0181-documentation-init-leaves-out-of-one-scope.md)

## Context

init keeps a repository in one scope when a workspace ties its projects together, as a Rust
repository's root `Cargo.toml` with `[workspace]` does, or when all its checks run at the root. The
one scope is every file. In bench S4 on starship, a change to only `README.md` re-ran fmt, clippy
and test: 0 of 3 skipped. A project's scope (ADR 0037) already leaves the root's prose out, `*.md`,
`LICENSE*` and `NOTICE*`, less what a project names by a `../` path.

The same at the root of one scope would be wrong more often than it looks:

- **rustdoc and doctests** read a README a crate makes its docs:
  `#![doc = include_str!("../README.md")]`. A broken example in it fails `cargo test`.
- **A build script** reads what it likes. starship's `build.rs` reads `docs/public/presets/toml`
  and compiles each file in: `docs/**` left out would skip a `cargo check` that should fail.
- **A tool that reads every Markdown file**, or every file, names none: dprint and Prettier format
  them, markdownlint lints them, typos and codespell spell-check them, lychee checks their links,
  mdBook builds them, and pre-commit's hooks read whatever they like. starship has `.dprint.json`
  and `typos.toml`.
- **`cargo package`** reads the `readme` the manifest names.
- **A test that walks the repository**, such as one that checks every file's licence header or
  links, reads every file and names none.

init can see all of these but the last: by what the repository's files name, and by what its CI,
task runners and hooks run. A scope that leaves out a file a check reads skips the check after a
change that would have failed it, which is the one mistake hushrun never makes on purpose (C-14).

## Decision

1. **Propose, never write.** Where init keeps one scope, and `hushrun.yaml` has no scopes, deploy
   or artifacts of its own, the plan lists the documentation nothing init can read names or runs,
   and the lines of `hushrun.yaml` that would leave it out. init writes none of it: it can't see a
   test that reads every file. The person who knows their tests decides.
2. **What counts as documentation.** Each Markdown file at the root, by name, and `docs/**` when git
   tracks files there. A project's own docs, and Markdown below the root, stay in: a crate's
   README is often its docs.
3. **No proposal where a tool reads Markdown without naming it.** Its configuration at the root
   (`.dprint.json`, `.prettierrc*`, `.markdownlint*`, `typos.toml`, `book.toml`, `mkdocs.yml`,
   `.pre-commit-config.yaml`, …), or its name, as a word of its own, in what says what runs: CI's
   files, task runners', hooks', package manifests, `xtask/`, `scripts/`, `ci/` and shell scripts;
   and `cargo package`, `cargo publish --dry-run` and the readme generators.
4. **A file stays in when anything names it.** Its name, in any case, anywhere in a tracked file
   outside the documentation; a Markdown file's text aside, since prose names nothing a check
   reads. `docs/` stays in when a file names it as a part of a path (`docs/`, `"docs"`, not
   `docs.rs`), and then its own files are read for names too. A tracked link of any name names
   what it leads to. A Cargo manifest's `readme` line doesn't count, since only `cargo package`
   reads it (item 3), unless a file reads `CARGO_PKG_README`. A wrong hit only proposes less.
5. **The lines.** A scope of its own, which every `hushrun run` without `--scope` takes:

   ```yaml
   scopes:
     code:
       include: ["**"]
       exclude: ["CHANGELOG.md", "docs/**"]
   ```

   with `version: 1` and `repository: <id>` first when there is no `hushrun.yaml` and init writes
   none (`--local`). Files are listed by name rather than `*.md`, so that a Markdown file added
   later, which a check may read, stays in until a person adds it.
6. **The plan's JSON** gives the patterns as the one scope's `leaveOut`, and the text as a note.

## Consequences

- starship gets no proposal: dprint and typos read its Markdown, and its `build.rs` reads `docs/`.
  Its S4 still re-runs every check, correctly so for a repository whose checks could include those
  tools. Skipping its Rust checks after a README change would need a scope per check, so that fmt,
  clippy and test run under one that leaves the README out and a formatter under one that doesn't:
  a decision for later.
- ripgrep is offered `AI_POLICY.md`, `CONTRIBUTING.md` and `RELEASE-CHECKLIST.md`; its README,
  changelog, FAQ and guide stay in, since its manifests, release workflow and flag docs name them.
- A person who adds the lines runs every check once more, under the new scope's key, and then a
  change to only those files skips them.
- The check is a lexical one, like ADR 0037's scan, and costs one read of the repository's tracked
  files, at most 20,000 files or 256 MiB, past which init proposes nothing.
