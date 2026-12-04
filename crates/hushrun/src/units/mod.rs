//! \[ADR 0068, 0069\] Test by test, in `hushrun run NAME -- COMMAND`, for a check whose `tests` isn't
//! off (C-5, C-30 to C-34).
//!
//! - `observe`: every test file runs, as it always did: hushrun records what each test file read
//!   and how it ended, and says what `tests: reuse` would have done.
//! - `reuse`: inside a run whose check missed, the test files that already passed on the files
//!   they read aren't run again. The [plan](Session::plan) comes before COMMAND: each test file's
//!   key, one batch lookup, the audited ones (C-34), and the list adapters deselect from. Every
//!   failure of the machinery ends in "ran everything".
//!
//! Four adapters: pytest and \[ADR 0071\] Vitest, observed (a plugin inside the runner); Cargo and
//! \[ADR 0070\] `go test`, compiler-given (the toolchain says what a test binary is built from).
//! \[ADR 0080\] Each is one module behind one trait ([`adapter::Adapter`]), and the code here is
//! the same for every one.
//!
//! \[ADR 0080\] With `tests.unit: test`, a test is a second, finer unit (C-39): the plan asks each
//! test file's own key, then the tests of each that didn't pass (`plan_tests`); a run records a
//! test file that passed whole as before, and each test that ran of one that didn't.
//!
//! A [`Session`] starts before COMMAND: it makes the run's `HUSHRUN_UNITS` directory and the
//! variables that load an adapter, and nothing at all when `tests` is off. After COMMAND,
//! [`Session::finish`] reads what the adapter wrote and decides each test file's state with the
//! one function that does ([`hushrun_core::units::state`]); an audited test file that failed runs
//! once more ([`Session::again`]); the run records the check with its units. The directory goes
//! on every outcome.

pub mod adapter;
pub mod bats;
pub mod cargo;
pub mod cargo_map;
pub mod command;
pub mod ctest;
pub mod db;
pub mod dotnet;
pub mod exunit;
pub mod facts;
pub mod getenv;
pub mod gotest;
pub mod gradle;
pub mod jest;
pub mod jvm;
pub mod maven;
pub mod mesontest;
pub mod mocha;
pub mod node;
pub mod node_test;
pub mod phpunit;
pub mod program;
pub mod pytest;
pub mod python;
pub mod ruby;
pub mod runner;
pub mod rustdoc;
mod session;
pub mod shared;
pub mod store;
pub mod swift;
pub mod testprogram;
pub mod unittest;
pub mod vitest;
pub mod why;
pub mod words;
pub mod xcodebuild;

use command::Edit;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use hushrun_core::digest::Digest;
use hushrun_core::time::Time;
use hushrun_core::units::{
    self, Decision, Facts, KeyBase, Mode, Reads, RunFacts, Set, State, Tests, Tree, Unit,
};

use crate::results::RunResult;
use adapter::{Adapter, Hints, Known, PlanAt, Read, ReadAt, RunExtras, StartAt};
use shared::{Asker, Choice, List, Shared};
use store::{Disagreement, Found, Mapped, Origin, UnitRecord, UnitResults};

pub use hushrun_core::units::{MOST_TESTS, MOST_UNITS};
pub use session::{Session, Start};

/// What an adapter saw of one unit, merged over its processes.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub facts: Facts,
    pub reads: BTreeSet<String>,
    /// \[ADR 0095, 0096\] What its key holds of what isn't a file of the scope (C-31's `env` and
    /// `scripts`): Cargo's adapter's and Go's; nothing for every other, whose keys hold none.
    pub outside: units::Outside,
    /// \[ADR 0096\] A Cargo test binary's declared variables, as its build left them.
    pub declared: Option<store::Declared>,
    /// \[ADR 0096\] The variables its tests read while they ran, by name: Go's `getenv` lines,
    /// which the map keeps and a plan keys with their values then. Empty for every other adapter.
    pub getenv: BTreeSet<String>,
    pub duration_ms: u64,
    /// \[ADR 0080\] Its tests, as the adapter told them, merged over its processes; `None` when it
    /// told none (C-39).
    pub tests: Option<BTreeMap<String, facts::MergedTest>>,
}

/// What the code here asks of an adapter that never changes in a run, as plain data: so that the
/// [`Observer`]'s steps call no adapter, and an in-process test that drives one adapter's steps
/// through them reaches that adapter's code alone (CONTRIBUTING.md, "Which tests CI runs again").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// [`Adapter::word`].
    pub word: &'static str,
    /// [`Adapter::runner`].
    pub runner: &'static str,
    /// [`Adapter::test_file`].
    pub test_file: &'static str,
    /// [`Adapter::tests`].
    pub tests: adapter::KnowsTests,
    /// [`Adapter::hints`].
    pub hints: Hints,
    /// [`Adapter::binds`].
    pub binds: bool,
    /// [`Adapter::keys`].
    pub keys: adapter::KeysOutside,
    /// \[C-146\] [`Adapter::not_by_test`].
    pub not_by_test: Option<&'static str>,
    /// \[C-146\] [`Adapter::not_watched`].
    pub not_watched: Option<&'static str>,
}

impl Profile {
    /// What `adapter` answers.
    pub fn of(adapter: &dyn Adapter) -> Profile {
        Profile {
            word: adapter.word(),
            runner: adapter.runner(),
            test_file: adapter.test_file(),
            tests: adapter.tests(),
            hints: adapter.hints(),
            binds: adapter.binds(),
            keys: adapter.keys(),
            not_by_test: adapter.not_by_test(),
            not_watched: adapter.not_watched(),
        }
    }
}

/// One run's observing, without its adapter: its `HUSHRUN_UNITS` directory, removed when the
/// observer is dropped whatever happened, what COMMAND's environment gains, and \[ADR 0069\] the
/// plan, when reuse made one. Each step that needs the adapter is split around it: the step before
/// gives what the adapter's method takes ([`Observer::start_at`], [`Observer::plan_at`],
/// [`Observer::read_at`]), and the step after takes what it returned ([`Observer::started`],
/// [`Observer::planned`], [`Observer::finished`]). [`Session`] makes those calls through the trait
/// object; a test makes them on one adapter's own type.
pub struct Observer {
    dir: PathBuf,
    /// \[C-32\] The directory COMMAND's start writes in: `dir`, or for a start that leaves
    /// nothing out after one that left out what the plan didn't list, one of its own inside it.
    run_dir: PathBuf,
    /// Where COMMAND runs.
    cwd: PathBuf,
    /// \[C-32\] This start is the one with nothing left out, after one whose adapter left out
    /// what the plan didn't list.
    whole: bool,
    /// \[C-32\] pytest's adapter was chosen only because this machine's store said pytest last
    /// reported the check ([`adapter::choose_kept`]).
    kept: bool,
    /// \[C-32\] The changes COMMAND's launchers make to its program's environment (`env
    /// NAME=value`, \[ADR 0178\] `env -u NAME`), which every tool an adapter starts for it gets.
    assigned: Vec<Edit>,
    /// \[ADR 0178\] The program COMMAND starts, through its launchers, as written: what the run
    /// names when no adapter knows it.
    program: String,
    cache: PathBuf,
    profile: Profile,
    variables: Vec<(String, OsString)>,
    tests: Tests,
    root: PathBuf,
    plan: Option<Plan>,
    /// What COMMAND's compiles get besides: the build blocks' wrapper and session (B-2), which
    /// the plan's build, COMMAND's own made first, gets too.
    compile_env: Vec<(OsString, OsString)>,
    /// \[C-39\] What this run reuses one by one, as its adapter can: `tests.unit`, or test files
    /// where the adapter knows no test.
    unit: Unit,
    /// \[C-39\] What a test is taken to have read in this run: `tests.reads`, or the test file's
    /// list where the adapter can't watch a test.
    reads: Reads,
    /// \[C-39\] What the run says once, after `<NAME>: `, of what its adapter can't do.
    notes: Vec<String>,
    /// \[C-39\] What the plan says once, before its line.
    plan_notes: Vec<String>,
}

/// \[C-39, ADR 0080\] What a check whose `tests` are `tests` reuses one by one with `adapter`, and
/// what a test is taken to have read; with the lines that say, once, where the adapter can't do
/// what the check asks (RFC 0004 §1.2): it then reuses by test file, or takes each test to have
/// read what its test file read.
fn what_it_reuses(tests: &Tests, profile: &Profile) -> (Unit, Reads, Vec<String>) {
    let knows = profile.tests;
    let mut notes = Vec::new();
    let unit = match tests.unit {
        Unit::Test if knows.unit => Unit::Test,
        Unit::Test => {
            notes.push(format!(
                "its tests are reused by {}: {}",
                profile.test_file,
                profile
                    .not_by_test
                    .map(String::from)
                    .unwrap_or_else(|| format!(
                        "{}'s tests can't be reused one by one yet",
                        profile.runner
                    ))
            ));
            Unit::File
        }
        Unit::File => Unit::File,
    };
    let reads = match tests.reads {
        Reads::Test if unit == Unit::Test && knows.reads => Reads::Test,
        Reads::Test if unit == Unit::Test => {
            notes.push(format!(
                "each test is taken to have read {}",
                profile
                    .not_watched
                    .map(String::from)
                    .unwrap_or_else(|| format!(
                        "what its {} read: {} can't be watched test by test yet",
                        profile.test_file, profile.runner
                    ))
            ));
            Reads::File
        }
        Reads::Test | Reads::File => Reads::File,
    };
    (unit, reads, notes)
}

impl Drop for Observer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// \[ADR 0069\] What a plan decided before COMMAND (RFC 0003 §3.5 step 1).
#[derive(Debug, Default)]
pub struct Plan {
    /// \[C-38\] Each unit that may be reused: the key of the first of its lists whose key passed.
    keys: BTreeMap<String, Digest>,
    /// Of those, the newest result that counts here, a pass: what reuse stands on.
    passed: BTreeMap<String, Found>,
    /// What `hushrun.json` lists for adapters to deselect: `passed` but the audited, which run
    /// anyway (C-34).
    reuse: BTreeSet<String>,
    /// \[C-38\] The list whose key passed, of each of `passed`: one from another machine is
    /// kept here as `shared` when the test file is reused.
    chosen: BTreeMap<String, List>,
    /// \[C-38\] The hints this plan read, which this machine won't send back.
    received: Vec<db::HintKnown>,
    /// \[C-39\] The second tier: the tests that may be reused one by one.
    tests: PlannedTests,
    /// \[C-34\] The test files the audit runs whole though they passed: \[C-163\] what a run
    /// counts as audited, with `tests.audited`.
    audited: BTreeSet<String>,
    /// \[ADR 0162\] Each test file's tests as its adapter listed them before COMMAND: what a
    /// test file reused whole counts as reused, though this machine never ran it.
    listed: BTreeMap<String, BTreeSet<String>>,
    /// \[ADR 0180\] What the adapter's own build and reading of it took, of the plan.
    spent: adapter::Spent,
    /// \[C-180\] The plan's own time beyond them, once the run measured the plan's whole
    /// ([`Observer::plan_took`]).
    plan_ms: Option<u64>,
}

/// \[C-39\] A test whose key had a pass that counts here, and nothing that failed: what its reuse
/// stands on.
#[derive(Debug, Clone)]
struct TestPassed {
    unit: String,
    id: String,
    key: Digest,
    found: Found,
    /// \[C-41\] The list whose key passed: one another machine saw becomes this test's row here.
    list: shared::TestList,
}

/// \[C-39, ADR 0080\] What a plan decided of tests one by one: each that may be reused, by name,
/// and of those the audited, which run anyway.
#[derive(Debug, Default)]
struct PlannedTests {
    passed: BTreeMap<String, TestPassed>,
    audited: BTreeSet<String>,
    /// \[C-46\] Tests a JUnit 4 task wouldn't leave out though they could be ([`store::left_in`]):
    /// not listed, so counted as running.
    left_in: BTreeSet<String>,
    /// \[C-34\] The tests, by name, of each test file the first tier could reuse whole that holds
    /// a test the audit runs: its other tests are left out one by one instead.
    whole: BTreeMap<String, (String, String)>,
    /// \[C-41\] How many tests this machine knows of each test file, from its rows and the hints
    /// it read, and \[ADR 0162\] what its adapter listed: what the plan's line counts. A test file
    /// is here when they know its tests, though it may have none.
    known: BTreeMap<String, usize>,
}

impl PlannedTests {
    /// What `hushrun.json`'s `reuseTests` lists: the tests that may be reused but the audited, by
    /// unit.
    fn listed(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let tests = self
            .passed
            .iter()
            .map(|(name, test)| (name, (&test.unit, &test.id)))
            .chain(
                self.whole
                    .iter()
                    .map(|(name, (unit, id))| (name, (unit, id))),
            );
        for (name, (unit, id)) in tests {
            if !self.audited.contains(name) && !self.left_in.contains(name) {
                out.entry(unit.clone()).or_default().push(id.clone());
            }
        }
        out
    }

    /// Whether `reuseTests` lists the test `id` of `unit`.
    fn lists(&self, unit: &str, id: &str) -> bool {
        let name = units::test_name(unit, id);
        (self.passed.contains_key(&name) || self.whole.contains_key(&name))
            && !self.audited.contains(&name)
            && !self.left_in.contains(&name)
    }

    /// \[C-34\] The test files the first tier could reuse whole of which the audit runs a test.
    fn audited_whole(&self) -> BTreeSet<String> {
        self.whole
            .iter()
            .filter(|(name, _)| self.audited.contains(*name))
            .map(|(_, (unit, _))| unit.clone())
            .collect()
    }
}

/// \[C-34, ADR 0189\] How this process's runs draw their audits: each unit on its own, unless a
/// test of hushrun asks for its rule with `HUSHRUN_TEST_AUDIT` in a debug build.
pub fn audit_rule() -> units::Audit {
    units::Audit::of(std::env::var(units::TEST_AUDIT_VAR).ok().as_deref())
}

/// \[C-34\] With `unit: test`, the test files of `passed` whose tests this machine doesn't know
/// (`tested.known`): they can't be left out test by test, so they are audited whole, each drawn
/// as C-34 draws a test file (ADR 0189). \[ADR 0162\] One its adapter listed no test of has
/// nothing to audit.
fn untold_audited(
    passed: &BTreeMap<String, Found>,
    keys: &BTreeMap<String, Digest>,
    tested: &PlannedTests,
    started: &str,
    audit: units::Audit,
) -> BTreeSet<String> {
    units::audited(
        passed
            .keys()
            .filter(|unit| !tested.known.contains_key(*unit))
            .filter_map(|unit| Some((unit.as_str(), keys.get(unit)?))),
        started,
        audit,
    )
}

/// What the second tier of a plan goes by.
struct TestsAt<'a> {
    keyer: &'a Keyer<'a>,
    /// \[C-40\] What a test is taken to have read in this run.
    reads: Reads,
    /// \[C-146\] Each test's own list, by its adapter's map.
    test_lists: &'a adapter::TestLists,
    /// \[ADR 0162\] Each test file's tests as its adapter listed them before COMMAND.
    listed: &'a BTreeMap<String, BTreeSet<String>>,
    tree: &'a Tree,
    keyed: &'a Keyed,
    map: &'a store::Map,
    /// \[C-41\] The hints the adapter read, with the tests they hold.
    shared: &'a Shared,
    /// The test files the first tier may reuse whole: their tests aren't asked.
    passed: &'a BTreeMap<String, Found>,
    /// \[C-34\] Of those, the key whose pass reuses each: what its tests are audited by.
    keys: &'a BTreeMap<String, Digest>,
    store: &'a dyn UnitResults,
    counts: &'a dyn Fn(&RunResult) -> bool,
    started: &'a str,
    /// \[C-34\] How the audit draws.
    audit: units::Audit,
}

/// \[C-39\] More tests than a check reuses one by one.
struct TooMany(usize);

/// \[C-39, C-41\] The tests a plan knows of `unit`, by id, each with the lists its key may be made
/// from (\[C-40\] [`shared::test_lists`]): those this machine saw run, those hints hold of it, and
/// \[ADR 0162\] those its adapter `listed` before COMMAND. One that wasn't followed the last time
/// it ran here has none.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one thing the plan already holds"
)]
fn tests_known(
    reads: Reads,
    unit: &str,
    file_lists: &[List],
    map: &store::Map,
    hints: &Shared,
    tree: &Tree,
    mapped: Option<&BTreeMap<String, Result<BTreeSet<String>, String>>>,
    listed: Option<&BTreeSet<String>>,
) -> BTreeMap<String, Vec<shared::TestList>> {
    let rows = map.units.get(unit).map(|mapped| &mapped.tests);
    let mut ids: BTreeSet<&str> = hints.test_ids(unit);
    ids.extend(
        rows.into_iter()
            .flat_map(|rows| rows.keys().map(String::as_str)),
    );
    ids.extend(listed.into_iter().flatten().map(String::as_str));
    ids.into_iter()
        .map(|id| {
            let row = rows.and_then(|rows| rows.get(id));
            // Not followed the last time it ran here: a test of the file, with nothing to key it
            // by.
            if row.is_some_and(|row| row.state == State::NotObserved) {
                return (id.to_string(), Vec::new());
            }
            // \[C-146\] One its adapter maps: that list alone, with what its test file's keys
            // hold of what isn't a file; one it can't, its test file's.
            if let Some(mapped) = mapped {
                return (id.to_string(), mapped_lists(mapped.get(id), file_lists));
            }
            let seen = hints.test_seen(unit, id);
            let lists = shared::test_lists(reads, file_lists, row, &seen, tree);
            (id.to_string(), lists)
        })
        .collect()
}

/// \[C-146\] The lists of a test its adapter maps (`mapped`): the files the map says it reads, with
/// the `outside` its test file's lists hold, as its own list; when the map says why not, or has
/// nothing of it, its test file's lists. A test's key is never made of fewer files than its map
/// gives, and never holds less of what isn't a file than its test file's.
fn mapped_lists(
    mapped: Option<&Result<BTreeSet<String>, String>>,
    file_lists: &[List],
) -> Vec<shared::TestList> {
    match (mapped, file_lists.first()) {
        (Some(Ok(reads)), Some(file)) => vec![shared::TestList {
            list: List {
                files: reads.clone(),
                reads: reads.clone(),
                dirs: BTreeSet::new(),
                outside: file.outside,
                from: shared::From::Build,
            },
            own: true,
        }],
        _ => file_lists
            .iter()
            .map(|list| shared::TestList {
                list: list.clone(),
                own: false,
            })
            .collect(),
    }
}

/// \[C-39, ADR 0080\] The second tier of a plan (RFC 0004 §3.3): for each test file the first tier
/// didn't reuse whole whose lists are known, each of its tests this machine saw run (not one that
/// wasn't followed then) and \[C-41\] each a hint holds, keyed by its lists with its id; the one
/// rule decides; and each that may be reused runs anyway when its draw falls under 2%. A lookup that fails
/// reuses no test: they run. `Err` past [`MOST_TESTS`] tests.
fn plan_tests(at: &TestsAt<'_>) -> Result<PlannedTests, TooMany> {
    let mut asked_of: BTreeMap<&String, BTreeMap<String, Vec<shared::TestList>>> = BTreeMap::new();
    for (unit, lists) in at.keyed {
        let file_lists: Vec<List> = lists.iter().map(|(_, list)| list.clone()).collect();
        let known = tests_known(
            at.reads,
            unit,
            &file_lists,
            at.map,
            at.shared,
            at.tree,
            at.test_lists.get(unit.as_str()),
            at.listed.get(unit.as_str()),
        );
        if !known.is_empty() {
            asked_of.insert(unit, known);
        }
    }
    let total: usize = asked_of.values().map(BTreeMap::len).sum();
    if total > MOST_TESTS {
        return Err(TooMany(total));
    }
    let mut known: BTreeMap<String, usize> = asked_of
        .iter()
        .map(|(unit, tests)| ((*unit).clone(), tests.len()))
        .collect();
    // \[ADR 0162\] A test file its adapter listed no test of is known to have none.
    for unit in at.keyed.keys().filter(|unit| at.listed.contains_key(*unit)) {
        known.entry(unit.clone()).or_insert(0);
    }
    // \[C-34\] The tests of the test files the first tier may reuse whole, each audited by its
    // file's key and its id.
    let whole_keys: BTreeMap<String, (String, String, Digest)> = asked_of
        .iter()
        .filter_map(|(unit, tests)| Some((*unit, tests, at.keys.get(*unit)?)))
        .flat_map(|(unit, tests, key)| {
            tests.keys().map(move |id| {
                (
                    units::test_name(unit, id),
                    (
                        unit.clone(),
                        id.clone(),
                        Digest::of(format!("{}\n{id}", key.hex()).as_bytes()),
                    ),
                )
            })
        })
        .collect();
    let asked = asked_of
        .into_iter()
        .filter(|(unit, _)| !at.passed.contains_key(*unit))
        .flat_map(|(unit, tests)| {
            tests
                .into_iter()
                .map(move |(id, lists)| (unit.clone(), id, lists))
        });
    let passed = tests_that_passed(at.keyer, asked, at.store, at.counts).unwrap_or_default();
    // \[C-34, ADR 0189\] Each test the plan could leave out, in test files reused whole or not, is
    // drawn on its own at 2%: an audit costs 2% of the tests, whatever a file's size.
    let audited = units::audited(
        passed
            .iter()
            .map(|(name, t)| (name.as_str(), &t.key))
            .chain(
                whole_keys
                    .iter()
                    .map(|(name, (_, _, key))| (name.as_str(), key)),
            ),
        at.started,
        at.audit,
    );
    // A test file reused whole of which a test is audited is left out test by test instead.
    let audited_files: BTreeSet<&String> = whole_keys
        .iter()
        .filter(|(name, _)| audited.contains(*name))
        .map(|(_, (unit, _, _))| unit)
        .collect();
    let whole = whole_keys
        .iter()
        .filter(|(_, (unit, _, _))| audited_files.contains(unit))
        .map(|(name, (unit, id, _))| (name.clone(), (unit.clone(), id.clone())))
        .collect::<BTreeMap<String, (String, String)>>();
    // \[C-46\] What a JUnit 4 task leaves out at most, of what would be listed: the rest runs.
    let left_in = store::left_in(
        &at.map.leave_out_at_most,
        passed
            .iter()
            .map(|(name, t)| (name.as_str(), t.unit.as_str(), t.id.as_str()))
            .chain(
                whole
                    .iter()
                    .map(|(name, (unit, id))| (name.as_str(), unit.as_str(), id.as_str())),
            )
            .filter(|(name, _, _)| !audited.contains(*name)),
    );
    Ok(PlannedTests {
        passed,
        audited,
        left_in,
        whole,
        known,
    })
}

/// \[C-39\] The one place tests are chosen, for a plan and for what `observe` says: of each test,
/// keyed by each of its lists (\[C-40\] [`shared::test_lists`]), those whose keys the one rule
/// ([`shared::choose`]) would reuse, by name, from one batch lookup. `None` when the lookup failed, or the check's
/// reuse is suspended.
fn tests_that_passed(
    keyer: &Keyer<'_>,
    asked: impl Iterator<Item = (String, String, Vec<shared::TestList>)>,
    store: &dyn UnitResults,
    counts: &dyn Fn(&RunResult) -> bool,
) -> Option<BTreeMap<String, TestPassed>> {
    type Asked = (String, String, Vec<Option<Digest>>, Vec<shared::TestList>);
    let mut keyed: Vec<Asked> = Vec::new();
    for (unit, id, lists) in asked {
        let keys = lists
            .iter()
            .map(|list| keyer.test_key(&unit, &id, &list.list.files, &list.list.outside))
            .collect();
        keyed.push((unit, id, keys, lists));
    }
    if keyed.is_empty() {
        return Some(BTreeMap::new());
    }
    let all = keyed
        .iter()
        .flat_map(|(_, _, keys, _)| keys.iter().flatten().copied());
    let lookup = shared::lookup(store, all, counts).ok()?;
    if !lookup.reuse.allows_reuse() {
        return None;
    }
    let mut out = BTreeMap::new();
    for (unit, id, keys, mut lists) in keyed {
        if let Choice::Passed(at, key) = shared::choose(&keys, &lookup.found)
            && let Some(found) = lookup.found.get(&key)
            && at < lists.len()
        {
            let name = units::test_name(&unit, &id);
            out.insert(
                name,
                TestPassed {
                    unit,
                    id,
                    key,
                    found: found.clone(),
                    list: lists.swap_remove(at),
                },
            );
        }
    }
    Some(out)
}

/// \[C-39\] Each of a test file's tests `told`, with its facts and its decision by the one
/// function: it finished, failed and was deselected as told, and what wasn't followed is what was
/// inside its own window and what `file` says was outside every test's window of its file.
/// `run(id)` is what the run knows for it, the plan's listing of it included. When its test file
/// failed and none of `told` did, no test of it passes: the failure is unexplained. \[C-32\] What
/// holds for the whole run (a start that never ended, a stale build) holds for each test.
fn tests_decided(
    told: &BTreeMap<String, facts::MergedTest>,
    file: &Facts,
    run: impl Fn(&str) -> RunFacts,
) -> BTreeMap<String, (Decision, Facts)> {
    let unexplained = file.failed && told.values().all(|test| !test.failed);
    told.iter()
        .map(|(id, test)| {
            let mut not_followed = test.not_followed.clone();
            not_followed.extend(file.not_followed.iter().cloned());
            let facts = Facts {
                complete: test.finished,
                failed: test.failed,
                not_followed,
                deselected: test.deselected,
                tests_reused: false,
                skipped: test.skipped,
                unexplained,
                unfinished_start: file.unfinished_start,
                stale_build: file.stale_build,
                never_left_out: test.never_left_out,
                left_out_again: file.left_out_again,
            };
            let decision = units::decided(&facts, &run(id));
            (id.clone(), (decision, facts))
        })
        .collect()
}

/// \[C-37\] What the run's adapters said of why no pass of the run is kept, which `hushrun why`
/// says in place of the core's own sentence for the rule it goes with.
#[derive(Debug, Clone, Default)]
struct RunWords {
    /// Why a start of the runner didn't say what it saw: its `.started` file's `why`.
    started: Option<String>,
    /// Why a run that failed keeps no pass, its failures not told by unit: a facts file's
    /// `notKept`.
    failed: Option<String>,
}

/// \[C-37\] Why a test or a test file kept nothing, in people's words, as `decision` says: for a
/// test that didn't finish, its adapter's words when it gave some (`told`); for a rule of the
/// whole run, what its adapter said of it (`words`); else the rule's.
fn not_kept(
    decision: Decision,
    test: bool,
    told: Option<&str>,
    words: &RunWords,
) -> Option<String> {
    let why = decision.not_kept?;
    let said = match why {
        units::NotKept::Unfinished => told.map(str::to_string),
        units::NotKept::UnfinishedStart => words
            .started
            .as_ref()
            .map(|why| format!("{why}, so no pass of that run is kept")),
        units::NotKept::CommandFailed => words.failed.clone(),
        _ => None,
    };
    Some(
        said.filter(|s| !s.is_empty())
            .unwrap_or_else(|| why.sentence(test).to_string()),
    )
}

/// \[C-37\] Why a test file kept no result of its own, as `decision` says: when the rule that
/// decided it is one a test of it was decided by too (not every test finished, a skip in a run
/// that failed), through the first such test and the reason its row keeps (`tests`), so that a
/// test a failing wider fixture served names the fixture for its file too; else the rule's.
fn file_not_kept(
    decision: Decision,
    tests: &BTreeMap<String, store::TestRow>,
    words: &RunWords,
) -> Option<String> {
    let through = match decision.not_kept? {
        units::NotKept::Unfinished | units::NotKept::SkippedInFailedRun => tests
            .iter()
            .find(|(_, row)| row.state == State::NotRun && row.not_kept.is_some()),
        _ => None,
    };
    match through {
        Some((id, row)) => Some(format!(
            "its test {id} kept no result: {}",
            row.not_kept.as_deref().unwrap_or_default()
        )),
        None => not_kept(decision, false, None, words),
    }
}

/// \[C-39, C-22\] What a plan reuses when tests are the unit, counted for the run's line and for
/// `hushrun ready`: the tests, when this machine knows every test file's (its rows or \[C-41\]
/// hints), and the test files, with the tests reused one by one beside them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestsCounted {
    /// Every test, and those reused, whole or one by one; `None` when some test file's tests
    /// aren't known here.
    pub tests: Option<(usize, usize)>,
    pub files_total: usize,
    /// The test files that run: neither reused whole nor every test of them one by one.
    pub files_run: usize,
    pub files_reused: usize,
    /// The tests reused one by one.
    pub one_by_one: usize,
}

fn tests_counted<'a>(
    units: impl Iterator<Item = &'a String> + Clone,
    reuse: &BTreeSet<String>,
    tested: &PlannedTests,
) -> TestsCounted {
    let listed = tested.listed();
    let one_by_one: usize = listed.values().map(Vec::len).sum();
    let tests_of = |unit: &str| tested.known.get(unit).copied().unwrap_or(0);
    let all_of = |unit: &str| {
        listed
            .get(unit)
            .is_some_and(|ids| !ids.is_empty() && ids.len() == tests_of(unit))
    };
    let files_total = units.clone().count();
    let files_run = units
        .clone()
        .filter(|unit| !reuse.contains(*unit) && !all_of(unit))
        .count();
    let tests = units
        .clone()
        .all(|unit| tested.known.contains_key(unit))
        .then(|| {
            let total: usize = units.map(|unit| tests_of(unit)).sum();
            let reused: usize = reuse.iter().map(|unit| tests_of(unit)).sum::<usize>() + one_by_one;
            (total, reused)
        });
    TestsCounted {
        tests,
        files_total,
        files_run,
        files_reused: reuse.len(),
        one_by_one,
    }
}

/// \[C-39\] The line before COMMAND when tests are the unit (RFC 0004 §1.2): `None` when nothing
/// is reused, and the test files' lines say why. Tests are counted where this machine knows every
/// test file's tests, from its rows or \[C-41\] hints; else test files are, with the tests reused
/// one by one beside them.
fn tests_line(
    check: &hushrun_core::CheckName,
    known: &Known,
    reuse: &BTreeSet<String>,
    audited: &BTreeSet<String>,
    tested: &PlannedTests,
    noun: &str,
) -> Option<String> {
    let listed = tested.listed();
    let one_by_one: usize = listed.values().map(Vec::len).sum();
    let tests_of = |unit: &str| tested.known.get(unit).copied().unwrap_or(0);
    // \[ADR 0162\] A test file known to hold no test, reused whole, reuses no test.
    let no_test = |unit: &String| tested.known.get(unit) == Some(&0);
    if reuse.iter().all(no_test) && one_by_one == 0 {
        // Only tests run as a check: said as test files' are, with tests.
        let checked = tested.audited.len();
        if checked == 0 || !audited.is_empty() {
            return None;
        }
        let total: usize = known.iter().map(|(unit, _)| tests_of(unit)).sum();
        return Some(format!(
            "{check}: all {} run; {}",
            count_tests(total as u64),
            checked_only(checked)
        ));
    }
    let counted = tests_counted(known.iter().map(|(unit, _)| unit), reuse, tested);
    let files_total = counted.files_total as u64;
    let files_run = counted.files_run as u64;
    let more = |line: &mut String, n: usize| line.push_str(&checked_too(n));
    if let Some((total, reused)) = counted.tests {
        let checked: usize =
            audited.iter().map(|unit| tests_of(unit)).sum::<usize>() + tested.audited.len();
        let mut line = format!(
            "{check}: {} of {} run, in {} of {}; {} already passed on the files {} read",
            words::thousands((total - reused) as u64),
            count_tests(total as u64),
            words::thousands(files_run),
            test_files_grouped(files_total, noun),
            words::thousands(reused as u64),
            if reused == 1 { "it" } else { "they" },
        );
        more(&mut line, checked);
        return Some(line);
    }
    let mut line = format!(
        "{check}: {} of {} run; {} already passed on the files {} read",
        words::thousands(files_run),
        test_files_grouped(files_total, noun),
        words::thousands((reuse.len() + one_by_one) as u64),
        if reuse.len() + one_by_one == 1 {
            "it"
        } else {
            "they"
        },
    );
    if one_by_one > 0 {
        line = format!(
            "{check}: {} of {} run; {} already passed on the files {} read, and so did {} of the others",
            words::thousands(files_run),
            test_files_grouped(files_total, noun),
            words::thousands(reuse.len() as u64),
            if reuse.len() == 1 { "it" } else { "they" },
            count_tests(one_by_one as u64),
        );
    }
    // \[C-34\] Counted test files and tests apart: the audit's tests, and the test files it
    // runs whole whose tests this machine doesn't know.
    line.push_str(&checked_apart(audited.len(), tested.audited.len(), noun));
    Some(line)
}

/// \[ADR 0069\] What a plan came to: the list adapters deselect from, or why every test file runs.
pub enum Planned {
    /// A plan, and its line.
    Plan(String),
    /// No test file is reused, and why: a line after `<NAME>: every test file runs: `.
    Everything(String),
}

impl Observer {
    /// Starts observing a run of `command` in `cwd`, in the repository at `root`, for a check
    /// whose `tests` are `tests` (on), with the adapter `profile` describes, in hushrun's cache
    /// directory `cache`: makes the run's directory and its `hushrun.json`, removed when the
    /// observer is dropped. The adapter's variables come next ([`Observer::start_at`],
    /// [`Observer::started`]). \[C-32\] `kept`: pytest's adapter was chosen only because this
    /// machine's store said pytest last reported the check. `Err` why it can't.
    pub fn open(
        tests: &Tests,
        profile: Profile,
        cache: &Path,
        command: &[String],
        root: &Path,
        cwd: &Path,
        kept: bool,
    ) -> Result<Observer, String> {
        let (unit, reads, notes) = what_it_reuses(tests, &profile);
        let name = hushrun_ledger::new_ulid(Time::from_timestamp(jiff::Timestamp::now()).millis());
        let dir = cache.join("units").join("runs").join(name);
        let written = std::fs::create_dir_all(&dir).and_then(|()| {
            let listed = Listed {
                unit,
                reads,
                ..Listed::default()
            };
            write_run_file(&dir, root, &listed)
        });
        if let Err(err) = written {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("can't make {}: {err}", dir.display()));
        }
        // \[C-32\] The changes COMMAND's launchers make to its environment: in it as an adapter
        // reads it, and in every tool an adapter starts for it.
        let assigned = command::assignments(command);
        let program = command::without_env(command)
            .first()
            .cloned()
            .unwrap_or_default();
        Ok(Observer {
            unit,
            reads,
            notes,
            plan_notes: Vec::new(),
            run_dir: dir.clone(),
            cwd: cwd.to_path_buf(),
            whole: false,
            kept,
            assigned,
            program,
            dir,
            cache: cache.to_path_buf(),
            profile,
            variables: Vec::new(),
            tests: tests.clone(),
            root: root.to_path_buf(),
            plan: None,
            compile_env: Vec::new(),
        })
    }

    /// \[C-32\] A variable of COMMAND's environment, as an adapter reads it: the last change
    /// COMMAND's launchers make to it, set or \[ADR 0178\] unset, else this process's.
    pub fn env(&self, name: &str) -> Option<OsString> {
        command::variable_os(&self.assigned, name)
    }

    /// What [`Adapter::variables`] takes, with `env`, COMMAND's environment as the adapter reads
    /// it: [`Observer::env`], or a test's own.
    pub fn start_at<'a>(&'a self, env: &'a dyn Fn(&str) -> Option<OsString>) -> StartAt<'a> {
        StartAt {
            cache: &self.cache,
            cwd: &self.cwd,
            dir: &self.dir,
            env,
            assigned: &self.assigned,
        }
    }

    /// What [`Adapter::variables`] returned, kept for every start of COMMAND, with the variable
    /// that names the run's directory. `Err` why the adapter can't load: the observer is done.
    pub fn started(
        &mut self,
        variables: Result<Vec<(String, OsString)>, String>,
    ) -> Result<(), String> {
        let mut variables = variables?;
        variables.push((
            facts::UNITS_VAR.to_string(),
            self.dir.clone().into_os_string(),
        ));
        // \[ADR 0178\] A launcher that unsets what hushrun gives COMMAND (`env -u PYTHONPATH`)
        // leaves the adapter unloaded: said, as any adapter that can't load is.
        if let Some((name, _)) = variables.iter().find(|(name, _)| {
            matches!(
                self.assigned.iter().rev().find(|edit| edit.name() == name),
                Some(Edit::Unset(_))
            )
        }) {
            return Err(format!(
                "env -u {name} clears what hushrun gives the test runner; start it without -u {name}"
            ));
        }
        self.variables = variables;
        Ok(())
    }

    /// The repository's root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where COMMAND runs.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The directory COMMAND's next start writes in, which [`Adapter::start_variables`] reads.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// What COMMAND's environment gains, in this order, for every start: the adapter's variables
    /// and the one that names the run's directory.
    pub fn variables(&self) -> &[(String, OsString)] {
        &self.variables
    }

    /// B-2: the variables every start of COMMAND gets to compile through the build blocks'
    /// wrapper, which the plan's build gets too: it is COMMAND's build, made first.
    pub fn compile_with(&mut self, env: Vec<(OsString, OsString)>) {
        // B-170: the build's Maven cache rides on `MAVEN_OPTS` too, which the Maven adapter sets
        // last from the person's: its value gains the cache's properties.
        let opts = hushrun_build::maven::OPTS_VARIABLE;
        if let Some((_, build)) = env.iter().find(|(name, _)| name == opts)
            && let Some((_, ours)) = self.variables.iter_mut().find(|(name, _)| name == opts)
        {
            let mut opts = hushrun_build::maven::with_cache_properties(
                &ours.to_string_lossy(),
                &build.to_string_lossy(),
            );
            // K-10: and the package store's tail, once.
            for word in build
                .to_string_lossy()
                .split_whitespace()
                .filter(|w| w.starts_with("-Dmaven.repo.local.tail="))
            {
                if !opts.split_whitespace().any(|w| w == word) {
                    opts.push(' ');
                    opts.push_str(word);
                }
            }
            *ours = opts.trim().to_string().into();
        }
        self.compile_env = env;
    }

    /// \[C-39\] What the run says once, each after `<NAME>: `, of what its adapter can't do.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// \[C-39\] What one of its test files is called, in its adapter's word: `test class`,
    /// `package`, `test file`.
    pub fn test_file(&self) -> &'static str {
        self.profile.test_file
    }

    /// Gives COMMAND the variables that load the adapter, and `start`, what
    /// [`Adapter::start_variables`] made of [`Observer::run_dir`].
    pub fn apply(&self, command: &mut Command, start: &[(String, Option<OsString>)]) {
        apply_variables(&self.variables, command);
        apply_start(command, start);
    }

    /// \[C-46\] Before COMMAND, in every mode: tells the adapter, in `hushrun.json`, the test files
    /// this machine's store knows for the check, so that a runner that reuses on its own (Gradle's
    /// up to date) runs a group of which it knows none, and the first run through hushrun always
    /// learns. A plan in `reuse` writes the file again with its lists, and the same. A store that
    /// can't be read knows nothing.
    pub fn learned(&self, base: &KeyBase, repository: Option<&str>) {
        let check_id = store::check_id(base, repository);
        let loaded = db::load(&db::path(&self.cache, repository), &check_id);
        let listed = Listed {
            unit: self.unit,
            reads: self.reads,
            known: Some(loaded.map.units.keys().cloned().collect()),
            ..Listed::default()
        };
        if let Err(err) = write_run_file(&self.run_dir, &self.root, &listed) {
            tracing::debug!("what the store knows wasn't written for the adapter: {err}");
        }
    }

    /// \[ADR 0069\] The plan (RFC 0003 §3.5 step 1), for a check in `reuse`, before COMMAND: each
    /// test file's key, from the map for pytest (a hint, never trusted, §3.4) and from the build
    /// for Cargo, which it makes first; one batch lookup of the newest result that counts here for
    /// each key, with the check's reuse state; the audited (C-34); and `hushrun.json`'s list.
    /// A test file the map doesn't have, one `tests.always` names, one whose last state was `not
    /// observed`, one whose newest result is a fail or none, and an audited one: runs.
    ///
    /// This step reads the check's map and makes what asks hints: `Err` is the plan already,
    /// when the store there can't be read. Then [`Adapter::plan`] at [`Observer::plan_at`], and
    /// [`Observer::planned`] with what it returned.
    pub fn plan_context<'s>(&self, input: &PlanInput<'s>) -> Result<PlanContext<'s>, Planned> {
        let check_id = store::check_id(&input.base, input.repository);
        let loaded = db::load(&db::path(&self.cache, input.repository), &check_id);
        // \[ADR 0072\] A store there that can't be read: no map, so nothing is reused, said once.
        if let Some(unread) = &loaded.unread {
            return Err(Planned::Everything(unread.why()));
        }
        // \[C-180\] Before the plan's build: whether planning pays here.
        if let units::PlanMode::StandDown { why } =
            reuse_pays(&loaded.map, input.tree, &self.tests, self.profile.keys)
        {
            return Err(Planned::Everything(why));
        }
        Ok(PlanContext {
            map: loaded.map,
            asker: self.asker(input.store, check_id, &input.base),
        })
    }

    /// What [`Adapter::plan`] takes, for the plan of `input` whose map `context` read.
    pub fn plan_at<'a>(
        &'a self,
        input: &'a PlanInput<'_>,
        context: &'a PlanContext<'_>,
    ) -> PlanAt<'a> {
        PlanAt {
            tree: input.tree,
            root: input.root,
            cwd: input.cwd,
            map: &context.map,
            asker: context.asker.as_ref(),
            ignore: &self.tests.ignore,
            compile_env: &self.compile_env,
            assigned: &self.assigned,
            by_test: self.unit == Unit::Test,
        }
    }

    /// The plan, from what [`Adapter::plan`] returned (`planning`) at [`Observer::plan_at`]:
    /// each test file's key, one batch lookup, the audited, `hushrun.json`'s list, and its line.
    pub fn planned(
        &mut self,
        input: &PlanInput<'_>,
        context: PlanContext<'_>,
        planning: Result<Option<adapter::Planning>, String>,
    ) -> Planned {
        let started = input.started.to_string();
        let PlanContext { map, asker } = context;
        let planning = match planning {
            Ok(Some(planning)) => planning,
            // \[ADR 0074\] No pytest ever reported here: nothing to say, nothing to reuse.
            Ok(None) => return Planned::Plan(String::new()),
            Err(why) => return Planned::Everything(why),
        };
        let adapter::Planning {
            sets,
            known,
            received,
            extras,
            bound,
            test_lists,
            listed,
            notes: adapter_notes,
            spent,
        } = planning;
        let keyer = Keyer::new(input.tree, &sets, &input.base, self.profile.keys);
        let total = known.len();
        if total == 0 {
            // No test file: nothing to say, and nothing to deselect.
            return Planned::Plan(String::new());
        }
        if total > MOST_UNITS {
            return Planned::Everything(format!(
                "it has {total} test files, and this version reuses them in checks of {MOST_UNITS} at most"
            ));
        }
        let keyed = keyed(&keyer, &known, &self.tests);
        let looking = std::time::Instant::now();
        let lookup = shared::lookup(input.store, all_keys(&keyed), input.counts);
        adapter::phase("lookup", looking, None);
        let lookup = match lookup {
            Ok(lookup) => lookup,
            Err(why) => return Planned::Everything(format!("can't read which passed ({why})")),
        };
        if !lookup.reuse.allows_reuse() {
            return Planned::Everything(suspended(&input.base.check, &lookup.reuse));
        }
        let mut keys = BTreeMap::new();
        let mut passed: BTreeMap<String, Found> = BTreeMap::new();
        let mut chosen = BTreeMap::new();
        for (unit, lists) in &keyed {
            if !whole_reusable(&map, unit) {
                continue;
            }
            let lists_keys: Vec<Option<Digest>> = lists.iter().map(|(key, _)| *key).collect();
            if let Choice::Passed(at, key) = shared::choose(&lists_keys, &lookup.found)
                && let Some(found) = lookup.found.get(&key)
            {
                passed.insert(unit.clone(), found.clone());
                keys.insert(unit.clone(), key);
                if let Some((_, list)) = lists.get(at) {
                    chosen.insert(unit.clone(), list.clone());
                }
            }
        }
        // \[C-34\] An audit of test files with `unit: file`; with `unit: test`, of tests, below.
        let file_audited = units::audited(
            passed.keys().map(|unit| (unit.as_str(), &keys[unit])),
            &started,
            input.audit,
        );
        let mut audited = match self.unit {
            Unit::File => file_audited.clone(),
            Unit::Test => BTreeSet::new(),
        };
        let mut reuse: BTreeSet<String> = passed
            .keys()
            .filter(|unit| !audited.contains(*unit))
            .cloned()
            .collect();
        // \[ADR 0069\] A unit bound to a file's bytes (a test binary) is reused only as the bytes
        // whose dep-info its key holds.
        let mut binaries = Vec::new();
        if self.profile.binds {
            reuse.retain(|unit| {
                let Some(path) = bound.get(unit) else {
                    return false;
                };
                match std::fs::read(path) {
                    Ok(bytes) => {
                        binaries.push(facts::Binary {
                            unit: unit.clone(),
                            path: path.clone(),
                            sha256: Digest::of(&bytes).hex(),
                        });
                        true
                    }
                    Err(_) => false,
                }
            });
        }
        let check = &input.base.check;
        // \[C-39\] The second tier: the tests of each test file whose own key didn't pass.
        // \[C-152\] First what the adapter couldn't do, once.
        let mut notes: Vec<String> = adapter_notes
            .iter()
            .map(|note| format!("{check}: {note}"))
            .collect();
        let tested = match self.unit {
            Unit::Test => {
                let fetched = asker
                    .as_ref()
                    .map(|asker| asker.fetched.borrow().clone())
                    .unwrap_or_default();
                match plan_tests(&TestsAt {
                    keyer: &keyer,
                    reads: self.reads,
                    test_lists: &test_lists,
                    listed: &listed,
                    tree: input.tree,
                    keyed: &keyed,
                    map: &map,
                    shared: &fetched,
                    passed: &passed,
                    keys: &keys,
                    store: input.store,
                    counts: input.counts,
                    started: &started,
                    audit: input.audit,
                }) {
                    Ok(tested) => {
                        // \[C-34\] A test file one of whose tests the audit runs isn't reused
                        // whole: its other tests are left out one by one. One whose tests this
                        // machine doesn't know (told without them, a hint without them) can't
                        // be: those are audited whole, as test files are.
                        let partly = tested.audited_whole();
                        audited = untold_audited(&passed, &keys, &tested, &started, input.audit);
                        reuse.retain(|unit| !partly.contains(unit) && !audited.contains(unit));
                        tested
                    }
                    Err(TooMany(n)) => {
                        // \[C-39\] Past the limit, this run reuses by test file, and says so,
                        // with the test files' audit.
                        self.unit = Unit::File;
                        reuse.retain(|unit| !file_audited.contains(unit));
                        audited = file_audited.clone();
                        notes.push(format!(
                            "{check}: its tests are reused by test file in this run: it has {} tests, more than the {} this version reuses one by one",
                            words::thousands(n as u64),
                            words::thousands(MOST_TESTS as u64)
                        ));
                        PlannedTests::default()
                    }
                }
            }
            Unit::File => PlannedTests::default(),
        };
        // \[C-34\] A binary the first tier reused whole that the second took back, since the
        // audit runs it or one of its tests, isn't deselected whole: the target runner reuses
        // what `binaries` lists.
        binaries.retain(|binary| reuse.contains(&binary.unit));
        // \[C-146\] A binary some of whose tests are left out one by one is left as the bytes
        // whose build the tests' keys hold, as one reused whole is.
        let mut test_binaries = Vec::new();
        if self.profile.binds {
            for unit in tested.listed().keys() {
                if let Some(path) = bound.get(unit)
                    && let Ok(bytes) = std::fs::read(path)
                {
                    test_binaries.push(facts::Binary {
                        unit: unit.clone(),
                        path: path.clone(),
                        sha256: Digest::of(&bytes).hex(),
                    });
                }
            }
        }
        if let Err(err) = write_run_file(
            &self.run_dir,
            &self.root,
            &Listed {
                reuse: reuse.iter().cloned().collect(),
                extras,
                binaries,
                test_binaries,
                unit: self.unit,
                reads: self.reads,
                reuse_tests: tested.listed(),
                known: Some(map.units.keys().cloned().collect()),
            },
        ) {
            return Planned::Everything(format!("can't write the plan ({err})"));
        }
        // The line before COMMAND (RFC 0003 §1.2, RFC 0004 §1.2), in the words people read.
        let reused = reuse.len();
        let tests_line = (self.unit == Unit::Test)
            .then(|| {
                tests_line(
                    check,
                    &known,
                    &reuse,
                    &audited,
                    &tested,
                    self.profile.test_file,
                )
            })
            .flatten();
        let line = if let Some(line) = tests_line {
            line
        } else if reused == 0 && audited.is_empty() {
            let noun = self.profile.test_file;
            // \[C-32\] The check's last run here executed no test (its runner found every task up
            // to date): hushrun leaves none out, which is all it can say of what the runner runs,
            // and the reason, after what changed, is that run.
            let all = match (&map.ran_nothing, total) {
                (None, _) => format!("{check}: all {} run", test_files(total as u64, noun)),
                (Some(_), 1) => format!("{check}: its one {noun} isn't left out"),
                (Some(_), _) => format!(
                    "{check}: none of its {} is left out",
                    test_files(total as u64, noun)
                ),
            };
            let why = why_every(
                &map,
                input.tree,
                &sets,
                known.iter().map(|(unit, _)| unit),
                noun,
                map.ran_nothing.as_ref().map(|_| RAN_NOTHING_LAST_TIME),
            );
            format!("{all}: {why}")
        } else if reused == 0 {
            format!(
                "{check}: all {} run; {}",
                test_files(total as u64, self.profile.test_file),
                checked_only(audited.len())
            )
        } else {
            let mut line = format!(
                "{check}: {} of {} run; {reused} already passed on the files {} read",
                total - reused,
                test_files(total as u64, self.profile.test_file),
                if reused == 1 { "it" } else { "they" },
            );
            line.push_str(&checked_too(audited.len()));
            line
        };
        self.plan = Some(Plan {
            keys,
            passed,
            reuse,
            chosen,
            received,
            tests: tested,
            audited,
            listed,
            spent,
            plan_ms: None,
        });
        self.plan_notes = notes;
        Planned::Plan(line)
    }

    /// \[C-180\] The plan's whole took `wall_ms`, from its context to its line: what of it was its
    /// own, beyond the build it made for COMMAND and its reading of that build, which the run
    /// records as the plan's cost. Nothing when no plan was made.
    pub fn plan_took(&mut self, wall_ms: u64) {
        if let Some(plan) = self.plan.as_mut() {
            plan.plan_ms = Some(
                wall_ms
                    .saturating_sub(plan.spent.build_ms)
                    .saturating_sub(plan.spent.reading_ms),
            );
        }
    }

    /// \[C-39\] What the plan says once, before its line, each a line after `hushrun: `.
    pub fn plan_notes(&self) -> &[String] {
        &self.plan_notes
    }

    /// \[C-38\] What this run asks hints with, when they can change something: `tests` is on,
    /// here, and the adapter isn't Cargo's, whose keys come from its build. Results that stay on
    /// this machine have none ([`UnitResults::hints`]), and a system that shares none asks none.
    fn asker<'s>(
        &self,
        store: &'s dyn UnitResults,
        check_id: Digest,
        base: &KeyBase,
    ) -> Option<Asker<'s>> {
        let systems = shared::systems(base);
        if self.profile.hints == Hints::None || systems.is_empty() || !self.tests.is_on() {
            return None;
        }
        Some(Asker::new(store, check_id, systems, self.profile.word))
    }

    /// What the adapter wrote, before it reads it: the run's facts files, and the check's map.
    /// `Err` is what [`Observer::finished`] would have said already: `None` when the adapter
    /// wrote nothing, so that everything ran and no unit is recorded, or \[C-32\] a run kept
    /// pytest's in which pytest reported nothing. Then [`Adapter::read`] at
    /// [`Observer::read_at`], and [`Observer::finished`] with what it returned.
    pub fn read_context<'s>(
        &self,
        end: &Finish<'s>,
    ) -> Result<ReadContext<'s>, Option<Box<Observed>>> {
        let Some(files) = facts::read_all(&self.run_dir) else {
            return Err(None);
        };
        // \[C-32\] What a facts file says the runner left out that the plan didn't list, and
        // whether it ran on a stale build.
        let unlisted = facts::left_out(&files);
        let stale = facts::stale_build(&files);
        // \[C-32\] A start of the runner that began and never said it ended: what it ran can't
        // be told, so no unit and no test of the run records a pass; a fail still records.
        let unfinished = facts::unfinished_starts(&self.run_dir);
        let at = StoreAt {
            path: db::path(&self.cache, end.repository),
            check_id: store::check_id(&end.base, end.repository),
            base: end.base.clone(),
            adapter: self.profile.word,
            hints: self.profile.hints,
            keys: self.profile.keys,
        };
        // \[C-32\] Kept pytest's by the store's word, COMMAND passed, and pytest reported nothing:
        // counted, in the write that follows the run's record, and the second such run in a row
        // forgets the word, so the next run chooses afresh. One silent run proves nothing (a ctest
        // whose build directory is empty finds no test and passes), nor does a run that failed.
        // `kept` is only ever pytest's (`Session::start`), so its word is the profile's.
        if self.kept && end.command_passed && !files.iter().any(|f| f.adapter == self.profile.word)
        {
            let line = if db::silent_runs(&at.path, &at.check_id) >= 1 {
                "pytest reported none, so the next run chooses how to observe them afresh"
            } else {
                "pytest reported none this time"
            };
            return Err(Some(Box::new(Observed {
                store: Some(at),
                silent: true,
                lines: vec![format!(
                    "{}: test files weren't observed: {line}",
                    end.base.check
                )],
                ..Observed::default()
            })));
        }
        let loaded = db::load(&at.path, &at.check_id);
        // \[C-38\] In `observe`, what reuse would have done reads the hints a plan would have.
        let asker = matches!(self.how(end.mode), How::Observe)
            .then(|| self.asker(end.store, at.check_id, &end.base))
            .flatten();
        Ok(ReadContext {
            files,
            unlisted,
            stale,
            unfinished,
            at,
            unread: loaded.unread,
            map: loaded.map,
            asker,
        })
    }

    /// \[ADR 0178\] A run that pytest's adapter, which takes any COMMAND no other adapter knows,
    /// saw nothing of: no adapter wrote any facts at all, and this machine's store never held the
    /// check, so COMMAND's program starts a runner hushrun doesn't know (a script, `make`), and
    /// `tests` does nothing for it. Said every such run, once, and nothing is recorded; `None`
    /// for any other run that wrote nothing, as before.
    fn unknown_runner(
        &self,
        end: &Finish<'_>,
        files: &[facts::FactsFile],
        map: &store::Map,
    ) -> Option<Observed> {
        if self.profile.word != pytest::WORD || self.kept || !files.is_empty() || map.reported() {
            return None;
        }
        let does = match end.mode {
            Mode::Reuse => "tests: reuse reuses nothing here",
            _ => "tests: observe records nothing here",
        };
        Observed::unread(
            &end.base.check,
            &format!(
                "hushrun doesn't know the test runner {} starts, so {does}",
                self.program
            ),
        )
    }

    /// How [`decide`] reads a run in `mode`, by the plan this observer made, if any.
    fn how(&self, mode: Mode) -> How<'_> {
        match (mode, &self.plan) {
            (Mode::Reuse, Some(plan)) => How::Plan(plan),
            (Mode::Reuse, None) => How::Quiet,
            _ => How::Observe,
        }
    }

    /// What [`Adapter::read`] takes, for the run `end` says ended, whose files `context` holds.
    pub fn read_at<'a>(&'a self, end: &'a Finish<'_>, context: &'a ReadContext<'_>) -> ReadAt<'a> {
        self.reading(
            &context.files,
            end.root,
            end.cwd,
            end.tree,
            end.command_passed,
            &context.map,
            context.asker.as_ref(),
        )
    }

    /// What the adapter saw, decided, from what [`Adapter::read`] returned (`read`) at
    /// [`Observer::read_at`]: each unit's state, what the plan would have reused, and the lines
    /// that say so. `None` when the adapter wrote nothing, so that everything ran and no unit is
    /// recorded.
    pub fn finished(
        &self,
        end: &Finish<'_>,
        context: ReadContext<'_>,
        read: Result<Option<Read>, String>,
    ) -> Option<Observed> {
        let ReadContext {
            files,
            unlisted,
            stale,
            unfinished,
            at,
            unread,
            map,
            asker,
        } = context;
        let how = self.how(end.mode);
        let read = match read {
            Ok(Some(read)) => read,
            // \[C-32\] Left out what the plan didn't list: whatever else could be read, this start
            // decides nothing.
            Ok(None) => {
                if unlisted.is_none() && stale.is_none() {
                    return self.unknown_runner(end, &files, &map);
                }
                return Some(Observed {
                    left_out: unlisted,
                    stale_build: stale,
                    ..Observed::default()
                });
            }
            Err(why) => {
                return Observed::unread(&end.base.check, &why).map(|o| Observed {
                    left_out: unlisted,
                    stale_build: stale,
                    ..o
                });
            }
        };
        let left_out = read.left_out.clone().or(unlisted);
        let stale = read.stale_build.clone().or(stale);
        // \[C-32\] Left out what nothing listed, in a start whose plan listed nothing (`observe`,
        // or a plan that reused nothing): another start would be the same, and could fail one that
        // passed. No unit is recorded, said once, and COMMAND's own exit stands.
        let listed = self
            .plan
            .as_ref()
            .is_some_and(|plan| !plan.reuse.is_empty() || !plan.tests.listed().is_empty());
        if let Some(why) = &left_out
            && !listed
            && !self.whole
        {
            return Observed::unread(
                &end.base.check,
                &format!("its adapter left out what nothing listed ({why})"),
            );
        }
        let watches = facts::watches(&files);
        // \[C-40\] Why the adapter watched no test, when it says.
        let unwatched = files.iter().find_map(|f| {
            f.settings
                .get("watch")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });
        let fetched = asker
            .as_ref()
            .map(|asker| asker.fetched.borrow().clone())
            .unwrap_or_default();
        let mode = Modes {
            noun: self.profile.test_file,
            unit: self.unit,
            reads: self.reads,
            watches: &watches,
            unwatched,
            shared: &fetched,
            words: RunWords {
                started: unfinished.clone(),
                failed: read
                    .not_kept
                    .clone()
                    .or_else(|| facts::run_not_kept(&files)),
            },
        };
        // \[C-32\] What holds for the whole run, in each unit's facts, for the one function: a
        // start that didn't say what it saw, a stale build, and what the start with nothing listed
        // left out all the same.
        let mut read = read;
        for seen in read.seen.values_mut() {
            seen.facts.unfinished_start = unfinished.is_some();
            seen.facts.stale_build = stale.is_some();
            seen.facts.left_out_again = left_out.is_some() && self.whole;
        }
        let by_unit = read.failures_by_unit;
        let failed_words = mode.words.failed.clone();
        // \[C-180\] What this run's plan cost: its own time, and the build read again after COMMAND
        // when its reading couldn't be kept.
        let cost = match &how {
            How::Plan(plan) => plan.plan_ms.map(|plan_ms| units::PlanCost {
                plan_ms,
                read_ms: read.spent.reading_ms,
            }),
            _ => None,
        };
        let mut observed = decide(end, &self.tests, &mode, read, &map, at, how);
        observed.cost = cost;
        // \[C-32\] What holds for the whole run, said once: a start that didn't say what it saw,
        // or, in a run that failed whose failures aren't told by unit, the adapter's words for why
        // no pass of it is kept (Maven's cases no class owns, a facts file's `notKept`).
        if let Some(why) = &unfinished {
            observed.lines.push(format!(
                "{}: no test file or test records a pass: {why}",
                end.base.check
            ));
        } else if !end.command_passed
            && !by_unit
            && let Some(why) = failed_words.filter(|why| !why.is_empty())
        {
            observed.lines.push(format!("{}: {why}", end.base.check));
        }
        observed.left_out = left_out;
        observed.stale_build = stale;
        observed.ran_nothing = facts::ran_nothing(&files);
        observed.leave_out_at_most = facts::leave_out_at_most(&files);
        // \[C-32\] What an adapter's facts say people should know of this run, each said once.
        let notes: BTreeSet<&str> = files
            .iter()
            .filter_map(|f| f.settings.get("note").and_then(|v| v.as_str()))
            .collect();
        for note in notes {
            observed.lines.push(format!("{}: {note}", end.base.check));
        }
        // \[ADR 0072\] In `observe`, what reuse would have done needs the map: say once why there
        // was none. A plan said it already.
        if let (Some(unread), Mode::Observe) = (&unread, end.mode) {
            observed.lines.push(format!(
                "{}: with `tests: reuse`, every test file would have run: {}",
                end.base.check,
                unread.why()
            ));
        }
        Some(observed)
    }

    /// What [`Adapter::read`] takes to read what the adapter wrote in `files`: each unit as seen,
    /// whether failures are reported by unit, the four sets, the lists a plan would have keyed
    /// each unit by, with \[C-38\] the hints `asker` fetches, and what the map keeps.
    #[allow(clippy::too_many_arguments)]
    fn reading<'a>(
        &'a self,
        files: &'a [facts::FactsFile],
        root: &'a Path,
        cwd: &'a Path,
        tree: &'a Tree,
        command_passed: bool,
        map: &'a store::Map,
        asker: Option<&'a Asker<'a>>,
    ) -> ReadAt<'a> {
        ReadAt {
            files,
            root,
            cwd,
            tree,
            command_passed,
            map,
            asker,
            ignore: &self.tests.ignore,
            assigned: &self.assigned,
            by_test: self.unit == Unit::Test,
        }
    }

    /// \[C-32\] Sets up COMMAND's start once more, with nothing left out, after a start whose
    /// adapter left out what the plan didn't list (RFC 0003 principle 5: every failure of the
    /// machinery ends in "ran everything"): a directory of its own whose `hushrun.json` lists
    /// nothing, the variables pointing at it, and no plan, so that the run goes by that start
    /// alone. `extras`: what [`Adapter::again`] says of a run that listed no test file. `Err`
    /// why it can't be set up.
    pub fn whole_again(&mut self, extras: RunExtras) -> Result<(), String> {
        let dir = self.dir.join("whole");
        std::fs::create_dir_all(&dir)
            .map_err(|err| format!("can't make {}: {err}", dir.display()))?;
        let listed = Listed {
            extras,
            unit: self.unit,
            reads: self.reads,
            ..Listed::default()
        };
        write_run_file(&dir, &self.root, &listed)
            .map_err(|err| format!("can't write its plan: {err}"))?;
        for (name, value) in &mut self.variables {
            if name == facts::UNITS_VAR {
                *value = dir.clone().into_os_string();
            }
        }
        self.run_dir = dir;
        self.plan = None;
        self.whole = true;
        Ok(())
    }

    /// \[C-34, ADR 0069\] The second run of the audit (RFC 0003 §3.7): COMMAND as written, again,
    /// with a directory of its own whose `hushrun.json` lists every test file the first run saw
    /// but `again`, so that only those run. `None` when it can't be set up, and then each of them
    /// counts as having failed again. `extras`: what [`Adapter::again`] says for the first
    /// run's `observed.cwd` and `observed.unit_files`. Then [`Again::with_start`] with what
    /// [`Adapter::start_variables`] makes of [`Again::dir`].
    pub fn again(
        &self,
        observed: &Observed,
        again: &BTreeSet<String>,
        extras: RunExtras,
    ) -> Option<Again> {
        let dir = self.run_dir.join("again");
        std::fs::create_dir_all(&dir).ok()?;
        // \[C-39\] An audited test runs alone: every other test of its file is listed one by one,
        // and its file isn't listed whole.
        let mut reuse_tests: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in again {
            if let Some((unit, id)) = observed.again_tests.get(name) {
                let others = observed
                    .tests
                    .get(unit)
                    .into_iter()
                    .flat_map(BTreeMap::keys)
                    .filter(|other| *other != id && !again.contains(&units::test_name(unit, other)))
                    .cloned();
                reuse_tests.entry(unit.clone()).or_default().extend(others);
            }
        }
        let others: Vec<String> = observed
            .units
            .keys()
            .filter(|unit| !again.contains(*unit) && !reuse_tests.contains_key(*unit))
            .cloned()
            .collect();
        let mut binaries = Vec::new();
        if self.profile.binds {
            for unit in &others {
                let path = observed.executables.get(unit)?;
                let bytes = std::fs::read(path).ok()?;
                binaries.push(facts::Binary {
                    unit: unit.clone(),
                    path: path.clone(),
                    sha256: Digest::of(&bytes).hex(),
                });
            }
        }
        let listed = Listed {
            reuse: others,
            extras,
            binaries,
            test_binaries: Vec::new(),
            unit: self.unit,
            reads: self.reads,
            reuse_tests,
            known: None,
        };
        write_run_file(&dir, &self.root, &listed).ok()?;
        let mut variables = self.variables.clone();
        for (name, value) in &mut variables {
            if name == facts::UNITS_VAR {
                *value = dir.clone().into_os_string();
            }
        }
        Some(Again {
            dir,
            variables,
            start: Vec::new(),
            units: again.clone(),
        })
    }

    /// What [`Adapter::read`] takes to read the second run of an audit: its `files`
    /// ([`Again::files`]), against `tree` and an empty `map`. `passed`: the second COMMAND
    /// exited 0.
    pub fn again_read_at<'a>(
        &'a self,
        files: &'a [facts::FactsFile],
        observed: &'a Observed,
        tree: &'a Tree,
        passed: bool,
        map: &'a store::Map,
    ) -> ReadAt<'a> {
        self.reading(files, &self.root, &observed.cwd, tree, passed, map, None)
    }

    /// \[C-34\] How each test file of `again` ended in its second run: `Passed`, or any other
    /// state, which counts as having failed again. `passed`: the second COMMAND exited 0;
    /// `read`, what [`Adapter::read`] returned at [`Observer::again_read_at`], `None` when it
    /// read nothing or failed. \[C-39\] And each test of it, by name, from its own facts.
    pub fn again_ended(
        &self,
        again: &Again,
        observed: &Observed,
        passed: bool,
        read: Option<Read>,
    ) -> BTreeMap<String, State> {
        again
            .units
            .iter()
            .map(|name| {
                let state = read
                    .as_ref()
                    .and_then(|read| {
                        let run = RunFacts {
                            command_passed: passed,
                            failures_by_unit: read.failures_by_unit,
                            planned: false,
                        };
                        if let Some((unit, id)) = observed.again_tests.get(name) {
                            let seen = read.seen.get(unit)?;
                            let decided = tests_decided(seen.tests.as_ref()?, &seen.facts, |_| run);
                            return decided.get(id).map(|(decision, _)| decision.state);
                        }
                        let seen = read.seen.get(name)?;
                        Some(units::state(&seen.facts, &run))
                    })
                    .unwrap_or(State::NotRun);
                (name.clone(), state)
            })
            .collect()
    }
}

/// What [`Observer::plan_context`] read for a plan: the check's map, and \[C-38\] what asks
/// hints.
pub struct PlanContext<'s> {
    map: store::Map,
    asker: Option<Asker<'s>>,
}

/// What [`Observer::read_context`] read after COMMAND: the facts files, what holds for the whole
/// run, the check's map, and \[C-38\] what asks hints.
pub struct ReadContext<'s> {
    files: Vec<facts::FactsFile>,
    unlisted: Option<String>,
    stale: Option<String>,
    unfinished: Option<String>,
    at: StoreAt,
    unread: Option<db::Unread>,
    map: store::Map,
    asker: Option<Asker<'s>>,
}

/// \[C-38\] The hints `asker` fetches for the check's sources in `sets` (or every file of the
/// adapter's kinds, Vitest's), read against `tree`; none without one.
fn fetch(
    asker: Option<&Asker<'_>>,
    hints: Hints,
    sets: &units::Sets,
    tree: &Tree,
    ignore: &[hushrun_core::glob::Pattern],
) -> Shared {
    asker.map_or_else(Shared::default, |asker| {
        asker.fetch(&shared::sources(hints, sets, tree, ignore), tree)
    })
}

/// \[C-22\] What `hushrun ready` needs to say how many test files a run would run.
pub struct Preview<'a> {
    pub base: KeyBase,
    pub repository: Option<&'a str>,
    pub command: &'a [String],
    pub tests: &'a Tests,
    /// The scope's files looked at.
    pub tree: &'a Tree,
    pub store: &'a dyn UnitResults,
    pub counts: &'a dyn Fn(&RunResult) -> bool,
    pub root: &'a Path,
    pub cwd: &'a Path,
    /// \[C-34, ADR 0189\] How a run's audit would draw.
    pub audit: units::Audit,
}

/// \[C-22\] What a run's plan would come to, as far as `hushrun ready` can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Previewed {
    /// `run` of `total` test files would run, `reused` would be reused, and `audited` of those
    /// that could be would run as a check.
    Plan {
        total: usize,
        run: usize,
        reused: usize,
        audited: usize,
        /// \[C-39\] With tests as the unit, what the plan would reuse counted with them.
        tests: Option<TestsCounted>,
        /// \[C-39\] The adapter's word for its test files ([`Adapter::test_file`]).
        noun: &'static str,
        /// \[C-34\] Why every one runs, when none would be reused, as a run's line says it.
        why: Option<String>,
    },
    /// The check's reuse is suspended: why, as a run says it.
    Suspended(String),
}

/// \[C-22\] The plan a run of `command` would make (C-34), for `hushrun ready`, from what is on
/// this machine and one batch lookup: `None` when it can't tell without starting a tool or a
/// build (Cargo, Go), when no adapter would load, or when the lookup fails. It writes nothing,
/// and sends nothing but the lookup.
pub fn preview(p: &Preview<'_>) -> Option<Previewed> {
    let cache = crate::context::cache_dir()?;
    let check_id = store::check_id(&p.base, p.repository);
    let stored = db::adapter_of(&db::path(&cache, p.repository), &check_id);
    let adapter = adapter::choose_kept(p.command, p.cwd, stored.as_deref()).ok()?;
    let loaded = db::load(&db::path(&cache, p.repository), &check_id);
    if loaded.unread.is_some() {
        return None;
    }
    let map = loaded.map;
    let systems = shared::systems(&p.base);
    let asker =
        (!systems.is_empty()).then(|| Asker::new(p.store, check_id, systems, adapter.word()));
    let found = adapter
        .plan_from_files(&PlanAt {
            tree: p.tree,
            root: p.root,
            cwd: p.cwd,
            map: &map,
            asker: asker.as_ref(),
            ignore: &p.tests.ignore,
            compile_env: &[],
            assigned: &command::assignments(p.command),
            by_test: false,
        })
        .ok()??;
    let total = found.known.len();
    if total == 0 || total > MOST_UNITS {
        return None;
    }
    let keyer = Keyer::new(p.tree, &found.sets, &p.base, adapter.keys());
    let keyed = keyed(&keyer, &found.known, p.tests);
    let lookup = shared::lookup(p.store, all_keys(&keyed), p.counts).ok()?;
    if !lookup.reuse.allows_reuse() {
        return Some(Previewed::Suspended(suspended(
            &p.base.check,
            &lookup.reuse,
        )));
    }
    let (unit, reads, _) = what_it_reuses(p.tests, &Profile::of(adapter.as_ref()));
    let mut passed: BTreeMap<String, Found> = BTreeMap::new();
    let mut keys: BTreeMap<String, Digest> = BTreeMap::new();
    for (test_file, lists) in &keyed {
        let lists_keys: Vec<Option<Digest>> = lists.iter().map(|(key, _)| *key).collect();
        if whole_reusable(&map, test_file)
            && let Choice::Passed(_, key) = shared::choose(&lists_keys, &lookup.found)
            && let Some(found) = lookup.found.get(&key)
        {
            passed.insert(test_file.clone(), found.clone());
            keys.insert(test_file.clone(), key);
        }
    }
    // \[C-34, C-39, C-22\] Which test files and tests an audit runs depends on the run's start:
    // this one's is now.
    let started = Time::from_timestamp(jiff::Timestamp::now()).to_string();
    let audited = units::audited(
        passed.keys().map(|unit| (unit.as_str(), &keys[unit])),
        &started,
        p.audit,
    )
    .len();
    let reused = passed.len() - audited;
    // \[C-39, C-22\] With tests as the unit, the second tier as a run's plan makes it, counted
    // as its line counts it.
    let tests = (unit == Unit::Test)
        .then(|| {
            let fetched = asker
                .as_ref()
                .map(|asker| asker.fetched.borrow().clone())
                .unwrap_or_default();
            let tested = plan_tests(&TestsAt {
                keyer: &keyer,
                reads,
                test_lists: &adapter::TestLists::new(),
                listed: &found.listed,
                tree: p.tree,
                keyed: &keyed,
                map: &map,
                shared: &fetched,
                passed: &passed,
                keys: &keys,
                store: p.store,
                counts: p.counts,
                started: &started,
                audit: p.audit,
            })
            .ok()?;
            // \[C-34\] As a run's plan: a test file one of whose tests is audited isn't reused
            // whole.
            let partly = tested.audited_whole();
            let untold = untold_audited(&passed, &keys, &tested, &started, p.audit);
            let reuse: BTreeSet<String> = passed
                .keys()
                .filter(|unit| !partly.contains(*unit) && !untold.contains(*unit))
                .cloned()
                .collect();
            Some(tests_counted(
                found.known.iter().map(|(unit, _)| unit),
                &reuse,
                &tested,
            ))
        })
        .flatten();
    let why = (passed.is_empty()).then(|| {
        why_every(
            &map,
            p.tree,
            &found.sets,
            found.known.iter().map(|(unit, _)| unit),
            adapter.test_file(),
            None,
        )
    });
    Some(Previewed::Plan {
        total,
        run: total - reused,
        reused,
        audited,
        tests,
        noun: adapter.test_file(),
        why,
    })
}

/// \[C-22\] `hushrun ready`'s line for a check whose plan `previewed` says, after `label`: what CI
/// would run, or with results here (`here`) what a run here would, counted as a run's line counts
/// (C-39), each adapter's units in its own word.
pub fn previewed_line(previewed: &Previewed, label: &str, here: bool) -> String {
    let who = if here { "a run here would" } else { "CI would" };
    let passed = if here { "passed here" } else { "passed" };
    let n = |n: usize| words::thousands(n as u64);
    match previewed {
        Previewed::Suspended(why) => format!("{label}: every test file runs: {why}"),
        Previewed::Plan {
            total,
            tests: Some(counted),
            noun,
            ..
        } if counted.one_by_one > 0 || counted.tests.is_some_and(|(_, r)| r > 0) => {
            // \[C-39\] With tests as the unit: tests, where every test file's are known here.
            match counted.tests {
                Some((all, reused_tests)) => {
                    let they = if reused_tests == 1 { "it" } else { "they" };
                    format!(
                        "{label}: {who} run {} of {}, in {} of {}; {} already {passed} on the files {they} read",
                        n(all - reused_tests),
                        count_tests(all as u64),
                        n(counted.files_run),
                        test_files_grouped(counted.files_total as u64, noun),
                        n(reused_tests),
                    )
                }
                None => {
                    let they = if counted.files_reused == 1 {
                        "it"
                    } else {
                        "they"
                    };
                    format!(
                        "{label}: {who} run {} of {}; {} already {passed} on the files {they} read, and so did {} of the others",
                        n(counted.files_run),
                        test_files_grouped(*total as u64, noun),
                        n(counted.files_reused),
                        count_tests(counted.one_by_one as u64),
                    )
                }
            }
        }
        Previewed::Plan {
            total,
            run,
            reused,
            noun,
            why,
            ..
        } => {
            if *reused == 0 {
                let all = format!(
                    "{label}: {who} run all {}",
                    test_files_grouped(*total as u64, noun)
                );
                match why {
                    Some(why) => format!("{all}: {why}"),
                    None => all,
                }
            } else {
                let they = if *reused == 1 { "it" } else { "they" };
                format!(
                    "{label}: {who} run {} of {}; {} already {passed} on the files {they} read",
                    n(*run),
                    test_files_grouped(*total as u64, noun),
                    n(*reused),
                )
            }
        }
    }
}

/// Each test file's lists with the key of each for the files on disk now (C-31): those
/// `tests.always` names and those no list is known for left out.
type Keyed = BTreeMap<String, Vec<(Option<Digest>, List)>>;

fn keyed(keyer: &Keyer<'_>, known: &Known, tests: &Tests) -> Keyed {
    known
        .iter()
        .filter(|(unit, _)| !tests.always_runs(unit))
        .filter_map(|(unit, lists)| {
            let lists = lists
                .as_ref()?
                .iter()
                .map(|list| (keyer.key(unit, &list.files, &list.outside), list.clone()))
                .collect();
            Some((unit.clone(), lists))
        })
        .collect()
}

/// Every key of `keyed`.
fn all_keys(keyed: &Keyed) -> impl Iterator<Item = Digest> + '_ {
    keyed.values().flatten().filter_map(|(key, _)| *key)
}

/// \[ADR 0069\] The one list a Cargo test binary is keyed by: what its dep-info says it is built
/// from, and \[ADR 0095, 0096\] what it says the build read of the environment and its build
/// scripts gave it.
fn built_list(reads: &BTreeSet<String>, outside: units::Outside) -> List {
    List {
        files: reads.clone(),
        reads: reads.clone(),
        dirs: BTreeSet::new(),
        outside,
        from: shared::From::Build,
    }
}

/// What `hushrun.json` lists for adapters (C-32).
#[derive(Debug, Default)]
struct Listed {
    /// Units an adapter may deselect whole.
    reuse: Vec<String>,
    /// What the adapter checks before it deselects any.
    extras: RunExtras,
    /// \[ADR 0069\] The reused test binaries.
    binaries: Vec<facts::Binary>,
    /// \[C-146\] The test binaries some of whose tests `reuse_tests` lists.
    test_binaries: Vec<facts::Binary>,
    /// \[ADR 0080\] What the run reuses one by one, and what a test is taken to have read.
    unit: Unit,
    reads: Reads,
    /// \[ADR 0080\] Tests an adapter may deselect one by one, by unit, each by its id.
    reuse_tests: BTreeMap<String, Vec<String>>,
    /// \[C-46\] The test files the check's store knows, when the run says.
    known: Option<Vec<String>>,
}

/// \[ADR 0069\] Writes `hushrun.json` in `dir` whole: the repository's root and what `listed`
/// says.
fn write_run_file(dir: &Path, root: &Path, listed: &Listed) -> std::io::Result<()> {
    let run = facts::RunFile {
        schema: facts::RUN_SCHEMA.into(),
        root: root.to_path_buf(),
        reuse: listed.reuse.clone(),
        python_files: listed.extras.python_files.clone(),
        binaries: listed.binaries.clone(),
        test_binaries: listed.test_binaries.clone(),
        test_files: listed.extras.test_files.clone(),
        unit: Some(listed.unit.word().to_string()),
        reads: Some(listed.reads.word().to_string()),
        reuse_tests: listed.reuse_tests.clone(),
        known: listed.known.clone(),
    };
    let bytes = serde_json::to_vec(&run).map_err(std::io::Error::other)?;
    facts::write_whole(&dir.join(facts::RUN_FILE), &bytes)
}

/// Sets `variables` on `command`. \[C-50\] `NODE_OPTIONS` keeps what the command was given
/// already (the build's TypeScript hook, B-100): the adapter's addition goes after it, not over
/// it.
fn apply_variables(variables: &[(String, OsString)], command: &mut Command) {
    for (name, value) in variables {
        let value = if name == "NODE_OPTIONS" {
            let given = command
                .get_envs()
                .find(|(n, _)| *n == "NODE_OPTIONS")
                .and_then(|(_, v)| v.map(OsStr::to_os_string));
            beside(given, std::env::var_os("NODE_OPTIONS"), value)
        } else {
            value.clone()
        };
        command.env(name, value);
    }
}

/// \[C-50\] `ours`, the environment's `had` with an addition, given after `given`, which holds
/// `had` with another addition: `given` then ours. Without `given`, ours.
fn beside(given: Option<OsString>, had: Option<OsString>, ours: &OsString) -> OsString {
    let Some(given) = given.filter(|g| !g.is_empty() && g != ours) else {
        return ours.clone();
    };
    let had = had.unwrap_or_default();
    let (Some(ours_text), Some(had_text)) = (ours.to_str(), had.to_str()) else {
        return ours.clone();
    };
    let Some(added) = ours_text.strip_prefix(had_text) else {
        return ours.clone();
    };
    let mut out = given;
    let added = added.trim_start();
    if !added.is_empty() {
        out.push(" ");
        out.push(added);
    }
    out
}

/// \[C-34\] The second run of an audit: its directory, the variables that point COMMAND at it,
/// and the test files it runs.
pub struct Again {
    dir: PathBuf,
    variables: Vec<(String, OsString)>,
    /// \[ADR 0120\] What the adapter gives this start besides, from its `hushrun.json`.
    start: Vec<(String, Option<OsString>)>,
    pub units: BTreeSet<String>,
}

impl Again {
    /// The second run's directory, which [`Adapter::start_variables`] reads.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// \[ADR 0120\] With `start`, what [`Adapter::start_variables`] made of [`Again::dir`].
    pub fn with_start(self, start: Vec<(String, Option<OsString>)>) -> Again {
        Again { start, ..self }
    }

    /// What the adapter wrote in the second run's directory, for [`Observer::again_read_at`].
    pub fn files(&self) -> Vec<facts::FactsFile> {
        facts::read_all(&self.dir).unwrap_or_default()
    }

    /// Gives COMMAND the variables of the second run.
    pub fn apply(&self, command: &mut Command) {
        apply_variables(&self.variables, command);
        apply_start(command, &self.start);
    }
}

/// \[ADR 0120\] Gives a start of COMMAND what [`adapter::Adapter::start_variables`] made.
fn apply_start(command: &mut Command, start: &[(String, Option<OsString>)]) {
    for (name, value) in start {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// What the plan needs (RFC 0003 §3.5 step 1).
pub struct PlanInput<'a> {
    /// What every unit key holds of the run's key.
    pub base: KeyBase,
    /// The repository the run names (C-10), which the check's map and audit are kept by.
    pub repository: Option<&'a str>,
    /// The scope's files now, which COMMAND will run on.
    pub tree: &'a Tree,
    /// Where results are found, and the check's reuse state.
    pub store: &'a dyn UnitResults,
    /// Whether a run's result counts here (C-10, C-25).
    pub counts: &'a dyn Fn(&RunResult) -> bool,
    pub root: &'a Path,
    pub cwd: &'a Path,
    /// The run's start, RFC 3339: with each key, what chooses the audited.
    pub started: &'a str,
    /// \[C-34, ADR 0189\] How the audit draws: [`units::Audit::EachUnit`] but in hushrun's own
    /// tests.
    pub audit: units::Audit,
}

/// What a run knows when COMMAND has ended, for [`Session::finish`].
pub struct Finish<'a> {
    /// What every unit key holds of the run's key.
    pub base: KeyBase,
    /// The repository the run names (C-10), which the check's map and audit are kept by.
    pub repository: Option<&'a str>,
    /// The scope's files now, which COMMAND ran on.
    pub tree: &'a Tree,
    pub command_passed: bool,
    /// Whether a run's result counts here: the rule a check's pass is held to (C-10, C-25).
    pub counts: &'a dyn Fn(&RunResult) -> bool,
    pub store: &'a dyn UnitResults,
    pub root: &'a Path,
    pub cwd: &'a Path,
    /// The check's mode.
    pub mode: Mode,
}

/// `{total, ran, reused}`, a run's units (C-10), and \[ADR 0069\] why none was reused, when
/// something stopped it: `ranAnyway`, a word as the check's own `ranAnyway` is one.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    /// Test files, as before: \[ADR 0080\] one is reused when none of its tests ran.
    pub total: u64,
    pub ran: u64,
    pub reused: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_anyway: Option<String>,
    /// \[ADR 0074\] In a run that reused test files, how long they took when they last ran, by
    /// their recorded results: what reusing saved, which the dashboard shows beside what skips
    /// saved. Never in `observe`, which saved nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_ms: Option<u64>,
    /// \[ADR 0080\] In a run with `tests.unit: test` whose adapter told its tests, the same three
    /// numbers for tests (C-10, C-39).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<TestCounts>,
    /// \[C-163\] How many of those that ran, the plan's audit ran though they had passed on the
    /// same files: tests, where the run counts tests. Left out when none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub audited: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// \[ADR 0080\] `units.tests`: a run's tests, how many it had, ran and reused (C-10).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestCounts {
    pub total: u64,
    pub ran: u64,
    pub reused: u64,
}

/// How [`decide`] reads a run: as `observe` does, with what the plan would have done; with the
/// plan reuse made; or quietly, in `reuse` with no plan, where a line before COMMAND said why.
enum How<'a> {
    Observe,
    Plan(&'a Plan),
    Quiet,
}

/// What a run observed, decided.
#[derive(Debug, Default)]
pub struct Observed {
    /// \[C-39\] The adapter's word for its test files (`test program`), for the run's last line;
    /// empty for a run whose units weren't read.
    pub noun: &'static str,
    /// Each unit's state, and the key it records under, when it records.
    pub units: BTreeMap<String, (State, Option<Digest>)>,
    /// The units the plan would have reused.
    pub would_reuse: BTreeSet<String>,
    /// \[C-39\] The tests the plan would have reused one by one, by name.
    pub would_reuse_tests: BTreeSet<String>,
    /// \[C-39\] Each unit's tests and their states, when its adapter told them.
    pub tests: BTreeMap<String, BTreeMap<String, State>>,
    /// \[C-39\] Of `again`, the tests, each by name with its unit and id.
    again_tests: BTreeMap<String, (String, String)>,
    /// `None` when no unit could be read at all.
    pub counts: Option<Counts>,
    /// What the run says, each a line after `hushrun: `.
    pub lines: Vec<String>,
    /// \[C-34\] Test files whose key had a pass that counted, which ran and failed: each runs once
    /// more ([`Session::again`]), with the key of that pass.
    pub again: BTreeMap<String, Digest>,
    records: Vec<UnitRecord>,
    /// \[C-161\] The key each test file and test records under, by name, for the second run's
    /// mark and for the lines that name what the server said of a key.
    recorded: BTreeMap<String, Digest>,
    mapped: BTreeMap<String, Mapped>,
    rest: BTreeMap<String, String>,
    sources: BTreeSet<String>,
    disagreements: Vec<(String, Digest)>,
    /// \[ADR 0072\] Where what this run learned goes: this machine's store, and the check in it.
    store: Option<StoreAt>,
    edges: BTreeSet<db::Edge>,
    executables: BTreeMap<String, PathBuf>,
    cwd: PathBuf,
    /// \[ADR 0071\] The test files the runner listed, for the map and a second run.
    unit_files: BTreeSet<String>,
    /// \[C-38\] The hints this run read, which it notes as known.
    received: Vec<db::HintKnown>,
    /// \[C-38\] Where this run's hint goes, and its key.
    share: Option<shared::Place>,
    /// \[C-38\] What this run's hint says of each test file reused on what its build is made of
    /// alone, which no row of the store holds.
    built: BTreeMap<String, hushrun_core::hints::Unit>,
    /// \[C-32\] The adapter left out what the plan didn't list, and why: this start decides
    /// nothing, and COMMAND starts once more with nothing left out.
    pub left_out: Option<String>,
    /// \[C-32\] The runner ran on a stale build, and why: a run that passed records nothing.
    pub stale_build: Option<String>,
    /// \[C-32\] The runner executed no test (`settings.ranNothing`), with its adapter's note: the
    /// store keeps it with the check, and the next plan's line goes by it.
    ran_nothing: Option<String>,
    /// \[C-46\] What each JUnit 4 task of the run leaves out at most; `None` when no task told.
    leave_out_at_most: Option<Vec<store::LeaveOutAtMost>>,
    /// \[C-32\] pytest's adapter was kept by the store's word and reported nothing in a run that
    /// passed: counted, and the second such run in a row forgets the check, word and map.
    silent: bool,
    /// \[C-39\] Whether tests were decided one by one in this run, and \[C-40\] what each was
    /// taken to have read: what its hint holds of them (C-41).
    by_test: bool,
    reads: Reads,
    /// \[C-41\] The test files that ran whole but for tests reused one by one: their hint is
    /// this machine's to send, as a test file that ran is.
    partly: BTreeSet<String>,
    /// \[C-180\] What this run's plan cost, when a plan was made and measured.
    pub cost: Option<units::PlanCost>,
}

impl Observed {
    /// Where COMMAND ran, which [`Adapter::again`] takes for the audit's second run.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// \[ADR 0071\] The test files the runner listed, which [`Adapter::again`] takes for the
    /// audit's second run.
    pub fn unit_files(&self) -> &BTreeSet<String> {
        &self.unit_files
    }

    /// A run whose units couldn't be read: it says why, and records nothing of them.
    fn unread(check: &hushrun_core::CheckName, why: &str) -> Option<Observed> {
        Some(Observed {
            lines: vec![format!("{check}: test files weren't observed: {why}")],
            ..Observed::default()
        })
    }

    /// The test files' results this run records (C-33).
    pub fn records(&self) -> &[UnitRecord] {
        &self.records
    }

    /// \[C-161\] The unit or test `name` failed and passed when it ran once more: its result says
    /// `again: pass`, when it has a level the server can count it by.
    pub fn mark_again(&mut self, name: &str) {
        let Some(key) = self.recorded.get(name) else {
            return;
        };
        for record in self.records.iter_mut().filter(|r| r.key == *key) {
            if record.failed() && record.level.is_some() {
                record.again = Some(store::Again::Pass);
            }
        }
    }

    /// \[C-165\] The result the test file or test `name` records in this run, when it records.
    pub fn record_of(&self, name: &str) -> Option<&UnitRecord> {
        let key = self.recorded.get(name)?;
        self.records.iter().find(|r| r.key == *key)
    }

    /// \[C-161\] The name of the test file or test that records under `key` in this run.
    pub fn name_of(&self, key: &Digest) -> Option<&str> {
        self.recorded
            .iter()
            .find(|(_, k)| *k == key)
            .map(|(name, _)| name.as_str())
    }

    /// \[C-34\] Keeps a disagreement that a second run confirmed, for the check's audit file.
    pub fn disagree(&mut self, unit: &str, key: Digest) {
        self.disagreements.push((unit.to_string(), key));
    }

    /// Writes what this run learned for the next into this machine's store, in one transaction
    /// (ADR 0072): the map, the edges and the audit's disagreements. Only when the files didn't
    /// change while COMMAND ran, which the caller checked. A store that can't be written costs the
    /// next run its reuse, and nothing else.
    pub fn keep(&self, run_key: &Digest, tree: &Tree, now: Time, duration_ms: u64) {
        let Some(at) = &self.store else {
            return;
        };
        if self.silent {
            if let Err(err) = db::note_silent(&at.path, &at.check_id) {
                tracing::debug!("the check's silent run wasn't noted: {}", err.why());
            }
            return;
        }
        let found: Vec<Disagreement> = self
            .disagreements
            .iter()
            .map(|(unit, key)| Disagreement {
                unit: unit.clone(),
                key: *key,
                run_key: *run_key,
                at: now,
            })
            .collect();
        // \[C-37\] Every unit the run's adapter told, whatever became of it.
        let known: BTreeSet<String> = self.units.keys().cloned().collect();
        // \[C-33\] A run that reused nothing took what reuse can save at most.
        let reused_nothing = self.counts.as_ref().is_none_or(|counts| {
            counts.reused == 0 && counts.tests.as_ref().is_none_or(|tests| tests.reused == 0)
        });
        let write = db::Write {
            check_id: at.check_id,
            base: &at.base,
            adapter: at.adapter,
            seen: &self.mapped,
            tree,
            rest: &self.rest,
            sources: &self.sources,
            unit_files: (!self.unit_files.is_empty()).then_some(&self.unit_files),
            known: &known,
            // A run that executed no test took nothing of the tests' time.
            whole_ms: (reused_nothing && self.ran_nothing.is_none()).then_some(duration_ms),
            ran_nothing: self.ran_nothing.as_deref(),
            leave_out_at_most: self.leave_out_at_most.as_deref(),
            edges: &self.edges,
            disagreements: &found,
            hints: &self.received,
            now_ms: now.millis(),
            cost: self.cost,
        };
        let writing = std::time::Instant::now();
        let written = db::write(&at.path, &write);
        adapter::phase("store write", writing, None);
        if let Err(err) = written {
            tracing::debug!("what the test files read wasn't kept: {}", err.why());
        }
    }

    /// \[C-38\] Sends what this machine's store now says this run's test files read, as a hint
    /// under this machine's system: every test file it executed and fully observed, \[C-41\] or ran
    /// but for tests reused one by one, and every one it reused, with the list whose key hit; and
    /// their tests (`hint_tests`). After [`Observed::keep`], for a run recorded on a
    /// server that keeps test files' results. One `PUT`, and none when this machine already sent
    /// or received a hint with its content id for the address and system. A `PUT` that fails
    /// leaves no note, so the next run of the check sends it again; it is said for debug only, as
    /// the store's errors are. `Some` line to say once when the hint is too large to send, or
    /// \[C-41\] went without tests' lists or tests to fit.
    pub fn share(&self, results: &dyn UnitResults, now: Time) -> Option<String> {
        let (Some(at), Some(place), Some(os)) =
            (&self.store, &self.share, hushrun_core::hints::Os::this())
        else {
            return None;
        };
        let loaded = db::load(&at.path, &at.check_id);
        if let Some(unread) = loaded.unread {
            tracing::debug!("no hint sent: {}", unread.why());
            return None;
        }
        let map = loaded.map;
        let units: BTreeMap<String, hushrun_core::hints::Unit> = self
            .units
            .iter()
            .filter(|(unit, (state, _))| {
                state.recorded().is_some() || *state == State::Reused || self.partly.contains(*unit)
            })
            .filter_map(|(unit, _)| {
                let Some(mapped) = map.units.get(unit) else {
                    return Some((unit.clone(), self.built.get(unit)?.clone()));
                };
                // Another system's list stays that system's: never sent as this one's.
                let ours = match mapped.origin {
                    Origin::SeenHere => true,
                    Origin::Shared(from) => from == os,
                };
                (ours && mapped.not_followed.is_empty()).then(|| {
                    let unit_seen = hushrun_core::hints::Unit {
                        reads: mapped.reads.keys().cloned().collect(),
                        dirs: mapped.dirs.clone(),
                    };
                    (unit.clone(), unit_seen)
                })
            })
            .collect();
        if units.is_empty() {
            return None;
        }
        // \[ADR 0071\] Only an adapter whose hints go by its kinds (Vitest) has a list of test
        // files that is its runner's own.
        let unit_files = match at.hints {
            Hints::Kinds(_) => map.unit_files.clone(),
            Hints::None | Hints::Sources => BTreeSet::new(),
        };
        let tests = self.hint_tests(&map, &units);
        let hint = hushrun_core::hints::Hint {
            tests,
            adapter: at.adapter.to_string(),
            units,
            unit_files,
        };
        let check = &at.base.check;
        let (written, said) = match hushrun_core::hints::write_fitting(&hint, &place.key) {
            Ok((written, hushrun_core::hints::Trimmed::Nothing)) => (written, None),
            Ok((written, hushrun_core::hints::Trimmed::Lists)) => (
                written,
                Some(format!(
                    "{check}: what each of its tests read wasn't shared with other machines: it is too large, so they take each test to have read what its test file read"
                )),
            ),
            Ok((written, hushrun_core::hints::Trimmed::Tests)) => (
                written,
                Some(format!(
                    "{check}: its tests weren't shared with other machines: there are too many, so they reuse them by test file"
                )),
            ),
            Err(hushrun_core::hints::Unwritable::TooLarge { what, size, most }) => {
                let what = match what {
                    "unit files" => "test files listed",
                    "entries" => "files read",
                    "paths" => "files",
                    "bytes of content" | "bytes compressed" => "bytes",
                    other => other,
                };
                return Some(format!(
                    "{}: what its test files read wasn't shared with other machines: it is too large ({size} {what}, more than {most})",
                    at.base.check
                ));
            }
            Err(err) => {
                tracing::debug!("no hint sent: {err}");
                return None;
            }
        };
        if db::hint_known(
            &at.path,
            &at.check_id,
            &place.address,
            os,
            &written.content_id,
        ) {
            return said;
        }
        let to = store::HintPlace {
            check_id: at.check_id,
            address: place.address,
            os,
        };
        match results.put_hint(&to, &written.bytes) {
            Ok(()) => {
                let sent = db::HintKnown {
                    address: place.address,
                    os,
                    content_id: written.content_id,
                    how: db::HintHow::Sent,
                };
                if let Err(err) = db::note_hints(&at.path, &at.check_id, &[sent], now.millis()) {
                    tracing::debug!("the hint sent wasn't noted: {}", err.why());
                }
            }
            Err(why) => tracing::debug!("the hint wasn't sent: {why}"),
        }
        said
    }

    /// \[C-41, ADR 0082\] The tests this run's hint holds of the test files it sends (`units`),
    /// from this machine's store (`map`), each that has a key: one it saw pass or fail, never one
    /// not followed or not run. With `reads: test`, each with its own list, or `None` when it read
    /// its test file's. With `reads: file`, ids alone, and only of test files that didn't pass
    /// whole: one that did records no test's key. None when tests weren't decided one by one.
    fn hint_tests(
        &self,
        map: &store::Map,
        units: &BTreeMap<String, hushrun_core::hints::Unit>,
    ) -> BTreeMap<String, BTreeMap<String, Option<hushrun_core::hints::Unit>>> {
        if !self.by_test {
            return BTreeMap::new();
        }
        units
            .keys()
            .filter_map(|unit| {
                let mapped = map.units.get(unit)?;
                let whole = self
                    .units
                    .get(unit)
                    .is_some_and(|(state, _)| matches!(state, State::Passed | State::Reused));
                if self.reads == Reads::File && whole {
                    return None;
                }
                let tests: BTreeMap<String, Option<hushrun_core::hints::Unit>> = mapped
                    .tests
                    .iter()
                    .filter(|(_, row)| matches!(row.state, State::Passed | State::Failed))
                    .map(|(id, row)| {
                        let list = match self.reads {
                            Reads::Test => {
                                row.list.as_ref().map(|list| hushrun_core::hints::Unit {
                                    reads: list.reads.keys().cloned().collect(),
                                    dirs: list.dirs.clone(),
                                })
                            }
                            Reads::File => None,
                        };
                        (id.clone(), list)
                    })
                    .collect();
                (!tests.is_empty()).then(|| (unit.clone(), tests))
            })
            .collect()
    }
}

/// One test file, or several, for people, in the adapter's word (`noun`, C-39): `1 test program`,
/// `22 test programs`, `3 test classes`.
fn test_files(n: u64, noun: &str) -> String {
    match n {
        1 => format!("1 {noun}"),
        n => format!("{n} {}", plural(noun)),
    }
}

/// \[C-39\] An adapter's word for its test files, made plural: `test binaries`, `test classes`,
/// `packages`.
pub fn plural(noun: &str) -> String {
    if let Some(stem) = noun.strip_suffix('y') {
        format!("{stem}ies")
    } else if noun.ends_with('s') {
        format!("{noun}es")
    } else {
        format!("{noun}s")
    }
}

/// \[C-39\] Whether a test file may be reused whole, beside what its key says: not when one of its
/// tests wasn't followed the last time it ran here, since its own pass may stand on a run before
/// that; with tests as the unit its other tests may still be reused one by one. For either unit:
/// a check switched from `unit: test` back to `unit: file` keeps the guard its test's row holds.
/// The plan, what `observe` says, `hushrun ready` and `hushrun why` all ask it.
fn whole_reusable(map: &store::Map, test_file: &str) -> bool {
    !map.units
        .get(test_file)
        .is_some_and(|m| m.tests.values().any(|t| t.state == State::NotObserved))
}

/// \[C-39\] One test file, or `2,140 test files`, for the lines that count tests, in the adapter's
/// word (`noun`).
fn test_files_grouped(n: u64, noun: &str) -> String {
    match n {
        1 => format!("1 {noun}"),
        n => format!("{} {}", words::thousands(n), plural(noun)),
    }
}

/// \[C-33, C-39\] What reuse saved, from the recorded durations of what it reused (`saved_ms`):
/// never more than `whole_ms`, the longest this check took here when it reused nothing, since a
/// runner with workers counts each test's own time and a person waits for the whole. `None`
/// when no such run is kept here: then the count is said without a time.
fn saving(saved_ms: u64, whole_ms: Option<u64>) -> Option<u64> {
    whole_ms.map(|whole| saved_ms.min(whole))
}

/// \[C-34\] The audit's clause where a line counts test files with the tests reused one by one
/// beside them: its `files` (run whole, their tests unknown here) and its `tests`, each in its
/// word: `, and 1 more test that already passed runs anyway, as a check`, `, and 1 more test file
/// and 2 more tests that already passed run anyway, as a check`.
fn checked_apart(files: usize, tests: usize, noun: &str) -> String {
    let files_said = match files {
        1 => format!("1 more {noun}"),
        n => format!("{} more {}", words::thousands(n as u64), plural(noun)),
    };
    let tests_said = match tests {
        1 => "1 more test".to_string(),
        n => format!("{} more tests", words::thousands(n as u64)),
    };
    let what = match (files, tests) {
        (0, 0) => return String::new(),
        (0, _) => tests_said,
        (_, 0) => files_said,
        _ => format!("{files_said} and {tests_said}"),
    };
    let verb = if files + tests == 1 { "runs" } else { "run" };
    format!(", and {what} that already passed {verb} anyway, as a check")
}

/// \[C-34\] The clause a plan's line ends with when an audit runs `n` of what already passed,
/// beside those reused: `, and 1 more that already passed runs anyway, as a check`; nothing for 0.
fn checked_too(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => ", and 1 more that already passed runs anyway, as a check".into(),
        n => format!(
            ", and {} more that already passed run anyway, as a check",
            words::thousands(n as u64)
        ),
    }
}

/// \[C-34\] What a plan's line says after `all <N> run; ` when nothing is reused and an audit
/// runs `n` that already passed: `1 that already passed on the files it read runs anyway, as a
/// check`.
fn checked_only(n: usize) -> String {
    if n == 1 {
        "1 that already passed on the files it read runs anyway, as a check".into()
    } else {
        format!(
            "{} that already passed on the files they read run anyway, as a check",
            words::thousands(n as u64)
        )
    }
}

/// \[C-39\] One test, or `2,140 tests`.
fn count_tests(n: u64) -> String {
    match n {
        1 => "1 test".into(),
        n => format!("{} tests", words::thousands(n)),
    }
}

/// \[C-34\] Why every test file runs while a check's reuse is suspended, and how a person turns it
/// on again.
pub fn suspended(check: &hushrun_core::CheckName, reuse: &store::ReuseState) -> String {
    let since = match (&reuse.suspended_by, &reuse.suspended_at) {
        (Some(by), Some(at)) => format!(" by {by} on {at}"),
        _ => String::new(),
    };
    let which = reuse
        .unit
        .as_deref()
        .map_or_else(|| "a test file".to_string(), str::to_string);
    format!(
        "reuse of its test files is suspended{since}, since {which} failed twice though it had passed on the same files it read; a person turns it on again with `hushrun tests resume {check}`"
    )
}

/// The one way a unit's key is computed here (C-31), for a tree and its four sets.
struct Keyer<'a> {
    tree: &'a Tree,
    sets: &'a units::Sets,
    base: &'a KeyBase,
    rest: Digest,
    shape: Digest,
    /// \[ADR 0095, 0096\] What the adapter's keys all hold of what isn't a file of the scope
    /// ([`adapter::Adapter::keys`]).
    keys: adapter::KeysOutside,
}

impl<'a> Keyer<'a> {
    fn new(
        tree: &'a Tree,
        sets: &'a units::Sets,
        base: &'a KeyBase,
        keys: adapter::KeysOutside,
    ) -> Keyer<'a> {
        let rest = tree.digest(sets.files(Set::Rest));
        let shape = units::shape(sets.files(Set::Sources));
        Keyer {
            tree,
            sets,
            base,
            rest,
            shape,
            keys,
        }
    }

    /// A test file's key, from the files it read and what it holds of what isn't a file of the
    /// scope (`outside`): \[ADR 0095\] what it read of the environment (`env`, Cargo's and
    /// \[ADR 0096\] Go's) and \[ADR 0096\] what its build scripts gave it (`scripts`, Cargo's).
    /// For an adapter whose keys hold one of them, a list without it keys nothing: a key without
    /// it is a key of hushrun before it, which no run of this one records, and whose passes stand
    /// on another build or environment.
    fn key(
        &self,
        unit: &str,
        reads: &BTreeSet<String>,
        outside: &units::Outside,
    ) -> Option<Digest> {
        if !self.keys.held_by(outside) {
            return None;
        }
        let keyed = self.sets.keyed(reads.iter().map(String::as_str));
        units::unit_key(
            self.base,
            unit,
            &self.tree.digest(keyed),
            &self.rest,
            &self.shape,
            outside,
        )
        .ok()
    }

    /// \[C-39\] A test's key, its id `test` in `unit`, from the files it read (`reads: file`: its
    /// test file's), and \[ADR 0096\] what its test file's key holds of what isn't a file of the
    /// scope (`outside`), on the same terms as [`Keyer::key`].
    fn test_key(
        &self,
        unit: &str,
        test: &str,
        reads: &BTreeSet<String>,
        outside: &units::Outside,
    ) -> Option<Digest> {
        if !self.keys.held_by(outside) {
            return None;
        }
        let keyed = self.sets.keyed(reads.iter().map(String::as_str));
        units::test_key(
            self.base,
            unit,
            test,
            &self.tree.digest(keyed),
            &self.rest,
            &self.shape,
            outside,
        )
        .ok()
    }
}

/// The rest set's files, each with its kind and content hash as a manifest writes them.
fn rest_of(sets: &units::Sets, tree: &Tree) -> BTreeMap<String, String> {
    sets.files(Set::Rest)
        .filter_map(|path| {
            let (kind, hash) = tree.entry(path)?;
            Some((path.to_string(), format!("{kind} {hash}")))
        })
        .collect()
}

/// \[ADR 0072\] Where a run's map goes: the repository's store, the check's id in it, and what the
/// store says of the check.
#[derive(Debug)]
struct StoreAt {
    path: PathBuf,
    check_id: Digest,
    base: KeyBase,
    adapter: &'static str,
    hints: Hints,
    /// \[ADR 0095, 0096\] What its adapter's keys all hold of what isn't a file of the scope.
    keys: adapter::KeysOutside,
}

/// \[C-39, C-40\] What a run reuses one by one, what a test is taken to have read, and what the
/// adapter's files say of what tests read beyond each test.
struct Modes<'a> {
    unit: Unit,
    reads: Reads,
    watches: &'a facts::Watches,
    /// Why the adapter watched no test, as it said.
    unwatched: Option<String>,
    /// \[C-41\] The hints the adapter read, with the tests they hold: what `observe` would have
    /// keyed them by.
    shared: &'a Shared,
    /// \[C-37\] What the run's adapters said of why no pass of it is kept.
    words: RunWords,
    /// \[C-39\] The adapter's word for its test files, for the run's lines.
    noun: &'static str,
}

fn decide(
    end: &Finish<'_>,
    tests: &Tests,
    mode: &Modes<'_>,
    read: Read,
    map: &store::Map,
    at: StoreAt,
    how: How<'_>,
) -> Observed {
    let Read {
        seen,
        failures_by_unit,
        sets,
        planned,
        executables,
        own,
        dirs,
        unit_files,
        refused,
        edges,
        received,
        left_out: _,
        stale_build: _,
        not_kept: _,
        test_lists,
        notes: adapter_notes,
        trusted,
        spent: _,
    } = read;
    let mut seen = seen;
    // \[C-39, C-10\] A test file reused whole whose adapter told none of its tests (it left the
    // file out before any test was named): its tests as this machine's store, else a hint, knows
    // them, each left out, so that `units.tests` counts them as reused. Known nowhere, no count
    // of tests is sent, rather than one that leaves them out.
    let mut tests_unknown = false;
    if mode.unit == Unit::Test {
        for (unit, s) in &mut seen {
            if !s.facts.deselected || s.tests.as_ref().is_some_and(|t| !t.is_empty()) {
                continue;
            }
            // \[ADR 0162\] What its adapter listed before COMMAND first: it names what the test
            // file holds now, though this machine never ran it, and tells one with no tests.
            let listed = match &how {
                How::Plan(plan) => plan.listed.get(unit),
                How::Observe | How::Quiet => None,
            };
            let known: BTreeSet<String> = match (listed, map.units.get(unit)) {
                (Some(listed), _) => listed.clone(),
                (None, Some(mapped)) if !mapped.tests.is_empty() => {
                    mapped.tests.keys().cloned().collect()
                }
                (None, _) => mode
                    .shared
                    .test_ids(unit)
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
            };
            if known.is_empty() {
                tests_unknown |= listed.is_none()
                    && matches!(&how, How::Plan(plan) if plan.reuse.contains(unit));
                continue;
            }
            let left_out = facts::MergedTest {
                deselected: true,
                ..facts::MergedTest::default()
            };
            s.tests = Some(known.into_iter().map(|id| (id, left_out.clone())).collect());
        }
    }
    let sets = &sets;
    let tree = end.tree;
    let keyer = Keyer::new(tree, sets, &end.base, at.keys);
    let keeps_outside = at.keys == adapter::KeysOutside::Build;
    // \[ADR 0096\] Go's rows keep the names of the variables its tests read.
    let keeps_names = at.keys == adapter::KeysOutside::Getenv;
    let sources: BTreeSet<String> = sets.files(Set::Sources).map(str::to_string).collect();
    // \[C-38\] Where this run's hint goes: none for Cargo, whose keys need none, nor from a system
    // that shares none.
    let share = (at.hints != Hints::None && hushrun_core::hints::Os::this().is_some()).then(|| {
        shared::Place::new(
            &at.check_id,
            &shared::sources(at.hints, sets, tree, &tests.ignore),
        )
    });
    let received = match &how {
        How::Plan(plan) => plan.received.clone(),
        How::Observe | How::Quiet => received,
    };
    let mut out = Observed {
        noun: mode.noun,
        store: Some(at),
        reads: mode.reads,
        edges,
        cwd: end.cwd.to_path_buf(),
        executables,
        unit_files: unit_files.unwrap_or_default(),
        received,
        share,
        ..Observed::default()
    };
    if let (How::Plan(plan), Some(why)) = (&how, &refused)
        && !plan.reuse.is_empty()
    {
        out.lines.push(format!(
            "{}: no test file was reused: {why}",
            end.base.check
        ));
    }
    let check = &end.base.check;
    // \[C-152\] What the adapter couldn't do, once: a plan said it before COMMAND.
    if !matches!(how, How::Plan(_)) {
        for note in &adapter_notes {
            out.lines.push(format!("{check}: {note}"));
        }
    }
    // \[C-39\] Tests one by one: with `unit: test`, for the test files whose adapter told their
    // tests, up to the limit; past it, this run reuses by test file, and `observe` says so.
    let reported: usize = seen
        .values()
        .filter_map(|s| s.tests.as_ref())
        .map(BTreeMap::len)
        .sum();
    let unit_mode = mode.unit;
    // Decided once: a run whose plan listed tests to leave out counts by test whatever it
    // reported, since its adapter left them out and its test files didn't run whole; else past
    // the limit, by test file (RFC 0004 principle 2: reuse never chains).
    let listed_any = matches!(&how, How::Plan(plan) if !plan.tests.listed().is_empty());
    let by_test = listed_any || (unit_mode == Unit::Test && reported <= MOST_TESTS);
    out.by_test = by_test;
    if by_test
        && mode.reads == Reads::Test
        && reported > 0
        && let Some(why) = &mode.unwatched
    {
        out.lines.push(format!(
            "{check}: each test is taken to have read what its test file read: {why}"
        ));
    }
    if unit_mode == Unit::Test && !by_test && matches!(how, How::Observe) {
        out.lines.push(format!(
            "{check}: its tests are reused by test file in this run: it has {} tests, more than the {} this version reuses one by one",
            words::thousands(reported as u64),
            words::thousands(MOST_TESTS as u64)
        ));
    }
    // What the plan would have done, in `observe`: from what was recorded before this run, a unit
    // the plan would have keyed (by the lists \[C-38\] gives, or for Cargo this build's) that the
    // one rule would reuse, unless `tests.always` names it. One batch, in pages. \[C-39\] Then the
    // tests of each test file it wouldn't have reused whole, by the same rule.
    let mut would: BTreeMap<String, (Digest, Found)> = BTreeMap::new();
    let mut would_tests: BTreeMap<String, TestPassed> = BTreeMap::new();
    if matches!(how, How::Observe) {
        let known: Known = planned
            .iter()
            .filter(|(unit, _)| seen.contains_key(*unit))
            .map(|(unit, lists)| (unit.clone(), Some(lists.clone())))
            .collect();
        let keyed = keyed(&keyer, &known, tests);
        if let Ok(lookup) = shared::lookup(end.store, all_keys(&keyed), end.counts) {
            for (unit, lists) in &keyed {
                if !whole_reusable(map, unit) {
                    continue;
                }
                let keys: Vec<Option<Digest>> = lists.iter().map(|(key, _)| *key).collect();
                if let Choice::Passed(_, key) = shared::choose(&keys, &lookup.found)
                    && let Some(found) = lookup.found.get(&key)
                {
                    would.insert(unit.clone(), (key, found.clone()));
                }
            }
        }
        if by_test {
            let asked = keyed
                .iter()
                .filter(|(unit, _)| !would.contains_key(*unit))
                .filter_map(|(unit, lists)| Some((unit, lists, seen.get(unit)?.tests.as_ref()?)))
                .flat_map(|(unit, lists, told)| {
                    let file_lists: Vec<List> =
                        lists.iter().map(|(_, list)| list.clone()).collect();
                    let before = map.units.get(unit);
                    let mapped = test_lists.get(unit.as_str());
                    told.keys()
                        .map(|id| {
                            // \[C-146\] One its adapter maps: as a plan keys it.
                            if let Some(mapped) = mapped {
                                let lists = mapped_lists(mapped.get(id), &file_lists);
                                return (unit.clone(), id.clone(), lists);
                            }
                            let row = before.and_then(|m| m.tests.get(id));
                            let seen = mode.shared.test_seen(unit, id);
                            let lists =
                                shared::test_lists(mode.reads, &file_lists, row, &seen, tree);
                            (unit.clone(), id.clone(), lists)
                        })
                        .collect::<Vec<_>>()
                });
            would_tests =
                tests_that_passed(&keyer, asked, end.store, end.counts).unwrap_or_default();
        }
    }
    let mut counts = Counts::default();
    let mut file_keys: BTreeSet<Digest> = BTreeSet::new();
    let mut test_counts = TestCounts::default();
    let mut told_tests = false;
    // \[C-163\] What the audit ran: test files run whole, and tests, each as it ran.
    let (mut audited_files, mut audited_tests) = (0u64, 0u64);
    let mut saved_ms = 0u64;
    let mut not_observed: BTreeMap<String, u64> = BTreeMap::new();
    // \[C-39\] The tests that always run as not followed: every test of a test file with what
    // wasn't followed outside every test's window, and each test with something inside its own.
    let mut tests_not_followed: usize = 0;
    for (unit, seen) in &seen {
        counts.total += 1;
        let mut facts = seen.facts.clone();
        let outside = match own.get(unit) {
            Some(files) => files.iter().find(|f| !tree.contains(f)).cloned(),
            None => (!tree.contains(unit)).then(|| unit.clone()),
        };
        if let Some(file) = outside {
            facts.not_followed.insert(units::NotFollowed {
                why: "outside-scope".into(),
                detail: file,
            });
        }
        let planned = match &how {
            How::Plan(plan) => plan.reuse.contains(unit),
            _ => false,
        };
        let run = RunFacts {
            command_passed: end.command_passed,
            failures_by_unit,
            planned,
        };
        // \[C-39\] Each test's state, by the one function, from its own facts and what wasn't
        // followed outside every test's window of its file.
        let listed_tests = |id: &str| match &how {
            How::Plan(plan) => plan.tests.lists(unit, id),
            _ => false,
        };
        let decisions: Option<BTreeMap<String, (Decision, Facts)>> = by_test
            .then_some(seen.tests.as_ref())
            .flatten()
            .map(|told| {
                tests_decided(told, &facts, |id| RunFacts {
                    planned: planned || listed_tests(id),
                    ..run
                })
            });
        let test_states: Option<BTreeMap<String, (State, Facts)>> = decisions.as_ref().map(|d| {
            d.iter()
                .map(|(id, (decision, facts))| (id.clone(), (decision.state, facts.clone())))
                .collect()
        });
        // The test file's own state: decided as before from its facts, with what wasn't followed
        // inside any of its tests, and not whole when some of its tests were reused one by one.
        // What wasn't followed inside a test is its test file's too, whether or not its tests
        // are decided one by one in this run: past the limit, they go by test file, and a test
        // that started a process still keeps its file from a pass of its own (C-34).
        let mut whole = facts.clone();
        for test in seen.tests.iter().flat_map(BTreeMap::values) {
            whole.not_followed.extend(test.not_followed.iter().cloned());
            // \[C-32\] A test file one of whose tests was skipped: in a run that failed, no pass.
            whole.skipped |= test.skipped && !test.deselected;
        }
        if let Some(states) = &test_states {
            told_tests = true;
            whole.tests_reused = states
                .iter()
                .any(|(id, (state, _))| *state == State::Reused && listed_tests(id));
        }
        let decision = units::decided(&whole, &run);
        let state = decision.state;
        let tests_ran = test_states
            .as_ref()
            .is_some_and(|states| states.values().any(|(s, _)| s.ran()));
        let ran = state.ran() || tests_ran;
        let reused_whole = state == State::Reused
            || (!ran
                && test_states
                    .as_ref()
                    .is_some_and(|states| states.values().any(|(s, _)| *s == State::Reused)));
        if ran {
            counts.ran += 1;
        }
        if whole.tests_reused && ran && whole.complete {
            out.partly.insert(unit.clone());
        }
        if reused_whole {
            counts.reused += 1;
        }
        if state == State::NotObserved {
            for why in whole.not_followed.iter().map(|n| n.why.clone()) {
                *not_observed.entry(why).or_default() += 1;
            }
        }
        if let Some(states) = &test_states {
            tests_not_followed += if state == State::NotObserved && !facts.not_followed.is_empty() {
                states.len()
            } else {
                states
                    .values()
                    .filter(|(test, _)| *test == State::NotObserved)
                    .count()
            };
        }
        if let Some(states) = &test_states {
            for (test, _) in states.values() {
                test_counts.total += 1;
                test_counts.ran += u64::from(test.ran());
                test_counts.reused += u64::from(*test == State::Reused);
            }
        }
        if let How::Plan(plan) = &how {
            let whole = plan.audited.contains(unit);
            audited_files += u64::from(whole && ran);
            audited_tests += test_states
                .iter()
                .flatten()
                .filter(|(id, (test, _))| {
                    test.ran()
                        && (whole || plan.tests.audited.contains(&units::test_name(unit, id)))
                })
                .count() as u64;
        }
        match &how {
            How::Observe => {
                if let Some((key, found)) = would.get(unit) {
                    saved_ms = saved_ms.saturating_add(found.duration_ms);
                    out.would_reuse.insert(unit.clone());
                    if state == State::Failed {
                        out.disagreements.push((unit.clone(), *key));
                    }
                }
                for (id, (test, _)) in test_states.iter().flatten() {
                    let name = units::test_name(unit, id);
                    if let Some(passed) = would_tests.get(&name) {
                        saved_ms = saved_ms.saturating_add(passed.found.duration_ms);
                        out.would_reuse_tests.insert(name.clone());
                        if *test == State::Failed {
                            out.disagreements.push((name, passed.key));
                        }
                    }
                }
            }
            How::Plan(plan) => {
                if state == State::Reused {
                    if let Some(found) = plan.passed.get(unit) {
                        saved_ms = saved_ms.saturating_add(found.duration_ms);
                    }
                    // \[C-38\] Reused on a list another machine saw: this machine keeps it, as
                    // `shared` with that machine's system, until it runs here. Reused on what its
                    // build is made of alone (Go with no entry here): what this run's hint says
                    // of it, which no row holds.
                    match plan.chosen.get(unit).map(|list| (list, list.from)) {
                        Some((list, shared::From::Hint(os))) => {
                            out.mapped.insert(
                                unit.clone(),
                                shared_row(list, os, sets, tree, keeps_names),
                            );
                        }
                        Some((list, shared::From::Build)) => {
                            let seen = hushrun_core::hints::Unit {
                                reads: sets
                                    .keyed(list.files.iter().map(String::as_str))
                                    .into_iter()
                                    .map(str::to_string)
                                    .collect(),
                                dirs: BTreeSet::new(),
                            };
                            out.built.insert(unit.clone(), seen);
                        }
                        _ => {}
                    }
                }
                // \[C-34\] Audited, or listed and run all the same: it had a pass that counted on
                // what the map said it read, and failed. A second run tells a flaky test file from
                // a recorded pass that was wrong for these files.
                if state == State::Failed
                    && plan.passed.contains_key(unit)
                    && let Some(key) = plan.keys.get(unit)
                {
                    out.again.insert(unit.clone(), *key);
                }
                // \[C-39\] The same for a test, by its name.
                for (id, (test, _)) in test_states.iter().flatten() {
                    let name = units::test_name(unit, id);
                    // \[C-34\] A test left out of a test file the audit split: what it took when
                    // its file last told it, from the store's row.
                    if *test == State::Reused
                        && plan.tests.whole.contains_key(&name)
                        && let Some(row) = map.units.get(unit).and_then(|m| m.tests.get(id))
                    {
                        saved_ms = saved_ms.saturating_add(row.duration_ms);
                    }
                    let Some(passed) = plan.tests.passed.get(&name) else {
                        continue;
                    };
                    if *test == State::Reused {
                        saved_ms = saved_ms.saturating_add(passed.found.duration_ms);
                    }
                    if *test == State::Failed {
                        out.again.insert(name.clone(), passed.key);
                        out.again_tests.insert(name, (unit.clone(), id.clone()));
                    }
                }
            }
            How::Quiet => {}
        }
        // \[C-39\] A test file some of whose tests were reused read, for this run's keys, what it
        // read now and what it read when it last ran here: its reused tests didn't run, and what
        // only they opened is still theirs. A larger list only makes keys finer.
        let mut reads = seen.reads.clone();
        if whole.tests_reused
            && let Some(before) = map.units.get(unit)
        {
            reads.extend(before.reads.keys().cloned());
        }
        let key = decision
            .recorded()
            .and_then(|_| keyer.key(unit, &reads, &seen.outside));
        if let Some(key) = key {
            file_keys.insert(key);
        }
        // \[C-160\] Its level is decided once its tests' results are: `file` unless a test of it
        // records a fail of its own.
        let file_record = match (decision.recorded(), key) {
            (Some(passed), Some(key)) => {
                out.records
                    .push(UnitRecord::new(key, passed, seen.duration_ms));
                out.recorded.insert(unit.clone(), key);
                Some(out.records.len() - 1)
            }
            _ => None,
        };
        let mut a_test_failed = false;
        // \[C-40\] Each test's list, by the one function: its test file's with `reads: file`.
        let no_dirs = BTreeSet::new();
        let unit_watch = mode.watches.units.get(unit);
        let file_watch = units::FileWatch {
            unit,
            file: &reads,
            file_dirs: dirs.get(unit).unwrap_or(&no_dirs),
            imports: &mode.watches.imports,
            reexports: &mode.watches.reexports,
            opens: &mode.watches.opens,
            loaded: unit_watch
                .and_then(|w| w.loaded.as_ref())
                .map(|(ran, opened)| (ran, opened)),
            every: unit_watch.map_or(&no_dirs, |w| &w.every),
            shared: unit_watch.map_or(&[], |w| w.shared.as_slice()),
        };
        let test_list = |id: &str| {
            let told = seen.tests.as_ref().and_then(|t| t.get(id));
            units::test_list(
                mode.reads,
                &file_watch,
                &units::TestWatch {
                    id,
                    ran: told.and_then(|t| t.ran.as_ref()),
                    opened: told.and_then(|t| t.opened.as_ref()),
                    dirs: told.and_then(|t| t.dirs.as_ref()),
                },
            )
        };
        // What a test's key holds: its own list, with every file now below a directory it
        // listed, or its test file's. \[C-146\] One its adapter maps: the files the map gives.
        let mapped = test_lists.get(unit.as_str());
        let mapped_files =
            |id: &str| -> Option<BTreeSet<String>> { mapped?.get(id)?.as_ref().ok().cloned() };
        let test_files = |list: &units::TestList| {
            if list.own {
                let mut files = list.files.clone();
                files.extend(shared::under(tree, &list.dirs));
                files
            } else {
                reads.clone()
            }
        };
        // \[C-39\] Two tiers: a test file that passed whole records its own pass, and nothing more
        // with `reads: file`, \[C-40\] and each test's with `reads: test`; one that didn't run
        // whole, or didn't pass whole, records each test that ran under the test's own key.
        // \[C-146\] A test file whose adapter maps its tests records each test's own pass too: a
        // later change outside what it reads leaves it reusable.
        if state != State::Passed || mode.reads == Reads::Test || mapped.is_some() {
            for (id, (test, test_facts)) in decisions.iter().flatten() {
                // \[C-39\] One its adapter never leaves out records no pass of its own: no plan
                // finds one to list it by, and it runs, as it would. A fail still counts.
                let Some(passed) = test.recorded() else {
                    continue;
                };
                let files = mapped_files(id).unwrap_or_else(|| test_files(&test_list(id)));
                let Some(key) = keyer.test_key(unit, id, &files, &seen.outside) else {
                    continue;
                };
                let told = seen.tests.as_ref().and_then(|told| told.get(id));
                let duration_ms = told.map_or(0, |t| t.duration_ms);
                // \[C-160\] A test is the smallest unit, but one its adapter never leaves out:
                // it records no pass of its own, so its test file speaks for it.
                let own = !test_facts.never_left_out;
                a_test_failed |= own && !passed;
                out.records.push(UnitRecord {
                    level: own.then_some(store::Level::Test),
                    retried: own && told.is_some_and(|t| t.retried),
                    ..UnitRecord::new(key, passed, duration_ms)
                });
                out.recorded.insert(units::test_name(unit, id), key);
            }
        }
        if let Some(at) = file_record
            && !a_test_failed
        {
            let record = &mut out.records[at];
            record.level = Some(store::Level::File);
            // \[C-162\] A test file is retried when a test of it that records nothing of its own
            // was: what its adapter told of its tests, in a run that doesn't record them.
            record.retried = seen
                .tests
                .iter()
                .flat_map(BTreeMap::values)
                .any(|t| t.retried);
        }
        // \[C-37\] A test file the run decided `not run` keeps its row too, with why, as a run that
        // recorded nothing else would: `hushrun why` says what the run decided, not that it never
        // ran here. One that didn't run whole (left out by something else, unfinished, tests
        // reused one by one) read less than all it reads, so a row it had stays as it was.
        let kept_row = state == State::NotRun
            && match decision.not_kept {
                Some(
                    units::NotKept::LeftOut
                    | units::NotKept::Unfinished
                    | units::NotKept::TestsReused,
                ) => !map.units.contains_key(unit),
                _ => true,
            };
        if ran || kept_row {
            // \[C-39\] Its tests as they ran, and a test reused as the row it stands on.
            let before = map.units.get(unit);
            let tests_rows = decisions
                .iter()
                .flatten()
                .filter_map(|(id, (decision, _))| {
                    let test = &decision.state;
                    if *test == State::Reused {
                        if let Some(row) = before.and_then(|b| b.tests.get(id)) {
                            return Some((id.clone(), row.clone()));
                        }
                        // \[C-41\] Reused on what another machine saw: the row it stands on is
                        // that machine's pass, with the list whose key hit when it was its own.
                        let How::Plan(plan) = &how else { return None };
                        let passed = plan.tests.passed.get(&units::test_name(unit, id))?;
                        let list = passed.list.own.then(|| store::TestListRow {
                            reads: entries(sets, tree, &passed.list.list.reads),
                            dirs: passed.list.list.dirs.clone(),
                        });
                        return Some((
                            id.clone(),
                            store::TestRow {
                                state: State::Passed,
                                duration_ms: passed.found.duration_ms,
                                not_followed: BTreeSet::new(),
                                not_kept: None,
                                list,
                                trusted: None,
                            },
                        ));
                    }
                    let told = seen.tests.as_ref()?.get(id)?;
                    // \[C-40\] With `reads: test`, its own list, which the next plan keys it by.
                    // \[C-146\] One its adapter maps: the map's, which `hushrun why` reads.
                    let list = match mapped_files(id) {
                        Some(files) => Some(store::TestListRow {
                            reads: entries(sets, tree, &files),
                            dirs: BTreeSet::new(),
                        }),
                        None => {
                            let list = test_list(id);
                            list.own.then(|| store::TestListRow {
                                reads: entries(sets, tree, &list.files),
                                dirs: list.dirs.clone(),
                            })
                        }
                    };
                    Some((
                        id.clone(),
                        store::TestRow {
                            state: *test,
                            duration_ms: told.duration_ms,
                            not_followed: told.not_followed.clone(),
                            // \[C-37\] Why it kept nothing, as the one function decided it.
                            not_kept: not_kept(
                                *decision,
                                true,
                                told.not_kept.as_deref(),
                                &mode.words,
                            ),
                            list,
                            trusted: trusted.get(unit.as_str()).and_then(|t| t.get(id)).cloned(),
                        },
                    ))
                })
                .collect();
            let file_why = file_not_kept(decision, &tests_rows, &mode.words);
            out.mapped.insert(
                unit.clone(),
                Mapped {
                    reads: sets
                        .keyed(reads.iter().map(String::as_str))
                        .into_iter()
                        .filter_map(|path| {
                            let (kind, hash) = tree.entry(path)?;
                            Some((path.to_string(), format!("{kind} {hash}")))
                        })
                        .collect(),
                    // What wasn't followed outside every test's window: what stops the test file,
                    // and each of its tests, from being keyed at all (C-34). With its tests not
                    // kept one by one, what wasn't followed inside them too: no row then says it.
                    not_followed: if test_states.is_some() {
                        facts.not_followed.clone()
                    } else {
                        whole.not_followed.clone()
                    },
                    dirs: dirs.get(unit).cloned().unwrap_or_default(),
                    // \[ADR 0095, 0096\] What its key held of what isn't a file of the scope,
                    // which `hushrun why` keys a Cargo binary by, and the variables a Go
                    // package's tests read, which the next plan keys by their values then.
                    outside: if keeps_outside {
                        seen.outside
                    } else {
                        units::Outside::default()
                    },
                    declared: if keeps_outside {
                        seen.declared.clone()
                    } else {
                        None
                    },
                    // What it read this time when it ran, else what its row said.
                    getenv: match (keeps_names, ran) {
                        (false, _) => None,
                        (true, true) => Some(seen.getenv.clone()),
                        (true, false) => map.units.get(unit).and_then(|b| b.getenv.clone()),
                    },
                    origin: Origin::SeenHere,
                    tests: tests_rows,
                    // \[C-37\] Why it kept no result of its own, as the one function decided it.
                    not_kept: file_why,
                    // \[ADR 0180\] How long it took, when it ran; else its row's.
                    duration_ms: if ran {
                        Some(seen.duration_ms)
                    } else {
                        map.units.get(unit).and_then(|b| b.duration_ms)
                    },
                },
            );
        } else if state == State::Reused
            && keeps_outside
            && let Some(before) = map.units.get(unit)
            && (before.outside != seen.outside || before.declared != seen.declared)
        {
            // \[ADR 0095, 0096\] A test binary reused on its build's key keeps its row, with what
            // that build read of the environment and its build scripts gave it, which the key
            // held: a row an older hushrun wrote without them gets them, so `hushrun why` keys it
            // as the run did.
            out.mapped.insert(
                unit.clone(),
                Mapped {
                    outside: seen.outside,
                    declared: seen.declared.clone(),
                    ..before.clone()
                },
            );
        }
        if let Some(states) = test_states {
            out.tests.insert(
                unit.clone(),
                states.into_iter().map(|(id, (s, _))| (id, s)).collect(),
            );
        }
        out.units.insert(unit.clone(), (state, key));
    }
    out.rest = rest_of(sets, tree);
    out.sources = sources;
    if told_tests && !tests_unknown {
        counts.tests = Some(test_counts.clone());
        counts.audited = audited_tests;
    } else {
        counts.audited = audited_files;
    }
    if matches!(how, How::Plan(_)) && (counts.reused > 0 || test_counts.reused > 0) {
        counts.saved_ms = saving(saved_ms, map.whole_ms);
    }
    // \[RFC 0004 §3.8\] In the order whatever a server cuts is a pass of: failures, then test
    // files' results, then tests' passes. The backend sends what its server takes.
    out.records = order_records(std::mem::take(&mut out.records), &file_keys);

    // What `observe` says (RFC 0003 §1.2, RFC 0004 §1.2), in the words people read: test files,
    // tests, the files they read.
    let reused = out.would_reuse.len() as u64;
    if counts.total > 0 && matches!(how, How::Observe) {
        let would_run = counts.total - reused;
        let saving = match saving(saved_ms, map.whole_ms) {
            Some(ms) if ms >= 1000 => format!(", saving about {}", words::took(ms)),
            _ => String::new(),
        };
        // \[C-39\] Tests that would have been reused: those of the test files reused whole, and
        // those reused one by one.
        let tests_reused: u64 = out
            .tests
            .iter()
            .map(|(unit, states)| {
                if out.would_reuse.contains(unit) {
                    states.len() as u64
                } else {
                    states
                        .keys()
                        .filter(|id| out.would_reuse_tests.contains(&units::test_name(unit, id)))
                        .count() as u64
                }
            })
            .sum();
        let mut line = if told_tests && tests_reused > 0 {
            let files_run = counts.total
                - out
                    .tests
                    .iter()
                    .filter(|(unit, states)| {
                        out.would_reuse.contains(*unit)
                            || (!states.is_empty()
                                && states.keys().all(|id| {
                                    out.would_reuse_tests.contains(&units::test_name(unit, id))
                                }))
                    })
                    .count() as u64;
            format!(
                "{check}: with `tests: reuse`, {} of {} would have run, in {} of {}; {} already passed on the files {}{saving}",
                words::thousands(test_counts.total - tests_reused),
                count_tests(test_counts.total),
                words::thousands(files_run),
                test_files_grouped(counts.total, mode.noun),
                words::thousands(tests_reused),
                if tests_reused == 1 {
                    "it read"
                } else {
                    "they read"
                },
            )
        } else if reused == 0 {
            let all = format!(
                "{check}: with `tests: reuse`, all {} would have run",
                test_files(counts.total, mode.noun)
            );
            let why = why_every(map, tree, sets, out.units.keys(), mode.noun, None);
            format!("{all}: {why}")
        } else {
            format!(
                "{check}: with `tests: reuse`, {would_run} of {} would have run; {reused} already passed on the files {}{saving}",
                test_files(counts.total, mode.noun),
                if reused == 1 { "it read" } else { "they read" },
            )
        };
        if !not_observed.is_empty() {
            // \[C-39\] Counted as the line counts: tests, where it counts tests: every test of a test
            // file not followed, whatever else kept each from a pass, and each test not followed in
            // the others.
            let n = if told_tests && tests_reused > 0 {
                tests_not_followed
            } else {
                out.units
                    .values()
                    .filter(|(s, _)| *s == State::NotObserved)
                    .count()
            };
            let whys: Vec<String> = not_observed.keys().map(|w| describe(w)).collect();
            line.push_str(&format!(
                "; hushrun couldn't follow all that {} read ({}), so {} always run",
                if n == 1 {
                    "1 of them".to_string()
                } else {
                    format!("{n} of them")
                },
                whys.join(", "),
                if n == 1 { "it would" } else { "they would" }
            ));
        }
        out.lines.push(line);
        for (unit, _) in &out.disagreements {
            out.lines.push(format!(
                "{check}: {unit} failed, though it passed before on the same files it read: with `tests: reuse` it would have been reused"
            ));
        }
    }
    out.counts = Some(counts);
    out
}

/// \[RFC 0004 §3.8\] `records` in the order a server that takes fewer keeps the first of: every
/// failure, then the passes of test files (`file_keys`), then the passes of tests. Cutting the end
/// only ever loses a pass, which costs its next run; a lost failure could let an older pass reuse.
fn order_records(records: Vec<UnitRecord>, file_keys: &BTreeSet<Digest>) -> Vec<UnitRecord> {
    let (fails, passes): (Vec<UnitRecord>, Vec<UnitRecord>) =
        records.into_iter().partition(|r| r.result != "pass");
    let (files, tests): (Vec<UnitRecord>, Vec<UnitRecord>) =
        passes.into_iter().partition(|r| file_keys.contains(&r.key));
    fails.into_iter().chain(files).chain(tests).collect()
}

/// Of `files`, those a key holds (units and sources), each with its kind and content hash now, as
/// a manifest writes them: what the store keeps of a list.
fn entries(sets: &units::Sets, tree: &Tree, files: &BTreeSet<String>) -> BTreeMap<String, String> {
    sets.keyed(files.iter().map(String::as_str))
        .into_iter()
        .filter_map(|path| {
            let (kind, hash) = tree.entry(path)?;
            Some((path.to_string(), format!("{kind} {hash}")))
        })
        .collect()
}

/// \[C-38\] The row a test file reused on another machine's list gets in this machine's store: the
/// files of the list its key holds, as they are now, which are as they were when it passed.
fn shared_row(
    list: &List,
    os: hushrun_core::hints::Os,
    sets: &units::Sets,
    tree: &Tree,
    keeps_names: bool,
) -> Mapped {
    Mapped {
        reads: sets
            .keyed(list.reads.iter().map(String::as_str))
            .into_iter()
            .filter_map(|path| {
                let (kind, hash) = tree.entry(path)?;
                Some((path.to_string(), format!("{kind} {hash}")))
            })
            .collect(),
        not_followed: BTreeSet::new(),
        dirs: list.dirs.clone(),
        // \[ADR 0096\] Only Go's lists come from hints, and its `env` is the variables' values
        // now, never kept. A hint names no variable, and the pass its list keyed by none stood on
        // a run that read none.
        outside: units::Outside::default(),
        declared: None,
        getenv: keeps_names.then(BTreeSet::new),
        origin: Origin::Shared(os),
        tests: BTreeMap::new(),
        not_kept: None,
        duration_ms: None,
    }
}

/// \[C-180, ADR 0180\] What a plan of the check whose map is `map` is predicted to save on the
/// files `tree` holds now: what each test file that ran here and whose files read are all as they
/// were (so it may be reused) took when it last ran here, added up, less the audit's share, and
/// never more than the longest a run of the check that reused nothing took here. A test file
/// `tests.always` names, or one not followed, can't be reused and saves nothing. `None` when one
/// that may be reused has no time kept here: then the saving can't be told.
pub fn predicted_saving(map: &store::Map, tree: &Tree, tests: &Tests) -> Option<u64> {
    let mut saving: u64 = 0;
    for (unit, mapped) in &map.units {
        if mapped.origin != Origin::SeenHere
            || !mapped.not_followed.is_empty()
            || tests.always_runs(unit)
        {
            continue;
        }
        let unchanged = mapped.reads.iter().all(|(path, entry)| {
            tree.entry(path)
                .is_some_and(|(kind, hash)| *entry == format!("{kind} {hash}"))
        });
        if unchanged {
            saving = saving.saturating_add(mapped.duration_ms?);
        }
    }
    let saving = saving - saving / 50;
    Some(map.whole_ms.map_or(saving, |whole| saving.min(whole)))
}

/// \[C-180\] What the check's last plan here cost beyond its build, as its map keeps it; or what
/// `HUSHRUN_PLAN_COST_MS` says a plan costs, in milliseconds, whatever was kept. Any other value of
/// it, or none, is no value.
pub fn plan_cost(map: &store::Map) -> Option<units::PlanCost> {
    match std::env::var("HUSHRUN_PLAN_COST_MS")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
    {
        Some(plan_ms) => Some(units::PlanCost {
            plan_ms,
            read_ms: 0,
        }),
        None => map.cost,
    }
}

/// \[C-180, ADR 0180\] Whether a plan pays here, for an adapter whose plan makes COMMAND's build
/// (Cargo's), by the one function that decides it ([`units::plan_mode`]), from the map and the
/// files now; every other adapter plans. The planner and `hushrun why` both ask it.
pub fn reuse_pays(
    map: &store::Map,
    tree: &Tree,
    tests: &Tests,
    keys: adapter::KeysOutside,
) -> units::PlanMode {
    if keys != adapter::KeysOutside::Build {
        return units::PlanMode::Plan;
    }
    units::plan_mode(predicted_saving(map, tree, tests), plan_cost(map))
}

/// A word an adapter wrote for what it couldn't follow, for people.
fn describe(why: &str) -> String {
    match why {
        "subprocess" => "a process it started".into(),
        "fork" => "a fork".into(),
        "native" => "native code".into(),
        "no-dep-info" | "target-without-dep-info" => "a build without dep-info".into(),
        "unreadable-dep-info" => "a dep-info file it couldn't read".into(),
        "unreadable-build-output" => "a build script's output it couldn't read".into(),
        "unreadable-generated-file" => "a file a build script made that it couldn't read".into(),
        "python-files" => "pytest's python_files".into(),
        "unittest-pattern" => "unittest's discovery pattern".into(),
        "adapter-error" => "an error of hushrun's adapter".into(),
        "outside-scope" => "a file outside the check's scope".into(),
        "test-main" => "a TestMain".into(),
        "go-list" => "what go list couldn't load".into(),
        "test-log" => "a test log Go didn't write whole".into(),
        "virtual" => "a module a Vite plugin made".into(),
        "worker" => "a worker thread".into(),
        "unseen" => "what hushrun's setup file didn't see".into(),
        "pool" | "isolate" => "test files that share a worker".into(),
        "plugin" => "a Vite plugin hushrun doesn't know".into(),
        "global-setup" => "a globalSetup".into(),
        "environment" | "runner" => "an environment or runner of the repository's".into(),
        "browser" | "typecheck" | "css" => "what Vitest does outside its workers".into(),
        other => other.to_string(),
    }
}

/// \[C-32\] Why none of a check's units is reused when its last run here executed no test.
const RAN_NOTHING_LAST_TIME: &str =
    "its last run here executed none of them, so none kept a pass on the files it read";

/// Why every test file would have run though some ran here before: the first file of the rest set
/// that changed since the map was written, or a source that is new or gone (RFC 0003 §1.2).
/// \[C-33, C-34\] Why every one of `units` runs, or would, when none is reused: the one reason
/// the plan's line, `observe`'s and `hushrun ready` give, from what decides the plan, in this
/// order of truth. A file of the rest set changed, or a source is new or gone ([`why_all`]); a file
/// every one of them read the last time changed or is gone; none was followed the last time (and
/// why, from their rows); none kept a pass the last time (and why, from their rows); else none had
/// passed here yet on the files it read. `noun` is the adapter's word for them. `said` is what an
/// adapter said of the whole of the last run, such as a runner that executed nothing (tasks up
/// to date): it comes after what changed and before what the rows say. Units an adapter never
/// leaves out have no key, so a plan counts them as running already.
#[allow(clippy::too_many_arguments)]
fn why_every<'a>(
    map: &store::Map,
    tree: &Tree,
    sets: &units::Sets,
    units: impl Iterator<Item = &'a String> + Clone,
    noun: &str,
    said: Option<&str>,
) -> String {
    if let Some(why) = why_all(map, sets, tree) {
        return why;
    }
    let changed = why_every_read(map, tree, units.clone(), noun);
    if let Some(why) = changed {
        return why;
    }
    if let Some(said) = said.filter(|s| !s.is_empty()) {
        return said.to_string();
    }
    let none_yet = "none had passed here yet on the files it read".to_string();
    let rows: Option<Vec<&Mapped>> = units.clone().map(|unit| map.units.get(unit)).collect();
    let Some(rows) = rows.filter(|rows| !rows.is_empty()) else {
        return none_yet;
    };
    // None of them followed the last time: what wasn't, as their rows say.
    if rows.iter().all(|row| !row.not_followed.is_empty()) {
        let whys: BTreeSet<String> = rows
            .iter()
            .flat_map(|row| row.not_followed.iter().map(|n| describe(&n.why)))
            .collect();
        return format!(
            "hushrun couldn't follow all that any of them read the last time ({}), so they always run",
            whys.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    // None of them kept a pass the last time: why, as their rows say.
    if rows.iter().all(|row| row.not_kept.is_some()) {
        let why = rows
            .iter()
            .find_map(|row| row.not_kept.as_deref())
            .unwrap_or_default();
        return format!("none kept a pass the last time they ran here: {why}");
    }
    none_yet
}

/// \[C-34\] A file every one of `units` read the last time, as it was then, now changed or gone.
fn why_every_read<'a>(
    map: &store::Map,
    tree: &Tree,
    units: impl Iterator<Item = &'a String>,
    noun: &str,
) -> Option<String> {
    let rows: Vec<&Mapped> = units
        .map(|unit| map.units.get(unit))
        .collect::<Option<_>>()?;
    let (first, others) = rows.split_first()?;
    for (path, then) in &first.reads {
        if !others.iter().all(|row| row.reads.get(path) == Some(then)) {
            continue;
        }
        match tree.entry(path) {
            None => return Some(format!("{path} is gone, and every {noun} read it")),
            Some((kind, hash)) if format!("{kind} {hash}") != *then => {
                return Some(format!("{path} changed, and every {noun} reads it"));
            }
            Some(_) => {}
        }
    }
    None
}

fn why_all(map: &store::Map, sets: &units::Sets, tree: &Tree) -> Option<String> {
    if !map.reported() {
        return None;
    }
    every_changed(map, sets, tree).map(|(_, why, _)| why)
}

/// \[C-34, C-37\] What changed for every test file since the map was written, the one function
/// the plan's line, `observe`'s, `hushrun ready` and `hushrun why` ask: a file of the rest set that
/// changed, is new there or left it, then a source new or no longer one. Each with its path, what
/// people read and `why`'s reason word. A file on disk is never gone: one that left a set says
/// what it is now.
pub(crate) fn every_changed(
    map: &store::Map,
    sets: &units::Sets,
    tree: &Tree,
) -> Option<(String, String, &'static str)> {
    let rest = rest_of(sets, tree);
    let sources: BTreeSet<&str> = sets.files(Set::Sources).collect();
    // What a file that left the set it was in is now, as `sets` put it; `None` when it isn't on
    // disk.
    let now = |path: &str| -> Option<&'static str> {
        if !tree.contains(path) {
            return None;
        }
        Some(match sets.of(path) {
            Some(Set::Units) => "is now a test file",
            Some(Set::Sources) => "is now a source",
            Some(Set::Ignored) => "is now in `tests.ignore`",
            Some(Set::Rest) | None => "is no longer a source",
        })
    };
    let said = |path: &str, why: String, reason: &'static str| (path.to_string(), why, reason);
    rest.iter()
        .find(|(path, entry)| map.rest.get(*path).is_some_and(|before| before != *entry))
        .map(|(path, _)| {
            said(
                path,
                format!("{path} changed, and any test may read it"),
                "rest-changed",
            )
        })
        .or_else(|| {
            rest.keys()
                .find(|path| !map.rest.contains_key(*path))
                .map(|path| {
                    if map.sources.contains(path) {
                        said(
                            path,
                            format!("{path} is no longer a source, and any test may read it"),
                            "shape",
                        )
                    } else {
                        said(
                            path,
                            format!("{path} is new, and any test may read it"),
                            "rest-changed",
                        )
                    }
                })
        })
        .or_else(|| {
            map.rest
                .keys()
                .find(|path| !rest.contains_key(*path))
                .map(|path| match now(path) {
                    Some(now) => said(
                        path,
                        format!("{path} {now}, which can change what tests load"),
                        "shape",
                    ),
                    None => said(
                        path,
                        format!("{path} is gone, and any test may have read it"),
                        "rest-changed",
                    ),
                })
        })
        .or_else(|| {
            sources
                .iter()
                .find(|path| !map.sources.contains(**path))
                .map(|path| {
                    said(
                        path,
                        format!("{path} is new, which can change what tests load"),
                        "shape",
                    )
                })
        })
        .or_else(|| {
            map.sources
                .iter()
                .find(|path| !sources.contains(path.as_str()))
                .map(|path| {
                    let now = now(path).unwrap_or("is gone");
                    said(
                        path,
                        format!("{path} {now}, which can change what tests load"),
                        "shape",
                    )
                })
        })
}

/// \[C-36\] Makes this machine's store for `repository` from the one an older hushrun keeps beside
/// it, when there is none of this schema ([`db::upgrade`]): the line a run says once in CI
/// (`in_ci`), where a cache step that names the older file restores one no run updates.
pub fn upgrade_store(
    check: &hushrun_core::CheckName,
    repository: Option<&str>,
    in_ci: bool,
) -> Option<String> {
    let cache = crate::context::cache_dir()?;
    let old = db::upgrade(&db::path(&cache, repository))?;
    in_ci.then(|| upgraded(check, &old))
}

/// \[C-36\] What a run in CI says once when it made this machine's store from `old`.
fn upgraded(check: &hushrun_core::CheckName, old: &str) -> String {
    format!(
        "{check}: what its test files read was taken from {old}, which an older hushrun keeps: a CI cache step that names `units/*.v1.sqlite` restores a file no run updates, so name `units/*.sqlite` in it instead"
    )
}

/// \[C-32\] The adapter that last reported the test files of the check `base` names here, for
/// the repository the run names, as this machine's store says: what [`Session::start`] keeps a
/// COMMAND pytest reported pytest's by.
pub fn stored_adapter(base: &KeyBase, repository: Option<&str>) -> Option<String> {
    let cache = crate::context::cache_dir()?;
    db::adapter_of(
        &db::path(&cache, repository),
        &store::check_id(base, repository),
    )
}

/// This machine's results directory, where unit results go in local mode (C-33), with the reuse
/// state of `check` for `repository` (C-34).
pub fn local_store(repository: Option<&str>, check: &str) -> Option<store::Local> {
    let dir = crate::results::local_directory()?;
    let cache = crate::context::cache_dir()?;
    Some(store::Local::with_reuse(
        &dir,
        store::reuse_file(&cache, repository, check),
    ))
}

#[cfg(test)]
mod tests;
