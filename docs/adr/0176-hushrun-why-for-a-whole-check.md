# 0176. `hushrun why NAME` for a whole check

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-176 new; C-37 changed (UNIT is optional); C-22 (a note of `ready`)
- **Relies on:** [0175](0175-what-this-machine-remembers-of-a-check.md)
- **Amended by:** [0181](0181-documentation-init-leaves-out-of-one-scope.md) (item 2: the
  documentation and its readers are init's, by the same functions)

## Context

`hushrun why` answered for one test file of a check with `tests` on. Most checks have no test files
hushrun observes, and the commonest question is plainer: why did this check run? A repository with
one scope runs every check on a change to its README, and nothing said so: in a benchmark on three
agent clouds, a single-scope repository skipped none of its three checks on a README edit, and
all three once a scope left the root's Markdown out.

ADR 0175 keeps, per check, the key and git tree of each run here. With the tree of the last pass
and the worktree's, one `git diff-tree` names what changed.

## Decision

1. **`hushrun why NAME`** with no test file answers for the whole check, on the worktree: why it
   ran (its newest run here was under the key it has now) or would run, from its record and the
   files in its scope that differ between its last pass's tree and the worktree's, e.g. `test ran:
   only README.md changed since it last passed here`.
2. **What a scope would have saved.** When every such file is documentation (the root's prose, the
   licence and its notices, `docs/**`) and nothing in the command says it reads it (a word that
   starts a tool that reads prose, or the file's name), it adds: `Nothing hushrun can read says
   test reads it; a scope that leaves it out would have skipped this run: hushrun init leaves
   documentation out`. Since ADR 0181, the documentation is what init leaves out, and its readers
   are what init runs under a scope of every file: both are `cmd/setup/docs.rs`'s functions, which
   init, the run, `why` and `ready` call; there is no second list.
3. **One `git diff-tree`, in `why` and `ready` only.** A run never starts it: it would cost every
   run a git start to say something nobody asked. `hushrun ready` says the same line, as a note,
   for a check it would run when only documentation changed since its last pass here.
4. **Git may have pruned the old tree.** The trees the digest writes are reachable from nothing,
   and `git gc` prunes them. Then `git diff-tree` fails, and the answer says less, `test ran: its
   files changed since it last passed here, 2 h ago`, with no error.
5. **It reads, and writes nothing,** as `hushrun why` always has (ADR 0061); never in CI, where no
   record is kept.

## Consequences

- The wording names `hushrun init` as what leaves documentation out. Where init doesn't yet, the
  line is a pointer to a scope a person can write.
- Keeping a ref to each tree would keep the answer exact for longer, at the cost of objects git
  can never prune: not done.

## Alternatives considered

- **Diff the digests' manifests instead of git trees.** The record would have to keep every file's
  hash per run; a tree id is 40 characters and git already holds the rest.
- **Say it in the run's line.** A run doesn't know what the last pass's files were without a git
  start, and a line on every run is noise; `why` is where the question is asked.
