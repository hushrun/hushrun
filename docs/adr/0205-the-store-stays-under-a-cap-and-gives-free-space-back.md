# 0205. The store stays under a cap and gives free space back

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-245 new; B-14, B-21 and B-22 changed
- **Amends:** [0076](0076-compiled-crates-are-reused-between-worktrees.md) decision 9 ("there is
  no size limit")

## Context

ADR 0076 kept the local store by one rule: a block unused for 15 days is deleted (B-14), and
nothing is stored while the store's volume has less than 10 GB free (B-22). There is no limit on
the store's size. The floor stops new blocks; it never deletes one.

On 2026-12-05, on a Mac with a 926 GiB disk (994 GB) shared by about ten worktrees of this
repository and another project, `hushrun build status` said the store held 131.8 GB in 9,447
blocks, every one used that day: 111 GB built by this repository, 20 GB by the other. Twice that
day the disk reached 100%: Docker Desktop's virtual machine went read-only and crashed, Postgres
had to recover, and agents' test runs died with `ENOSPC`. The floor kept the store from writing
the last 10 GB; the store had already taken the space before that.

A read of every block's record and last use that day (nothing written) gave:

| | |
|---|---|
| blocks, apparent size | 9,447, 131.8 GB |
| a block's size | median 0.59 MB, 99th percentile 189 MB, largest 564 MB |
| used in the last hour | 11.2 GB |
| used in the last 3 hours | 36.0 GB |
| used in the last 6 hours | 89.6 GB |
| used in the last 12 hours | 131.7 GB |
| reading every record and `used` | 2.17 s with nothing cached, 0.34 s cached |

Age alone can't bound a store that fills in a day: with 15 days, or one, every block here would
have stayed.

Two facts shape the design. The store is shared by many processes at once with no store-wide
lock (B-13), and a reuse dates a block's use only after its files are in place (B-12), so a block
being read can look unused; B-14's expiry, which renames a block by its last use, could already
take a block from under a reuse that began on a block more than 15 days old, and an eviction by
size would do so all day. And on APFS a block's files are clones of the outputs they were stored
from (`fs::copy` clones there), so while a target folder still holds those outputs, deleting the
block frees nothing: the store's apparent size overstates what deleting it gives back.

## Decision

1. **A cap that follows the machine** (B-245). The store stays under `max_gb` gigabytes, or a
   tenth of its volume's size when nobody set one: 99 GB on this Mac, 25 GB on a 256 GB laptop,
   200 GB on a 2 TB disk. On this Mac a trim to nine tenths of the cap, 89 GB, keeps about the
   last 6 hours of use (89.6 GB was used in the last 6 hours); the 39 GB above it are blocks no
   build had touched for half a day. A fixed default doesn't follow the machine: ccache's 5 GB or
   sccache's 10 GB hold less than one worktree's build of this repository (about 11 GB each:
   111 GB over ten), and 20 GB here would keep under 2 hours of use while a 256 GB laptop would
   give it a twelfth of its disk. 5% (50 GB here) keeps about 3.5 hours, which loses reuse between
   worktrees an agent comes back to in an afternoon. `max_gb: 0` turns the cap off, as
   `min_free_gb: 0` turns the floor off, and `HUSHRUN_BUILD_MAX_GB` sets it for one command, as
   `HUSHRUN_BUILD_KEEP_DAYS` does the kept days. A store that goes with its job (CI, B-31) or its
   bake (B-72) has no cap; free space still trims it.
2. **Free space given back above the floor.** Below twice `min_free_gb` free (20 GB unless set)
   the store evicts until three times the floor is free (30 GB): 10 GB of room before the floor
   stops new blocks, and 10 GB more before the disk is full, where the incidents above had none. A
   store is a cache: a disk that runs out kills the person's other programs, and a block evicted
   costs one compile. Because a block may share its bytes with a target folder, the trim reads
   the volume after each block it removes instead of adding up the sizes it removed, and evicts at
   most twice the shortfall in apparent size per trim, so a store of clones isn't emptied in one
   go for space it can't give back.
3. **Least recently used first; never what a build holds.** The order is the last use B-14
   already records. A block used in the last 10 minutes stays: a build still running may read it
   again (cargo test after cargo build). A block waiting to go up (B-29) goes after every other,
   so an upload is lost to the cap only when nothing else is left. And a block someone is reading
   is never moved: `Store::block` takes a shared lock on the block's record, `block.json`, which it
   opens anyway, before it checks the files, and the `Block` it returns holds it until dropped (the C and C++ launcher's hit keeps
   a clone of it while it serves the files); an eviction takes the lock alone, without waiting,
   and passes over a held block. A lookup that meets an eviction under way waits for it, finds no
   block and compiles (B-19). B-14's expiry goes through the same eviction, so it no longer takes
   a block from under a reuse either. The lock costs a reader a `flock` and a `stat`. A reader
   makes no file for it: the first version locked a `use.lock` each lookup created in the
   block's folder, and a lookup that found the folder by its path just before a discard moved it
   into `trash/` could create that file there after the delete had listed the folder, so the
   delete failed with "directory not empty" (a store test that discards and publishes a block
   200 times under readers failed so, once, in a full test run).
4. **When, and at what cost.** A trim runs after every run (beside B-14's sweep) and before any
   block of any kind is stored (`Current::low_space`, which every adapter's floor check now calls),
   when it is due: 10 minutes after the last began, or one minute after while free space is under
   twice the floor. Until then a store pays one small read and the `statvfs` the floor already
   made. One process trims at a time (`trim.lock`, taken without waiting); its stamp is written
   whole before anything goes, under that lock, as the sweep's is, so a trim that couldn't free
   enough doesn't run again on the next block. A trim reads every record once: 0.34 s cached and
   2.2 s cold for this store, at most once every 10 minutes, and its deletes cost what B-14's do.
5. **What a person sees.** `hushrun build status` says the cap beside the size (`size 131.8 GB in
   9447 blocks, of at most 99 GB`) and a `limit` line with the free-space rule. A run whose trims
   removed blocks says so once, in plain words, with how many, how much and why. Each compile's
   trim appends what it did to the run's session folder, which the run reads at its end.

## Consequences

- On this Mac the first trim after the update removes about 42 GB of blocks unused for half a
  day, and the store then stays near 89 to 99 GB; when anything else fills the disk below 20 GB
  free, the store gives back what it can before the floor stops it.
- A build that comes back to a worktree after more than about 6 hours of heavy building elsewhere
  compiles what was evicted, once.
- `build.json` holds `max_gb` only once someone writes it: every hushrun up to 0.25.1 refuses a
  field it doesn't know, so a file with it stops those from reading the settings, as `cc_maps:
  false` does.
- A block's folder holds what it held before: the lock is its record's, so blocks stored by
  earlier versions are held the same way, and a store this user can only read is held too.
- A reader that holds a block for long (a relay packing a large block) keeps it from the trim for
  that long; the trim moves on to the next block.

## Alternatives considered

- **A size limit only, no free-space trim.** The incidents were a full disk, not a large store:
  with another program filling the disk the store would still have taken it to 100% minus the
  floor.
- **Free space only, no cap.** The store would grow until the disk is nearly full on every
  machine, and every other program's space would be what the store left.
- **A ledger of the store's size, updated by each publish.** A second home for a number the blocks
  already say, which concurrent publishes and crashes would make disagree with them. The trim adds
  the records up instead, at most every 10 minutes.
- **Protecting a running build by its run's start** (every block used since the oldest live run
  began). A run of `cargo watch` that lives for days would keep the whole store; the lock and the
  10 minutes protect what is read and what is likely to be read again.
- **Deleting by the space a block owns alone** (APFS's private size per file). One `getattrlist`
  per file of 9,447 blocks on every trim, on one file system; measuring the volume as the trim goes
  gives the same answer for free space on every file system.
