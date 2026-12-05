//! The store's bound (B-245): a size it stays under and free space it gives back, the least
//! recently used blocks first.
//!
//! B-14's expiry deletes by age alone, once a day; B-22's floor only stops new blocks. Neither
//! keeps a day of heavy building from filling the disk. The trim does: when the store is over its
//! cap, or its volume has less free space than twice the floor, it evicts the blocks used least
//! recently, never one used in the last [`RECENT`] and never one someone holds
//! ([`crate::store::Hold`]), until the store is at nine tenths of the cap and the volume has
//! three times the floor free.
//!
//! When: after every run (at most every [`EVERY`]), and before a block is stored, which costs a
//! stamp's read and a `statvfs` until a trim is due. A trim is due [`EVERY`] after the last one
//! began, or [`PRESSED_EVERY`] after it while free space is under the start. One process trims a
//! store at a time (`trim.lock`, taken without waiting: another trimming is a trim done); the
//! stamp is written first, under that lock, so a trim that can't free enough doesn't run again on
//! the next block. Every move of a block is [`Store`]'s; this module decides when and which.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::outbox::Outbox;
use crate::store::{Evicted, Space, Store, Usage};

/// The file in the store's folder that says when a trim last began, as the sweep's stamp does.
pub const TRIMMED: &str = "trimmed";
/// The lock one trimming process holds, at the store's root.
const LOCK: &str = "trim.lock";
/// In a run's session folder: what the trims its compiles made did, one JSON line each.
const RECORDS: &str = "trimmed.jsonl";
/// The cap unless the settings name one, in percent of the store's volume.
pub const DEFAULT_PERCENT: u64 = 10;
/// A trim is due this long after the last one began.
pub const EVERY: Duration = Duration::from_secs(10 * 60);
/// While free space is under the start, a trim is due this long after the last one began.
pub const PRESSED_EVERY: Duration = Duration::from_secs(60);
/// A block used this recently is never evicted: a build that is still running may read it again.
pub const RECENT: Duration = Duration::from_secs(10 * 60);
/// A gigabyte as the settings' `max_gb` and `hushrun build status` count it.
const GB: u64 = 1_000_000_000;
/// A gigabyte as `min_free_gb` counts it (B-22).
const FLOOR_GB: u64 = 1 << 30;

/// How large the store may grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    /// A share of its volume's size, in percent.
    Percent(u64),
    /// So many bytes.
    Bytes(u64),
    /// No cap: only free space trims.
    None,
}

/// The store's bound: its cap and the free-space floor the target is drawn from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    /// How large the store may grow.
    pub cap: Cap,
    /// B-22's floor, in bytes: nothing is stored below it. 0: no free-space trim either.
    pub floor: u64,
}

impl Bound {
    /// The bound the settings say: `max_gb` unset is [`DEFAULT_PERCENT`] of the volume, 0 is
    /// no cap, and `min_free_gb` the floor.
    pub fn of(max_gb: Option<u32>, min_free_gb: u32) -> Bound {
        Bound {
            cap: match max_gb {
                None => Cap::Percent(DEFAULT_PERCENT),
                Some(0) => Cap::None,
                Some(gb) => Cap::Bytes(u64::from(gb).saturating_mul(GB)),
            },
            floor: u64::from(min_free_gb).saturating_mul(FLOOR_GB),
        }
    }

    /// The cap in bytes on a volume of `total` bytes, or `None`: the one definition the trim
    /// and `hushrun build status` read.
    pub fn cap_bytes(&self, total: u64) -> Option<u64> {
        match self.cap {
            Cap::Percent(percent) => Some(total / 100 * percent),
            Cap::Bytes(bytes) => Some(bytes),
            Cap::None => None,
        }
    }

    /// Below this much free space the store gives some back: twice the floor.
    pub fn start_free(&self) -> u64 {
        self.floor.saturating_mul(2)
    }

    /// A trim for free space stops once this much is free: three times the floor.
    pub fn stop_free(&self) -> u64 {
        self.floor.saturating_mul(3)
    }

    /// Whether `free` bytes free is under the start.
    pub fn pressed(&self, free: u64) -> bool {
        self.floor > 0 && free < self.start_free()
    }
}

/// What a trim did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trimmed {
    /// Whether it ran: false when it wasn't due, another process was trimming, or its stamp
    /// couldn't be written.
    #[serde(skip)]
    pub ran: bool,
    /// Blocks evicted.
    pub blocks: u64,
    /// Their apparent size, in bytes.
    pub bytes: u64,
    /// The cap it kept to, when the store was over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<u64>,
    /// The free space under which it began, when the volume had less.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_free: Option<u64>,
    /// Blocks it passed over because someone held them.
    #[serde(skip)]
    pub held: u64,
    /// Blocks it couldn't evict.
    #[serde(skip)]
    pub errors: u64,
}

impl Trimmed {
    /// The sum of two trims of one run, the later one's cap and start winning.
    pub fn and(self, later: Trimmed) -> Trimmed {
        Trimmed {
            ran: self.ran || later.ran,
            blocks: self.blocks + later.blocks,
            bytes: self.bytes.saturating_add(later.bytes),
            cap: later.cap.or(self.cap),
            start_free: later.start_free.or(self.start_free),
            held: self.held + later.held,
            errors: self.errors + later.errors,
        }
    }

    /// The run's one line when blocks were evicted, in plain words; `None` when none was.
    pub fn line(&self) -> Option<String> {
        if self.blocks == 0 {
            return None;
        }
        let what = if self.blocks == 1 {
            format!("1 block ({}) used least recently was", size(self.bytes))
        } else {
            format!(
                "{} blocks ({}) used least recently were",
                self.blocks,
                size(self.bytes)
            )
        };
        let why = match (self.cap, self.start_free) {
            (Some(cap), Some(start)) => format!(
                "to keep it under {} and because the disk had less than {} free",
                size(cap),
                gb_floor(start)
            ),
            (Some(cap), None) => format!("to keep it under {}", size(cap)),
            (None, Some(start)) => {
                format!("because the disk had less than {} free", gb_floor(start))
            }
            (None, None) => "to keep it within its bound".to_string(),
        };
        Some(format!("build: {what} removed from the store, {why}"))
    }
}

/// A size as people read it: bytes, KB, MB, GB or TB, in thousands as file managers count;
/// what `hushrun build status` writes too.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    // Tenths of the unit, in whole numbers.
    let mut unit = 0;
    let mut scaled = bytes;
    while scaled >= 1_000_000 && unit < UNITS.len() - 1 {
        scaled /= 1000;
        unit += 1;
    }
    let tenths = scaled / 100;
    if tenths < 100 {
        format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
    } else {
        format!("{} {}", tenths / 10, UNITS[unit])
    }
}

/// Free space as B-22's line says the floor: whole gigabytes of `min_free_gb`.
fn gb_floor(bytes: u64) -> String {
    format!("{} GB", bytes / FLOOR_GB)
}

/// Trims the store at `now` when a trim is due: [`EVERY`] after the last began, or
/// [`PRESSED_EVERY`] while free space is under the start. Before a block is stored and after a
/// run; it never fails either: errors are counted.
pub fn maybe(store: &Store, now: SystemTime, bound: &Bound) -> Trimmed {
    maybe_with(store, now, bound, &|| store.space())
}

/// [`maybe`], with the volume read through `space`.
pub fn maybe_with(
    store: &Store,
    now: SystemTime,
    bound: &Bound,
    space: &dyn Fn() -> io::Result<Space>,
) -> Trimmed {
    let pressed = || space().is_ok_and(|space| bound.pressed(space.free));
    if !due(store, now, pressed()) {
        return Trimmed::default();
    }
    let Some(_lock) = lock(store) else {
        return Trimmed::default();
    };
    // Under the lock, again: another process may have trimmed since.
    if !due(store, now, pressed()) {
        return Trimmed::default();
    }
    trim_locked(store, now, bound, space)
}

/// Trims the store at `now` whenever it last did, as `hushrun build clean --older` sweeps: the
/// stamp is still written first, under the lock.
pub fn force(
    store: &Store,
    now: SystemTime,
    bound: &Bound,
    space: &dyn Fn() -> io::Result<Space>,
) -> Trimmed {
    let Some(_lock) = lock(store) else {
        return Trimmed::default();
    };
    trim_locked(store, now, bound, space)
}

/// Whether a trim is due at `now`, by the stamp: none, one after `now` (a clock set back), one
/// [`EVERY`] old, or one [`PRESSED_EVERY`] old while `pressed`.
fn due(store: &Store, now: SystemTime, pressed: bool) -> bool {
    let Some(last) = crate::sweep::read_stamp_named(store, TRIMMED) else {
        return true;
    };
    match now.duration_since(last) {
        Err(_) => true,
        Ok(since) => since >= EVERY || (pressed && since >= PRESSED_EVERY),
    }
}

/// The trim's lock, taken without waiting; `None` while another process holds it, or with no
/// store yet (nothing to trim). A file system without locks trims unlocked: two trims at once
/// evict safely, each block under its own lock.
fn lock(store: &Store) -> Option<File> {
    if !store.root().is_dir() {
        return None;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(store.root().join(LOCK))
        .ok()?;
    match file.try_lock() {
        Ok(()) | Err(fs::TryLockError::Error(_)) => Some(file),
        Err(fs::TryLockError::WouldBlock) => None,
    }
}

/// The trim itself, under the lock: the stamp, then the least recently used blocks out until
/// the store is at nine tenths of its cap and the volume has [`Bound::stop_free`] free. For free
/// space it evicts at most twice the shortfall in apparent size: a block whose files are clones
/// of outputs a target folder still holds gives back nothing until those go, and the next trim,
/// a minute later at the soonest, goes on if free space is still short.
fn trim_locked(
    store: &Store,
    now: SystemTime,
    bound: &Bound,
    space: &dyn Fn() -> io::Result<Space>,
) -> Trimmed {
    let mut report = Trimmed::default();
    // Without a stamp every store would trim: none does.
    if crate::sweep::write_stamp_named(store, TRIMMED, now).is_err() {
        return report;
    }
    report.ran = true;
    let Ok(volume) = space() else {
        return report;
    };
    let mut blocks = store.usage();
    let mut size = blocks
        .iter()
        .fold(0u64, |sum, block| sum.saturating_add(block.bytes));
    let cap = bound.cap_bytes(volume.total);
    let over = cap.is_some_and(|cap| size > cap);
    let low = bound.pressed(volume.free);
    if !over && !low {
        return report;
    }
    report.cap = cap.filter(|_| over);
    report.start_free = low.then(|| bound.start_free());
    let size_goal = cap.map_or(u64::MAX, |cap| cap / 10 * 9);
    let free_goal = bound.stop_free();
    let free_budget = free_goal.saturating_sub(volume.free).saturating_mul(2);
    let mut free = volume.free;
    let mut freed_for_space = 0u64;
    // B-29: a block waiting to go up goes last, so that the cap or the disk is never the reason
    // an upload is lost while anything else could go.
    let pending = Outbox::new(store).pending();
    blocks.sort_by(|a, b| {
        (pending.contains(&a.key), a.last_use, a.key).cmp(&(
            pending.contains(&b.key),
            b.last_use,
            b.key,
        ))
    });
    let recent = now.checked_sub(RECENT);
    for Usage {
        dir,
        bytes,
        last_use,
        ..
    } in blocks
    {
        let for_size = over && size > size_goal;
        let for_space = low && free < free_goal && freed_for_space < free_budget;
        if !for_size && !for_space {
            break;
        }
        if recent.is_none_or(|recent| last_use.is_some_and(|last| last >= recent)) {
            continue;
        }
        // Used since the scan, by anyone: it stays.
        match store.evict_if(&dir, |now_last| now_last > last_use) {
            Ok(Evicted::Gone) => {
                report.blocks += 1;
                report.bytes = report.bytes.saturating_add(bytes);
                size = size.saturating_sub(bytes);
                if for_space {
                    freed_for_space = freed_for_space.saturating_add(bytes);
                }
                if low {
                    free = space().map_or(free, |space| space.free);
                }
            }
            Ok(Evicted::Held) => report.held += 1,
            Ok(Evicted::Kept | Evicted::Missing) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => report.errors += 1,
        }
    }
    store.remove_empty_shards();
    report
}

/// Adds what a trim made by one of a run's compiles did to the run's session folder, for the
/// run's line (one JSON line, appended). Nothing when it evicted nothing; a folder that's gone
/// (a compile outside a run) is no error.
pub fn record(folder: &Path, trimmed: &Trimmed) {
    if trimmed.blocks == 0 {
        return;
    }
    let Ok(mut line) = serde_json::to_vec(trimmed) else {
        return;
    };
    line.push(b'\n');
    let _ = OpenOptions::new()
        .append(true)
        .open(folder.join(RECORDS))
        .or_else(|err| match err.kind() {
            io::ErrorKind::NotFound if folder.is_dir() => OpenOptions::new()
                .append(true)
                .create(true)
                .open(folder.join(RECORDS)),
            _ => Err(err),
        })
        .and_then(|mut file| file.write_all(&line));
}

/// What the trims of a run's compiles did, summed, from its session folder.
pub fn recorded(folder: &Path) -> Trimmed {
    let Ok(text) = fs::read_to_string(folder.join(RECORDS)) else {
        return Trimmed::default();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Trimmed>(line).ok())
        .fold(Trimmed::default(), Trimmed::and)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewFile;
    use hushrun_core::Digest;
    use std::time::UNIX_EPOCH;

    /// Midnight UTC on day `n` after 2026-01-01.
    fn day(n: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_767_225_600 + n * 86_400)
    }

    fn minutes(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    fn key(n: u32) -> Digest {
        Digest::of(&n.to_le_bytes())
    }

    struct World {
        dir: tempfile::TempDir,
        store: Store,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("build"));
        World { dir, store }
    }

    impl World {
        /// Publishes block `n` of `size` bytes, last used `used`.
        fn publish(&self, n: u32, size: usize, used: SystemTime) {
            let source = self.dir.path().join(format!("source-{n}"));
            fs::write(&source, vec![n as u8; size]).unwrap();
            let file = NewFile {
                name: "lib.rlib".into(),
                source,
            };
            let description = serde_json::json!({ "repository": "r" });
            self.store
                .publish(&key(n), &description, &[file], used)
                .unwrap();
        }

        fn has(&self, n: u32) -> bool {
            self.store.last_used(&key(n)).is_some()
        }
    }

    /// A volume of 1 TB whose free space is `free`, which grows by what the store loses below
    /// `size`, the store's size when it was made.
    fn volume<'a>(w: &'a World, free: u64) -> impl Fn() -> io::Result<Space> + 'a {
        let start = stored(w);
        move || {
            Ok(Space {
                free: free + start.saturating_sub(stored(w)),
                total: 1_000_000_000_000,
            })
        }
    }

    fn stored(w: &World) -> u64 {
        w.store.usage().iter().map(|u| u.bytes).sum()
    }

    fn capped(bytes: u64) -> Bound {
        Bound {
            cap: Cap::Bytes(bytes),
            floor: 0,
        }
    }

    // covers: B-245
    #[test]
    fn a_store_over_its_cap_loses_the_least_recently_used_blocks_down_to_nine_tenths() {
        let w = world();
        // Ten blocks of 100 bytes, block n last used on day n.
        for n in 0..10 {
            w.publish(n, 100, day(u64::from(n)));
        }
        let trimmed = force(&w.store, day(20), &capped(800), &volume(&w, u64::MAX / 2));
        assert!(trimmed.ran);
        // 1000 bytes, cap 800: down to 720, so the three used least recently go.
        assert_eq!(trimmed.blocks, 3, "{trimmed:?}");
        assert_eq!(trimmed.bytes, 300);
        assert_eq!(trimmed.cap, Some(800));
        assert_eq!(trimmed.start_free, None);
        for n in 0..3 {
            assert!(!w.has(n), "block {n}");
        }
        for n in 3..10 {
            assert!(w.has(n), "block {n}");
        }
        assert_eq!(
            fs::read_dir(w.store.root().join("trash")).unwrap().count(),
            0
        );
        // Under the cap now: the next trim removes nothing.
        let again = force(&w.store, day(20), &capped(800), &volume(&w, u64::MAX / 2));
        assert!(again.ran);
        assert_eq!(again.blocks, 0);
    }

    // covers: B-245
    #[test]
    fn a_block_someone_holds_is_never_evicted_and_goes_once_let_go() {
        let w = world();
        for n in 0..4 {
            w.publish(n, 100, day(u64::from(n)));
        }
        // A reader of block 0, the least recently used, holds it while it copies its files.
        let reading = w.store.block(&key(0)).unwrap().unwrap();
        assert!(reading.hold().is_held());
        let trimmed = force(&w.store, day(20), &capped(250), &volume(&w, u64::MAX / 2));
        assert_eq!(trimmed.held, 1, "{trimmed:?}");
        assert!(w.has(0));
        assert!(fs::read(&reading.files[0].path).is_ok());
        // The next ones went in its place: 400 down to 225 takes two.
        assert!(!w.has(1) && !w.has(2));
        assert!(w.has(3));
        // So does the sweep's expiry: a block unused for the kept days stays while it is held.
        let swept = crate::sweep::force(&w.store, day(40), 15);
        assert_eq!(swept.blocks, 1, "{swept:?}");
        assert!(w.has(0));
        assert!(!w.has(3));
        drop(reading);
        assert_eq!(crate::sweep::force(&w.store, day(41), 15).blocks, 1);
        assert!(!w.has(0));
    }

    // covers: B-245
    #[test]
    fn a_hold_is_kept_by_a_clone_of_it_after_the_block_is_dropped() {
        let w = world();
        w.publish(0, 100, day(0));
        let hold = w.store.block(&key(0)).unwrap().unwrap().hold();
        assert_eq!(
            force(&w.store, day(20), &capped(10), &volume(&w, u64::MAX / 2)).blocks,
            0
        );
        assert!(w.has(0));
        drop(hold);
        assert_eq!(
            force(&w.store, day(20), &capped(10), &volume(&w, u64::MAX / 2)).blocks,
            1
        );
    }

    // covers: B-245
    #[test]
    fn free_space_under_twice_the_floor_evicts_until_three_times_the_floor_is_free() {
        let w = world();
        for n in 0..10 {
            w.publish(n, 100, day(u64::from(n)));
        }
        // Floor 100 bytes: under 200 free the store gives back until 300 are.
        let bound = Bound {
            cap: Cap::None,
            floor: 100,
        };
        let trimmed = force(&w.store, day(20), &bound, &volume(&w, 150));
        assert_eq!(trimmed.blocks, 2, "{trimmed:?}");
        assert_eq!(trimmed.start_free, Some(200));
        assert_eq!(trimmed.cap, None);
        assert!(!w.has(0) && !w.has(1));
        assert!(w.has(2));
        // With enough free, nothing goes, whatever the size.
        let roomy = force(&w.store, day(20), &bound, &volume(&w, 250));
        assert!(roomy.ran);
        assert_eq!(roomy.blocks, 0);
    }

    // covers: B-245
    #[test]
    fn free_space_that_doesnt_come_back_stops_at_twice_the_shortfall() {
        let w = world();
        for n in 0..10 {
            w.publish(n, 100, day(u64::from(n)));
        }
        let bound = Bound {
            cap: Cap::None,
            floor: 100,
        };
        // Every block's files are clones of outputs still in a target folder: evicting them
        // gives back nothing. A shortfall of 150 bytes takes 300 bytes of blocks, not all.
        let stuck = || {
            Ok(Space {
                free: 150,
                total: 1_000_000_000_000,
            })
        };
        let trimmed = force(&w.store, day(20), &bound, &stuck);
        assert_eq!(trimmed.blocks, 3, "{trimmed:?}");
        assert!(w.has(3));
    }

    // covers: B-245
    #[test]
    fn a_block_used_in_the_last_ten_minutes_stays_over_the_cap() {
        let w = world();
        let now = day(20);
        w.publish(0, 100, now - minutes(11));
        w.publish(1, 100, now - minutes(9));
        w.publish(2, 100, now);
        let trimmed = force(&w.store, now, &capped(10), &volume(&w, u64::MAX / 2));
        assert_eq!(trimmed.blocks, 1);
        assert!(!w.has(0));
        assert!(w.has(1) && w.has(2));
    }

    // covers: B-245, B-29
    #[test]
    fn a_block_waiting_to_go_up_goes_last() {
        let w = world();
        for n in 0..3 {
            w.publish(n, 100, day(u64::from(n)));
        }
        // Block 0, the least recently used, waits in the outbox; block 1 is claimed by a relay.
        let outbox = w.store.root().join(crate::outbox::OUTBOX);
        fs::create_dir_all(outbox.join("claimed/1-2")).unwrap();
        fs::write(outbox.join(format!("{}.json", key(0).hex())), b"{}").unwrap();
        fs::write(
            outbox.join(format!("claimed/1-2/{}.json", key(1).hex())),
            b"{}",
        )
        .unwrap();
        let trimmed = force(&w.store, day(20), &capped(150), &volume(&w, u64::MAX / 2));
        assert_eq!(trimmed.blocks, 2, "{trimmed:?}");
        assert!(!w.has(2), "the one nothing waits on goes first");
        assert!(!w.has(0), "then the oldest that waits");
        assert!(w.has(1));
    }

    // covers: B-245
    #[test]
    fn a_trim_is_due_every_ten_minutes_and_every_minute_while_free_space_is_short() {
        let w = world();
        for n in 0..10 {
            w.publish(n, 100, day(u64::from(n)));
        }
        let start = day(20);
        let bound = capped(950);
        let roomy = volume(&w, u64::MAX / 2);
        // 1000 bytes, cap 950: down to 855.
        let first = maybe_with(&w.store, start, &bound, &roomy);
        assert!(first.ran);
        assert_eq!(first.blocks, 2);
        // Over the cap again five minutes later: not due yet.
        w.publish(20, 300, start);
        assert!(!maybe_with(&w.store, start + minutes(5), &bound, &roomy).ran);
        assert!(w.has(2));
        // Ten minutes after the first, it is: 1100 down to 855, block 20 too recent to go.
        let later = maybe_with(&w.store, start + minutes(10), &bound, &roomy);
        assert!(later.ran);
        assert_eq!(later.blocks, 3);
        assert!(w.has(20));
        // Short of free space, a minute is enough, and less isn't.
        let short = Bound {
            cap: Cap::None,
            floor: 1000,
        };
        let tight = volume(&w, 100);
        let early = start + minutes(10) + Duration::from_secs(59);
        assert!(!maybe_with(&w.store, early, &short, &tight).ran);
        assert!(maybe_with(&w.store, start + minutes(11), &short, &tight).ran);
        // A clock set back before the stamp trims by its own time.
        assert!(maybe_with(&w.store, start, &bound, &roomy).ran);
    }

    // covers: B-245
    #[test]
    fn two_trims_at_once_agree_and_one_waits_for_nothing() {
        let w = world();
        for n in 0..40 {
            w.publish(n, 100, day(u64::from(n)));
        }
        let roomy = || {
            Ok(Space {
                free: u64::MAX / 2,
                total: 1_000_000_000_000,
            })
        };
        let reports: Vec<Trimmed> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| maybe_with(&w.store, day(60), &capped(2000), &roomy)))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        // 4000 bytes down to 1800: 22 blocks, by whichever trims ran.
        assert_eq!(reports.iter().map(|r| r.blocks).sum::<u64>(), 22);
        assert_eq!(reports.iter().map(|r| r.errors).sum::<u64>(), 0);
        assert_eq!(w.store.usage().len(), 18);
    }

    // covers: B-245
    #[test]
    fn without_a_stamp_written_nothing_is_evicted() {
        let w = world();
        w.publish(0, 100, day(0));
        fs::create_dir_all(w.store.root().join(TRIMMED).join("in the way")).unwrap();
        let trimmed = force(&w.store, day(20), &capped(10), &volume(&w, u64::MAX / 2));
        assert!(!trimmed.ran);
        assert!(w.has(0));
    }

    // covers: B-245
    #[test]
    fn the_cap_is_a_tenth_of_the_volume_unless_set_and_zero_is_none() {
        let tb = 1_000_000_000_000u64;
        let default = Bound::of(None, 10);
        assert_eq!(default.cap_bytes(tb), Some(100_000_000_000));
        // This Mac's 926 GiB volume: 99.4 GB.
        assert_eq!(default.cap_bytes(926 << 30), Some(99_428_492_900));
        assert_eq!(size(99_428_492_900), "99 GB");
        assert_eq!(default.start_free(), 20 << 30);
        assert_eq!(default.stop_free(), 30 << 30);
        assert_eq!(Bound::of(Some(50), 10).cap_bytes(tb), Some(50_000_000_000));
        assert_eq!(Bound::of(Some(0), 10).cap_bytes(tb), None);
        // A floor of 0 turns the free-space trim off with the floor.
        assert!(!Bound::of(None, 0).pressed(0));
        assert!(default.pressed((20 << 30) - 1));
        assert!(!default.pressed(20 << 30));
    }

    // covers: B-245
    #[test]
    fn a_run_says_once_what_its_trims_removed() {
        let dir = tempfile::tempdir().unwrap();
        let none = Trimmed::default();
        record(dir.path(), &none);
        assert!(!dir.path().join(RECORDS).exists());
        assert_eq!(recorded(dir.path()).line(), None);
        let cap = Trimmed {
            ran: true,
            blocks: 1200,
            bytes: 31_200_000_000,
            cap: Some(99_400_000_000),
            ..Trimmed::default()
        };
        record(dir.path(), &cap);
        let space = Trimmed {
            ran: true,
            blocks: 1,
            bytes: 400_000_000,
            start_free: Some(20 << 30),
            ..Trimmed::default()
        };
        record(dir.path(), &space);
        let total = recorded(dir.path());
        assert_eq!(total.blocks, 1201);
        assert_eq!(
            total.line().unwrap(),
            "build: 1201 blocks (31 GB) used least recently were removed from the store, to keep it under 99 GB and because the disk had less than 20 GB free"
        );
        assert_eq!(
            cap.line().unwrap(),
            "build: 1200 blocks (31 GB) used least recently were removed from the store, to keep it under 99 GB"
        );
        assert_eq!(
            space.line().unwrap(),
            "build: 1 block (400 MB) used least recently was removed from the store, because the disk had less than 20 GB free"
        );
        // A compile outside a run has no folder: nothing is written, nothing fails.
        record(&dir.path().join("gone"), &cap);
        assert!(!dir.path().join("gone").exists());
    }
}
