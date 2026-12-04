# 0181. Documentation init leaves out of one scope

- **Status:** accepted; built
- **Date:** 2026-12-03
- **Rules:** C-15 changed (**Documentation in one scope**, rewritten; doctor's `scopes` line), C-14
  (the run's guard), C-176 (the documentation `why` and `ready` name)
- **Amends:** [0170](0170-documentation-a-person-leaves-out-of-one-scope.md) (items 1, 2, 3, 5
  and 6)

## Context

ADR 0170 had init propose leaving the root's documentation out of a repository's one scope and
never write it, since init can't see a check that reads files it doesn't name. In practice the
proposal was never taken up: on three agent clouds, a repository of one scope skipped none of its
3 checks after a change to only `README.md`, and all 3 once a scope left `*.md` out. A change to
the README is the commonest cheap change there is, and saved nothing.

ADR 0170 also proposed nothing at all wherever any file named a tool that reads Markdown, such as
dprint run by a job init doesn't wrap: such a tool only matters when hushrun can skip it.

The maintainers decided that init writes the exclusion, and that whoever wants a file back
changes `hushrun.yaml`. What it leaves out stays narrow: a file left out wrongly makes a check
skip that should have run, which is the one mistake hushrun must not make (C-14). So when in
doubt, a file stays in.

## Decision

1. **init writes it.** Where init keeps one scope, `hushrun.yaml` has no scopes, deploy or
   artifacts of its own, init can write `hushrun.yaml` (an origin remote names the repository,
   and the file, if any, parses), and a check runs through hushrun once init is done, it leaves
   out the documentation nothing names. A repository already set up gets the same with its other
   edits.
2. **What counts as documentation.** At the root, by name: each Markdown, text (`.txt`),
   reStructuredText and AsciiDoc file, and the licence and its kind whatever their extension:
   `LICENSE*`, `LICENCE*`, `NOTICE*`, `COPYING*`, `AUTHORS*`, `CONTRIBUTORS*`, `PATENTS*`; and
   `docs/**`. Never a text file a build reads by its place, as `CMakeLists.txt`,
   `requirements*.txt`, `constraints*.txt` and `runtime.txt` are, nor `AGENTS.md`, which init
   writes, so that a second init finds what the first left. Nothing else: no manifest, lockfile,
   tool configuration or other data file (`.json`, `.xml`, `.yaml`, …), since hushrun can't show
   that nothing in the build reads one. ADR 0170's rule 4 holds as it was: a file stays in when
   any file git tracks names it, outside the documentation, prose aside.
3. **Readers, per check.** A wrapped check reads the documentation when its command runs a tool
   that reads Markdown files, or every file, without naming them: ADR 0170's list, and Spotless;
   ESLint, where the repository names its Markdown plugin; and, where the repository configures
   or names such a tool anywhere it says what runs, a command that starts what hushrun doesn't
   follow: a task runner, a package manager's script, a shell, a script of its own, a Cargo
   subcommand other than its own build, test and lint ones, Gradle or Maven. A tool that runs
   outside hushrun, in a job init doesn't wrap, never skips, and changes nothing.
4. **The scopes.** `code`, of every file but the documentation, and, when a wrapped check reads
   it, `all`, of every file:

   ```yaml
   scopes:
     code:
       include:
         - "**"
       exclude:
         - "README.md"
         - "docs/**"
     all:
       include:
         - "**"
   ```

   Each line init wraps, a package.json script's and a CI file's, names its scope: `--scope all`
   for a reader, `--scope code` for the rest, and so does each line init suggests. Files are
   listed by name, so that one added later stays in until a person adds it.
5. **What init leaves as it is.** A line that runs through hushrun already, without `--scope`,
   takes the only scope. So the exclusion is written unless such a line reads the documentation,
   or a new reader needs `all` beside such lines; then init leaves the documentation in and says
   why: `init leaves <files> in the one scope, though nothing names them: <why>, so a change to
   only those runs every check.`
6. **The run's guard.** A run of a check that reads the documentation, under a scope that leaves
   Markdown out, runs without skipping: `<NAME> running: dprint reads Markdown, which scope code
   leaves out; run it with --scope all`. It records nothing under that scope's key, where a pass
   would skip the next run after a change to only the documentation, and asks the server nothing;
   its last line is `<NAME> passed in <time>; not recorded: <the same words>`. A scope leaves the
   documentation out when its own `exclude` takes out a file of item 2's that its `include` holds
   (and `digest.exclude` doesn't take out); the check reads it as item 3 says, with what the
   repository's files say read only when that could change the answer. `--scope <scope>` names
   `all`, else the first other scope that holds every such file; with none, `run it under a scope
   that holds it`. `documentation` stands for `Markdown` when no file left out is Markdown. One
   function decides it (`cmd/setup/docs.rs`'s `unread`), and the run, `hushrun ready` (`ci`, `it
   runs every time, and nothing is recorded: …`, since asking for a run would never end) and
   `hushrun why NAME` (`<NAME> runs: …`) each call it. This machine's record of the check
   (ADR 0175), which is never a verdict, still keeps the run, so that `why` can say it.
7. **The plan says exactly which files, and how to put one back:** `init leaves README.md and docs/
   out of scope code, which the wrapped checks run under: nothing in the repository names them, so
   a change to only those skips the checks.`, with `A check that runs dprint runs under scope all,
   of every file, since it may read them.` when one does, then `To put a file back, take it out of
   exclude in hushrun.yaml; hushrun init --keep-docs leaves them in.` Under `hushrun.yaml`: `scope
   code: every file but <files>` and `scope all: every file, for the checks that run <tools>`. The
   plan's JSON gives the scopes with `dir`, `include` and `exclude`, and `code`'s `leaveOut`.
8. **`--keep-docs`** keeps every file in the one scope, as before.
9. **doctor** says, where init would leave the documentation out, as it decides it: `ok  scopes
   one scope, every file: a change to only README.md runs every check; hushrun init leaves
   documentation out`.

## Consequences

- On a freshly initialised repository of one scope, a change to only the README skips every
  check that doesn't read it. A change to a manifest or a tool's configuration runs them, as
  before.
- A test that reads every file of the repository, which init can't see, may now skip after a
  change to the documentation. Its people take the file out of `exclude`, or run init with
  `--keep-docs`.
- Each check runs once more, under its new scope's key.
- Once `hushrun.yaml` declares scopes, a second init leaves them as they are.
- A person who runs a reader by hand under `--scope code`, a line init never writes, doesn't skip
  it after a change to the documentation, and the run says which scope to use (item 6). Such a
  run records nothing, so it runs every time until its line names the scope.
- `hushrun why NAME` and `hushrun ready` take the documentation and its readers from the same
  functions as init (C-176): a change to only `AUTHORS` or a `.txt` file at the root is one a
  scope could leave out, and one to `AGENTS.md` isn't.
