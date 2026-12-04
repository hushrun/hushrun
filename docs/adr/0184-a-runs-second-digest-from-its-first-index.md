# 0184. A run's second digest starts from its first one's index

- **Status:** proposed; built
- **Date:** 2026-12-04
- **Rules:** D-10 (relies on), C-14 (relies on)

## Context

Every `hushrun run` digests the worktree before COMMAND, and again after it to see that the files
didn't change while it ran (C-14). D-10 builds the tree `git add -A && git commit` would record in
a temporary index: one git to ask where the index is and whether it is split (`rev-parse`), a copy
of the index, then `git add -A` and `git write-tree`. Measured on a laptop, of a 68 ms digest of a
dirty worktree, 64 ms were those three git starts; listing and hashing were about 3 ms. A run on a
dirty tree started git seven times.

The second digest redid all of it: the same question, a new copy of the real index, and `git add
-A` hashing again every file the real index doesn't know as they are (new files, edits), though
the first digest had just hashed them.

## Decision

1. **gix says where the index is.** The repository is open with gix already; its index path is
   what `rev-parse --git-path index` answers, so git isn't asked. Except where a variable git
   reads names another place (`GIT_DIR`, `GIT_INDEX_FILE`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, as
   in a git hook), which gix was opened without, and where the index's folder holds a shared index
   (`sharedindex.*`): only git can say whether the index refers to it, so git is asked as before,
   and a split index still starts from HEAD.
2. **The second digest starts from the first one's index.** A process keeps the temporary index of
   its last worktree digest, with the stamp of the real index it was copied from: its size,
   modification time and file (device and inode). git writes an index by renaming a new file over
   it, so any write to it changes the stamp. The next digest of the same repository starts from
   the kept index while the real index has the same stamp; `git add -A` then hashes only what
   changed since, and nothing is copied. Otherwise it copies the real index, as before. The kept
   index is taken out while a digest uses it and put back only when the digest succeeded, so a
   failed digest leaves nothing to start from.
3. **What can differ.** `git add -A` keeps a file the index tracks even when it is ignored. A file
   the first digest added that an ignore rule written during COMMAND now covers stays in the second
   digest, where a fresh one would leave it out. It was there, unchanged, when COMMAND ran, so the
   second digest saying the files didn't change is what C-14 asks; a fresh digest would only have
   withheld the record. A file the person stops tracking (`git rm --cached`) changes the real
   index, so the next digest copies it again.

## Consequences

- A run on a dirty tree starts git five times, where it started it seven: no `rev-parse` in
  either digest, and the second one hashes only what COMMAND changed.
- The golden vectors digest each worktree twice, fresh and from the kept index, and both must
  agree; a test changes the files between two digests and compares the second with a fresh one.
- A process that wants a fresh copy calls `git::forget_kept_index`.
