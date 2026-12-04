use std::cell::{Cell, RefCell};

use super::*;
use hushrun_core::names::{CheckName, ScopeName};
use store::{Lookup, Resumed, ReuseState};

/// Results on a server that keeps what it is sent, or refuses it.
struct Hints {
    refuse: Cell<bool>,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl UnitResults for Hints {
    fn lookup(&self, _: &[Digest], _: &dyn Fn(&RunResult) -> bool) -> Result<Lookup, String> {
        Ok(Lookup::default())
    }
    fn suspend(&self, _: &str, _: &Digest, _: &Digest, _: &str) -> Result<ReuseState, String> {
        unreachable!()
    }
    fn resume(&self, _: i64, _: &str) -> Result<Resumed, String> {
        unreachable!()
    }
    fn put_hint(&self, _: &store::HintPlace, bytes: &[u8]) -> Result<(), String> {
        self.sent.borrow_mut().push(bytes.to_vec());
        if self.refuse.get() {
            Err("refused".into())
        } else {
            Ok(())
        }
    }
}

fn tree(paths: &[String]) -> Tree {
    let mut bytes = format!("{}\n", hushrun_core::CANONICALIZATION).into_bytes();
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort();
    for (n, path) in sorted.iter().enumerate() {
        bytes.extend_from_slice(format!("f {:064x} {path}", n + 1).as_bytes());
        bytes.push(0);
    }
    Tree::from_manifest(&bytes).unwrap()
}

/// What a run of `units` test files that each passed and read `app.py` observed, kept in a store
/// in `dir`.
fn observed(dir: &Path, units: usize) -> (Observed, Tree) {
    let names: Vec<String> = (0..units).map(|n| format!("tests/test_{n}.py")).collect();
    let mut paths = names.clone();
    paths.push("app.py".into());
    let tree = tree(&paths);
    let base = KeyBase {
        check: CheckName::new("unit").unwrap(),
        command: vec!["pytest".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let check_id = store::check_id(&base, None);
    let mut o = Observed {
        share: Some(shared::Place::new(&check_id, &["app.py".to_string()])),
        store: Some(StoreAt {
            path: dir.join("store.v1.sqlite"),
            check_id,
            base,
            adapter: "pytest",
            hints: adapter::Hints::Sources,
            keys: adapter::KeysOutside::None,
        }),
        ..Observed::default()
    };
    for name in &names {
        o.units.insert(name.clone(), (State::Passed, None));
        let entry = |path: &str| {
            let (kind, hash) = tree.entry(path).unwrap();
            (path.to_string(), format!("{kind} {hash}"))
        };
        o.mapped.insert(
            name.clone(),
            Mapped {
                reads: [entry(name), entry("app.py")].into_iter().collect(),
                ..Mapped::default()
            },
        );
    }
    (o, tree)
}

// covers: C-38
#[test]
fn a_hint_is_sent_once_and_again_after_a_send_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let (o, tree) = observed(dir.path(), 3);
    let now = Time::parse("2026-11-11T12:00:00Z").unwrap();
    o.keep(&Digest::of(b"run"), &tree, now, 0);
    let results = Hints {
        refuse: Cell::new(true),
        sent: RefCell::new(Vec::new()),
    };
    assert_eq!(o.share(&results, now), None);
    assert_eq!(results.sent.borrow().len(), 1);
    // Refused: nothing noted, so the next run sends it again.
    results.refuse.set(false);
    assert_eq!(o.share(&results, now), None);
    assert_eq!(results.sent.borrow().len(), 2);
    let sent = results.sent.borrow()[1].clone();
    assert_eq!(results.sent.borrow()[0], sent);
    // Kept: the same hint isn't sent again.
    assert_eq!(o.share(&results, now), None);
    assert_eq!(results.sent.borrow().len(), 2);
    // The note of it is in the store's one file, which is all a CI cache keeps (C-15).
    let wal = dir.path().join("store.v1.sqlite-wal");
    assert!(
        std::fs::metadata(&wal).map_or(true, |m| m.len() == 0),
        "{} holds what the file doesn't",
        wal.display()
    );
    // It is what the store says, under the check's key, with no path in the clear.
    let place = o.share.as_ref().unwrap();
    let read = hushrun_core::hints::read(&sent, &place.key, tree.paths()).unwrap();
    assert_eq!(read.hint.units.len(), 3);
    assert!(read.hint.units["tests/test_0.py"].reads.contains("app.py"));
    let content = hushrun_core::hints::inflate(&sent).unwrap();
    assert!(!content.windows(6).any(|w| w == b"app.py"));
}

// covers: C-38
#[test]
fn a_hint_too_large_to_send_isnt_sent_and_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let (o, tree) = observed(dir.path(), MOST_UNITS + 1);
    let now = Time::parse("2026-11-11T12:00:00Z").unwrap();
    o.keep(&Digest::of(b"run"), &tree, now, 0);
    let results = Hints {
        refuse: Cell::new(false),
        sent: RefCell::new(Vec::new()),
    };
    assert_eq!(
        o.share(&results, now).as_deref(),
        Some(
            "unit: what its test files read wasn't shared with other machines: it is too large (5001 test files, more than 5000)"
        )
    );
    assert!(results.sent.borrow().is_empty());
}

/// \[C-41\] What a run's hint holds of tests: three test files, `test_0` passed whole,
/// `test_1` with a test that failed, `test_2` partly reused, each with a test that passed (with a
/// list of its own with `reads: test`), one not followed and one not run.
fn sent_tests(
    reads: Reads,
) -> BTreeMap<String, BTreeMap<String, Option<hushrun_core::hints::Unit>>> {
    let dir = tempfile::tempdir().unwrap();
    let (mut o, tree) = observed(dir.path(), 3);
    o.by_test = true;
    o.reads = reads;
    o.units
        .insert("tests/test_1.py".into(), (State::Failed, None));
    o.units
        .insert("tests/test_2.py".into(), (State::NotRun, None));
    o.partly.insert("tests/test_2.py".into());
    for (n, mapped) in o.mapped.values_mut().enumerate() {
        let list = (reads == Reads::Test).then(|| store::TestListRow {
            reads: mapped.reads.clone(),
            dirs: BTreeSet::new(),
        });
        let row = |state| store::TestRow {
            state,
            duration_ms: 1,
            not_followed: BTreeSet::new(),
            not_kept: None,
            list: list.clone(),
            trusted: None,
        };
        mapped.tests.insert("test_ok".into(), row(State::Passed));
        mapped.tests.insert(
            "test_other".into(),
            row(if n == 1 { State::Failed } else { State::Passed }),
        );
        mapped
            .tests
            .insert("test_child".into(), row(State::NotObserved));
        mapped
            .tests
            .insert("test_skipped".into(), row(State::NotRun));
    }
    let now = Time::parse("2026-11-11T12:00:00Z").unwrap();
    o.keep(&Digest::of(b"run"), &tree, now, 0);
    let results = Hints {
        refuse: Cell::new(false),
        sent: RefCell::new(Vec::new()),
    };
    assert_eq!(o.share(&results, now), None);
    let sent = results.sent.borrow();
    assert_eq!(sent.len(), 1);
    let place = o.share.as_ref().unwrap();
    let read = hushrun_core::hints::read(&sent[0], &place.key, tree.paths()).unwrap();
    // A test file partly reused is this machine's to send, as one that ran.
    assert_eq!(read.hint.units.len(), 3, "{read:?}");
    read.hint.tests
}

// covers: C-41
#[test]
fn a_hint_holds_the_tests_that_have_keys_and_a_test_file_partly_reused() {
    let ids = |tests: &BTreeMap<String, Option<hushrun_core::hints::Unit>>| {
        tests.keys().cloned().collect::<Vec<_>>()
    };
    // `reads: file`: ids alone, of the test files that didn't pass whole.
    let tests = sent_tests(Reads::File);
    assert_eq!(
        tests.keys().collect::<Vec<_>>(),
        ["tests/test_1.py", "tests/test_2.py"]
    );
    for of_file in tests.values() {
        assert_eq!(ids(of_file), ["test_ok", "test_other"]);
        assert!(of_file.values().all(Option::is_none));
    }
    // `reads: test`: every test file's, with each test's own list.
    let tests = sent_tests(Reads::Test);
    assert_eq!(tests.len(), 3);
    let list = tests["tests/test_0.py"]["test_ok"].as_ref().unwrap();
    assert_eq!(
        list.reads,
        ["app.py", "tests/test_0.py"]
            .map(str::to_string)
            .into_iter()
            .collect()
    );
}

// covers: C-38, C-36
#[test]
fn a_test_file_reused_on_another_systems_list_isnt_in_this_machines_hint() {
    let dir = tempfile::tempdir().unwrap();
    let (mut o, tree) = observed(dir.path(), 3);
    let this = hushrun_core::hints::Os::this().unwrap();
    let other = if this == hushrun_core::hints::Os::Linux {
        hushrun_core::hints::Os::Macos
    } else {
        hushrun_core::hints::Os::Linux
    };
    // tests/test_0.py was reused on a list a machine of another system saw, kept here as such;
    // tests/test_1.py on one of this system's.
    o.units
        .insert("tests/test_0.py".into(), (State::Reused, None));
    o.units
        .insert("tests/test_1.py".into(), (State::Reused, None));
    o.mapped.get_mut("tests/test_0.py").unwrap().origin = Origin::Shared(other);
    o.mapped.get_mut("tests/test_1.py").unwrap().origin = Origin::Shared(this);
    let now = Time::parse("2026-11-11T12:00:00Z").unwrap();
    o.keep(&Digest::of(b"run"), &tree, now, 0);
    let results = Hints {
        refuse: Cell::new(false),
        sent: RefCell::new(Vec::new()),
    };
    assert_eq!(o.share(&results, now), None);
    let sent = results.sent.borrow();
    assert_eq!(sent.len(), 1);
    let place = o.share.as_ref().unwrap();
    let read = hushrun_core::hints::read(&sent[0], &place.key, tree.paths()).unwrap();
    let units: Vec<&str> = read.hint.units.keys().map(String::as_str).collect();
    assert_eq!(units, ["tests/test_1.py", "tests/test_2.py"]);
}

// covers: C-39
#[test]
fn an_adapter_that_cant_do_what_the_check_asks_reuses_by_test_file_and_says_so_once() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    let tests = |unit: Unit, reads: Reads| Tests {
        mode: Mode::Reuse,
        unit,
        reads,
        ..Tests::default()
    };
    let cargo = cargo::recognize(&words("cargo nextest run")).unwrap();
    let go = gotest::recognize(&words("go test ./...")).unwrap().unwrap();
    let vitest = vitest::recognize(&words("npx vitest run"))
        .unwrap()
        .unwrap();
    // Test files, as asked: nothing to say, whatever the adapter.
    for adapter in [&cargo as &dyn Adapter, &go, &vitest, &pytest::Pytest] {
        let (unit, reads, notes) =
            what_it_reuses(&tests(Unit::File, Reads::File), &Profile::of(adapter));
        assert_eq!((unit, reads), (Unit::File, Reads::File));
        assert!(notes.is_empty(), "{notes:?}");
    }
    // Tests, of an adapter that knows none: by test file, said once, in the runner's words.
    // covers: C-146
    // \[C-146\] `cargo test` starts a binary once: by test binary, said once, and why.
    let cargo_test = cargo::recognize(&words("cargo test --workspace")).unwrap();
    let (unit, _, notes) =
        what_it_reuses(&tests(Unit::Test, Reads::File), &Profile::of(&cargo_test));
    assert_eq!(unit, Unit::File);
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].starts_with("its tests are reused by test binary: `cargo test` runs each test binary's tests in one start"),
        "{notes:?}"
    );
    // `cargo nextest run` starts each test on its own: one by one, each taken to have read
    // what the static map gives, never watched.
    let (unit, reads, notes) =
        what_it_reuses(&tests(Unit::Test, Reads::Test), &Profile::of(&cargo));
    assert_eq!((unit, reads), (Unit::Test, Reads::File));
    assert_eq!(
        notes,
        [
            "each test is taken to have read what the static map of its sources says it reaches, with what its test binary read besides: cargo nextest's tests aren't watched one by one"
        ]
    );
    // \[ADR 0086\] Go knows tests, unless COMMAND chooses its own.
    let (unit, reads, notes) = what_it_reuses(&tests(Unit::Test, Reads::Test), &Profile::of(&go));
    assert_eq!((unit, reads), (Unit::Test, Reads::File));
    assert_eq!(
        notes,
        [
            "each test is taken to have read what its package read: go test can't be watched test by test yet"
        ]
    );
    let run = gotest::recognize(&words("go test -run TestX ./..."))
        .unwrap()
        .unwrap();
    let (unit, _, notes) = what_it_reuses(&tests(Unit::Test, Reads::File), &Profile::of(&run));
    assert_eq!(unit, Unit::File);
    assert_eq!(
        notes,
        ["its tests are reused by package: go test -run's tests can't be reused one by one yet"]
    );
    // \[ADR 0084\] Vitest knows tests and watches each: nothing to say.
    let (unit, reads, notes) =
        what_it_reuses(&tests(Unit::Test, Reads::Test), &Profile::of(&vitest));
    assert_eq!((unit, reads), (Unit::Test, Reads::Test));
    assert!(notes.is_empty(), "{notes:?}");
    // pytest knows tests, and \[ADR 0083\] watches each one: it says itself where it can't.
    let (unit, reads, notes) = what_it_reuses(
        &tests(Unit::Test, Reads::File),
        &Profile::of(&pytest::Pytest),
    );
    assert_eq!((unit, reads), (Unit::Test, Reads::File));
    assert!(notes.is_empty());
    let (unit, reads, notes) = what_it_reuses(
        &tests(Unit::Test, Reads::Test),
        &Profile::of(&pytest::Pytest),
    );
    assert_eq!((unit, reads), (Unit::Test, Reads::Test));
    assert!(notes.is_empty());
}

/// What `decide` needs of a run of one pytest test file, `tests/test_a.py`, in `dir`, on `tree`.
fn decided(
    dir: &Path,
    tree: &Tree,
    seen: Seen,
    map: &store::Map,
    plan: &Plan,
) -> (Observed, Keyer<'static>) {
    decided_by(dir, tree, seen, map, plan, Unit::Test)
}

/// [`decided`] with tests decided one by one or not (`unit`), as a run past the limit isn't.
fn decided_by(
    dir: &Path,
    tree: &Tree,
    seen: Seen,
    map: &store::Map,
    plan: &Plan,
    unit: Unit,
) -> (Observed, Keyer<'static>) {
    decided_run(dir, tree, seen, map, plan, unit, true)
}

/// [`decided_by`] of a run whose COMMAND passed or failed (`command_passed`).
fn decided_run(
    dir: &Path,
    tree: &Tree,
    seen: Seen,
    map: &store::Map,
    plan: &Plan,
    unit: Unit,
    command_passed: bool,
) -> (Observed, Keyer<'static>) {
    let base = KeyBase {
        check: CheckName::new("unit").unwrap(),
        command: vec!["pytest".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let results = Hints {
        refuse: Cell::new(false),
        sent: RefCell::new(Vec::new()),
    };
    let sets = units::classify(
        tree.paths(),
        &|p| p.starts_with("tests/"),
        units::Sources::Kinds(&[".py"]),
        &[],
    );
    let counts = |_: &RunResult| true;
    let end = Finish {
        base: base.clone(),
        repository: None,
        tree,
        command_passed,
        counts: &counts,
        store: &results,
        root: dir,
        cwd: dir,
        mode: Mode::Reuse,
    };
    let read = Read {
        seen: BTreeMap::from([("tests/test_a.py".to_string(), seen)]),
        failures_by_unit: true,
        sets: sets.clone(),
        ..Read::default()
    };
    let at = StoreAt {
        path: dir.join("store.v2.sqlite"),
        check_id: store::check_id(&base, None),
        base: base.clone(),
        adapter: "pytest",
        hints: adapter::Hints::Sources,
        keys: adapter::KeysOutside::None,
    };
    let watches = facts::Watches::default();
    let mode = Modes {
        unit,
        reads: Reads::File,
        watches: &watches,
        unwatched: None,
        shared: &Shared::default(),
        words: RunWords::default(),
        noun: "test file",
    };
    let observed = decide(
        &end,
        &Tests::default(),
        &mode,
        read,
        map,
        at,
        How::Plan(plan),
    );
    // The one keyer, for the files as they are, to say which keys a record must have.
    let tree: &'static Tree = Box::leak(Box::new(tree.clone()));
    let sets: &'static units::Sets = Box::leak(Box::new(sets));
    let base: &'static KeyBase = Box::leak(Box::new(base));
    (
        observed,
        Keyer::new(tree, sets, base, adapter::KeysOutside::None),
    )
}

// covers: C-39, C-34
#[test]
fn a_test_that_wasnt_followed_keeps_its_test_file_from_a_pass_when_tests_go_by_file() {
    // A test of the file started a process: its adapter says so in that test's facts. Whether
    // tests are decided one by one or, past the limit, by test file, the file is not observed,
    // records no pass, and its row keeps what wasn't followed where the next plan sees it: it
    // runs, whatever that process read.
    for unit in [Unit::Test, Unit::File] {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<String> = ["app.py", "tests/test_a.py"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let tree = tree(&paths);
        let spawned = units::NotFollowed {
            why: "subprocess".into(),
            detail: "python".into(),
        };
        let tests = BTreeMap::from([
            (
                "test_spawns".to_string(),
                facts::MergedTest {
                    finished: true,
                    not_followed: BTreeSet::from([spawned.clone()]),
                    ..facts::MergedTest::default()
                },
            ),
            (
                "test_ok".to_string(),
                facts::MergedTest {
                    finished: true,
                    ..facts::MergedTest::default()
                },
            ),
        ]);
        let seen = Seen {
            outside: Default::default(),
            declared: None,
            getenv: Default::default(),
            facts: Facts {
                complete: true,
                ..Facts::default()
            },
            reads: paths.iter().cloned().collect(),
            duration_ms: 3,
            tests: Some(tests),
        };
        let (o, _) = decided_by(
            dir.path(),
            &tree,
            seen,
            &store::Map::default(),
            &Plan::default(),
            unit,
        );
        assert_eq!(
            o.units["tests/test_a.py"],
            (State::NotObserved, None),
            "{unit:?}"
        );
        assert!(
            o.records()
                .iter()
                .all(|r| r.result != "pass" || unit == Unit::Test),
            "{unit:?}: {:?}",
            o.records()
        );
        let mapped = &o.mapped["tests/test_a.py"];
        let stopped = mapped.not_followed.contains(&spawned)
            || mapped
                .tests
                .get("test_spawns")
                .is_some_and(|row| row.state == State::NotObserved);
        assert!(stopped, "{unit:?}: {mapped:?}");
        // The next plan: no list to key the file by, or not reused whole.
        let mut map = store::Map::default();
        map.units.insert("tests/test_a.py".into(), mapped.clone());
        let lists = shared::lists(
            "tests/test_a.py",
            map.units.get("tests/test_a.py"),
            &Shared::default(),
            &tree,
            None,
            None,
        );
        assert!(
            lists.is_none() || !whole_reusable(&map, "tests/test_a.py"),
            "{unit:?}"
        );
        assert!(
            lists.is_none() || unit == Unit::Test,
            "{unit:?}: by test file, the file itself isn't keyed"
        );
    }
}

// covers: C-39, C-34
#[test]
fn a_test_not_followed_keeps_its_file_from_being_reused_whole_for_either_unit() {
    // With `unit: test` a test that started a process has its own row, and its file's row keeps
    // only what was outside every test. Switched back to `unit: file`, the file must still not be
    // reused whole on an older pass of its own key.
    let mut map = store::Map::default();
    let mut mapped = Mapped::default();
    mapped.tests.insert(
        "test_spawns".into(),
        store::TestRow {
            state: State::NotObserved,
            duration_ms: 1,
            not_followed: BTreeSet::from([units::NotFollowed {
                why: "subprocess".into(),
                detail: "python".into(),
            }]),
            not_kept: None,
            list: None,
            trusted: None,
        },
    );
    map.units.insert("tests/test_a.py".into(), mapped);
    assert!(!whole_reusable(&map, "tests/test_a.py"));
    assert!(whole_reusable(&map, "tests/test_b.py"));
}

// covers: C-39, C-34
#[test]
fn a_run_whose_plan_left_tests_out_never_records_a_pass_of_their_test_file() {
    // The plan listed test_one from a store that knew fewer tests than the limit; the run then
    // reported more, past it. Its adapter left test_one out: the file didn't run whole, so it
    // records no pass of its own on any path, and its tests are decided one by one.
    for unit in [Unit::Test, Unit::File] {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<String> = ["app.py", "tests/test_a.py"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let tree = tree(&paths);
        let tests = BTreeMap::from([
            (
                "test_one".to_string(),
                facts::MergedTest {
                    deselected: true,
                    ..facts::MergedTest::default()
                },
            ),
            (
                "test_two".to_string(),
                facts::MergedTest {
                    finished: true,
                    ..facts::MergedTest::default()
                },
            ),
        ]);
        let seen = Seen {
            outside: Default::default(),
            declared: None,
            getenv: Default::default(),
            facts: Facts {
                complete: true,
                ..Facts::default()
            },
            reads: paths.iter().cloned().collect(),
            duration_ms: 3,
            tests: Some(tests),
        };
        let mut plan = Plan::default();
        plan.tests.passed.insert(
            "tests/test_a.py::test_one".into(),
            TestPassed {
                unit: "tests/test_a.py".into(),
                id: "test_one".into(),
                key: Digest::of(b"its pass"),
                found: Found {
                    passed: true,
                    duration_ms: 7,
                },
                list: shared::TestList {
                    list: built_list(&BTreeSet::new(), Default::default()),
                    own: false,
                },
            },
        );
        let (o, keyer) = decided_by(dir.path(), &tree, seen, &store::Map::default(), &plan, unit);
        assert_eq!(o.units["tests/test_a.py"].0, State::NotRun, "{unit:?}");
        let reads: BTreeSet<String> = paths.iter().cloned().collect();
        let file_key = keyer
            .key("tests/test_a.py", &reads, &Default::default())
            .unwrap();
        assert!(
            o.records().iter().all(|r| r.key != file_key),
            "{unit:?}: {:?}",
            o.records()
        );
        // test_two's own pass is recorded: the run counted by test.
        let two = keyer
            .test_key("tests/test_a.py", "test_two", &reads, &Default::default())
            .unwrap();
        assert!(
            o.records()
                .iter()
                .any(|r| r.key == two && r.result == "pass"),
            "{unit:?}"
        );
        assert_eq!(
            o.tests["tests/test_a.py"]["test_one"],
            State::Reused,
            "{unit:?}"
        );
    }
}

// covers: C-39, C-32
#[test]
fn a_failure_no_test_explains_keeps_no_tests_pass() {
    // Jest: a failing afterAll failed the file while each of its tests passed. Recorded one by
    // one, the next run would leave them out, the afterAll wouldn't run, and the check would pass.
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let passed = facts::MergedTest {
        finished: true,
        ..facts::MergedTest::default()
    };
    let tests = BTreeMap::from([
        ("test_one".to_string(), passed.clone()),
        ("test_two".to_string(), passed.clone()),
    ]);
    let seen = |failed: bool, tests: BTreeMap<String, facts::MergedTest>| Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            complete: true,
            failed,
            ..Facts::default()
        },
        reads: paths.iter().cloned().collect(),
        duration_ms: 3,
        tests: Some(tests),
    };
    let reads: BTreeSet<String> = paths.iter().cloned().collect();
    let (o, keyer) = decided_run(
        dir.path(),
        &tree,
        seen(true, tests.clone()),
        &store::Map::default(),
        &Plan::default(),
        Unit::Test,
        false,
    );
    // Its own fail is recorded, as before; no test's pass is.
    let file_key = keyer
        .key("tests/test_a.py", &reads, &Default::default())
        .unwrap();
    assert!(
        o.records()
            .iter()
            .any(|r| r.key == file_key && r.result == "fail")
    );
    assert!(
        o.records().iter().all(|r| r.result != "pass"),
        "{:?}",
        o.records()
    );
    assert_eq!(o.tests["tests/test_a.py"]["test_one"], State::NotRun);
    // A failure a test explains: the others' passes stand.
    let mut explained = tests;
    explained.insert(
        "test_bad".into(),
        facts::MergedTest {
            failed: true,
            ..passed
        },
    );
    let (o, keyer) = decided_run(
        dir.path(),
        &tree,
        seen(true, explained),
        &store::Map::default(),
        &Plan::default(),
        Unit::Test,
        false,
    );
    let one = keyer
        .test_key("tests/test_a.py", "test_one", &reads, &Default::default())
        .unwrap();
    assert!(
        o.records()
            .iter()
            .any(|r| r.key == one && r.result == "pass")
    );
}

// covers: C-39
#[test]
fn a_test_its_adapter_never_leaves_out_records_no_pass_of_its_own() {
    // test_twin shares its id with another test, so its adapter can't leave it out; test_bad
    // failed, so the file records each test on its own: test_ok's pass and test_bad's fail, and
    // nothing for test_twin, which no plan can then list.
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let test = |failed: bool, never_left_out: bool| facts::MergedTest {
        finished: true,
        failed,
        never_left_out,
        ..facts::MergedTest::default()
    };
    let tests = BTreeMap::from([
        ("test_ok".to_string(), test(false, false)),
        ("test_twin".to_string(), test(false, true)),
        ("test_bad".to_string(), test(true, false)),
    ]);
    let seen = Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            complete: true,
            failed: true,
            ..Facts::default()
        },
        reads: paths.iter().cloned().collect(),
        duration_ms: 3,
        tests: Some(tests),
    };
    let (o, keyer) = decided(
        dir.path(),
        &tree,
        seen,
        &store::Map::default(),
        &Plan::default(),
    );
    let reads: BTreeSet<String> = paths.iter().cloned().collect();
    let key = |id: &str| {
        keyer
            .test_key("tests/test_a.py", id, &reads, &Default::default())
            .unwrap()
    };
    let recorded: BTreeMap<Digest, String> = o
        .records()
        .iter()
        .map(|r| (r.key, r.result.clone()))
        .collect();
    assert_eq!(
        recorded.get(&key("test_ok")).map(String::as_str),
        Some("pass")
    );
    assert_eq!(
        recorded.get(&key("test_bad")).map(String::as_str),
        Some("fail")
    );
    assert_eq!(recorded.get(&key("test_twin")), None, "{recorded:?}");
    // Its row stays, as it ran.
    assert_eq!(
        o.mapped["tests/test_a.py"].tests["test_twin"].state,
        State::Passed
    );
}

// covers: C-160, C-162
#[test]
fn a_failure_is_said_once_by_the_smallest_unit_that_records_it() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let reads: BTreeSet<String> = paths.iter().cloned().collect();
    let test = |failed: bool, never_left_out: bool, retried: bool| facts::MergedTest {
        finished: true,
        failed,
        never_left_out,
        retried,
        ..facts::MergedTest::default()
    };
    let observed = |tests: BTreeMap<String, facts::MergedTest>| {
        let seen = Seen {
            outside: Default::default(),
            declared: None,
            getenv: Default::default(),
            facts: Facts {
                complete: true,
                failed: true,
                ..Facts::default()
            },
            reads: reads.clone(),
            duration_ms: 3,
            tests: Some(tests),
        };
        let (o, keyer) = decided(
            dir.path(),
            &tree,
            seen,
            &store::Map::default(),
            &Plan::default(),
        );
        let file = keyer.key("tests/test_a.py", &reads, &Default::default());
        let by_key = |key: Option<Digest>| {
            o.records()
                .iter()
                .find(|r| Some(r.key) == key)
                .cloned()
                .unwrap_or_else(|| panic!("no record for {key:?} in {:?}", o.records()))
        };
        let test_key =
            |id: &str| keyer.test_key("tests/test_a.py", id, &reads, &Default::default());
        let named: BTreeMap<String, store::UnitRecord> = ["test_ok", "test_flaky", "test_twin"]
            .into_iter()
            .filter(|id| {
                o.recorded
                    .contains_key(&units::test_name("tests/test_a.py", id))
            })
            .map(|id| (id.to_string(), by_key(test_key(id))))
            .chain([("file".to_string(), by_key(file))])
            .collect();
        named
    };
    // A test that failed, which the runner retried: it says the failure, and its file doesn't.
    let r = observed(BTreeMap::from([
        ("test_ok".to_string(), test(false, false, false)),
        ("test_flaky".to_string(), test(true, false, true)),
        ("test_twin".to_string(), test(true, true, false)),
    ]));
    assert_eq!(r["test_flaky"].level, Some(store::Level::Test));
    assert!(r["test_flaky"].failed() && r["test_flaky"].retried);
    assert_eq!(r["test_ok"].level, Some(store::Level::Test));
    assert!(!r["test_ok"].retried);
    // One its adapter never leaves out records its fail, with no level: no pass of its own
    // could ever stand beside it.
    assert_eq!(r["test_twin"].level, None);
    assert!(
        r["file"].failed() && r["file"].level.is_none(),
        "{:?}",
        r["file"]
    );
    // Only the one it never leaves out failed: its test file says it.
    let r = observed(BTreeMap::from([
        ("test_ok".to_string(), test(false, false, false)),
        ("test_twin".to_string(), test(true, true, true)),
    ]));
    assert_eq!(r["test_twin"].level, None);
    assert!(
        !r["test_twin"].retried,
        "a result with no level says no retry"
    );
    assert_eq!(r["file"].level, Some(store::Level::File));
    assert!(r["file"].retried, "a test of it was retried");
    assert!(r["file"].again.is_none());
}

// covers: C-39
#[test]
fn a_test_file_partly_reused_records_its_tests_and_no_pass_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "lib.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let entry = |path: &str| {
        let (kind, hash) = tree.entry(path).unwrap();
        (path.to_string(), format!("{kind} {hash}"))
    };
    // The last run here: test_one imported lib.py and passed; test_two failed.
    let row = |state| store::TestRow {
        state,
        duration_ms: 7,
        not_followed: BTreeSet::new(),
        not_kept: None,
        list: None,
        trusted: None,
    };
    // \[C-33\] A run that reused nothing took a second here: what reuse can save at most.
    let mut map = store::Map {
        reported: true,
        whole_ms: Some(1_000),
        ..store::Map::default()
    };
    map.units.insert(
        "tests/test_a.py".into(),
        Mapped {
            reads: [entry("app.py"), entry("lib.py"), entry("tests/test_a.py")]
                .into_iter()
                .collect(),
            tests: BTreeMap::from([
                ("test_one".to_string(), row(State::Passed)),
                ("test_two".to_string(), row(State::Failed)),
            ]),
            ..Mapped::default()
        },
    );
    // This run: the plan listed test_one, which the adapter deselected; test_two ran and passed,
    // and nothing imported lib.py.
    let tests = BTreeMap::from([
        (
            "test_one".to_string(),
            facts::MergedTest {
                deselected: true,
                ..facts::MergedTest::default()
            },
        ),
        (
            "test_two".to_string(),
            facts::MergedTest {
                finished: true,
                duration_ms: 3,
                ..facts::MergedTest::default()
            },
        ),
    ]);
    let seen = Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            complete: true,
            ..Facts::default()
        },
        reads: ["app.py", "tests/test_a.py"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        duration_ms: 3,
        tests: Some(tests),
    };
    let mut plan = Plan::default();
    plan.tests.passed.insert(
        "tests/test_a.py::test_one".into(),
        TestPassed {
            unit: "tests/test_a.py".into(),
            id: "test_one".into(),
            key: Digest::of(b"its pass"),
            found: Found {
                passed: true,
                duration_ms: 7,
            },
            list: shared::TestList {
                list: built_list(&BTreeSet::new(), Default::default()),
                own: false,
            },
        },
    );
    let (o, keyer) = decided(dir.path(), &tree, seen, &map, &plan);
    // Not run whole: no pass of its own (reuse never chains, and this run didn't execute it all).
    assert_eq!(o.units["tests/test_a.py"].0, State::NotRun);
    assert_eq!(
        o.tests["tests/test_a.py"],
        BTreeMap::from([
            ("test_one".to_string(), State::Reused),
            ("test_two".to_string(), State::Passed),
        ])
    );
    // test_two records under its own key, over what the test file read now and what it read
    // when test_one last ran: what only a reused test read is still the file's.
    let union: BTreeSet<String> = ["app.py", "lib.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let key = keyer
        .test_key("tests/test_a.py", "test_two", &union, &Default::default())
        .unwrap();
    assert_eq!(
        o.records(),
        [UnitRecord {
            level: Some(store::Level::Test),
            ..UnitRecord::new(key, true, 3)
        }]
    );
    let kept = &o.mapped["tests/test_a.py"];
    assert!(kept.reads.contains_key("lib.py"), "{kept:?}");
    // test_one keeps the row its reuse stands on; test_two has this run's.
    assert_eq!(kept.tests["test_one"], row(State::Passed));
    assert_eq!(kept.tests["test_two"].state, State::Passed);
    let counts = o.counts.as_ref().unwrap();
    assert_eq!((counts.total, counts.ran, counts.reused), (1, 1, 0));
    assert_eq!(
        counts.tests,
        Some(TestCounts {
            total: 2,
            ran: 1,
            reused: 1
        })
    );
    assert_eq!(counts.saved_ms, Some(7));

    // The same, with test_one deselected by something other than the plan: it didn't run, and
    // the file ran whole of what was asked, and passed: its own pass, and no test's.
    let (o, keyer) = decided(
        dir.path(),
        &tree,
        Seen {
            outside: Default::default(),
            declared: None,
            getenv: Default::default(),
            facts: Facts {
                complete: true,
                ..Facts::default()
            },
            reads: union.clone(),
            duration_ms: 3,
            tests: Some(BTreeMap::from([(
                "test_two".to_string(),
                facts::MergedTest {
                    finished: true,
                    ..facts::MergedTest::default()
                },
            )])),
        },
        &map,
        &Plan::default(),
    );
    assert_eq!(o.units["tests/test_a.py"].0, State::Passed);
    assert_eq!(o.records().len(), 1);
    assert_eq!(
        o.records()[0].key,
        keyer
            .key("tests/test_a.py", &union, &Default::default())
            .unwrap()
    );
}

// covers: C-39
#[test]
fn what_one_test_didnt_follow_is_its_own_and_its_file_doesnt_pass_whole() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let spawned = units::NotFollowed {
        why: "subprocess".into(),
        detail: "git".into(),
    };
    let seen = Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            complete: true,
            ..Facts::default()
        },
        reads: paths.iter().cloned().collect(),
        duration_ms: 3,
        tests: Some(BTreeMap::from([
            (
                "test_spawns".to_string(),
                facts::MergedTest {
                    finished: true,
                    not_followed: BTreeSet::from([spawned.clone()]),
                    ..facts::MergedTest::default()
                },
            ),
            (
                "test_plain".to_string(),
                facts::MergedTest {
                    finished: true,
                    ..facts::MergedTest::default()
                },
            ),
        ])),
    };
    let (o, keyer) = decided(
        dir.path(),
        &tree,
        seen.clone(),
        &store::Map::default(),
        &Plan::default(),
    );
    assert_eq!(o.units["tests/test_a.py"].0, State::NotObserved);
    assert_eq!(
        o.tests["tests/test_a.py"]["test_spawns"],
        State::NotObserved
    );
    assert_eq!(o.tests["tests/test_a.py"]["test_plain"], State::Passed);
    let reads: BTreeSet<String> = paths.iter().cloned().collect();
    assert_eq!(
        o.records().iter().map(|r| r.key).collect::<Vec<_>>(),
        [keyer
            .test_key("tests/test_a.py", "test_plain", &reads, &Default::default())
            .unwrap()]
    );
    // The store keeps the file keyable, and the test that wasn't followed as such.
    let kept = &o.mapped["tests/test_a.py"];
    assert!(kept.not_followed.is_empty());
    assert_eq!(kept.tests["test_spawns"].state, State::NotObserved);
    // Outside every window, it is every test's: none records.
    let mut whole = seen;
    whole.facts.not_followed.insert(spawned);
    let (o, _) = decided(
        dir.path(),
        &tree,
        whole,
        &store::Map::default(),
        &Plan::default(),
    );
    assert!(o.records().is_empty());
    assert_eq!(o.tests["tests/test_a.py"]["test_plain"], State::NotObserved);
    assert!(!o.mapped["tests/test_a.py"].not_followed.is_empty());
}

// covers: C-39
#[test]
fn past_50000_tests_a_check_reuses_by_test_file() {
    let paths = vec!["tests/test_a.py".to_string(), "tests/test_b.py".to_string()];
    let tree = tree(&paths);
    let sets = units::classify(
        tree.paths(),
        &|p| p.starts_with("tests/"),
        units::Sources::Kinds(&[".py"]),
        &[],
    );
    let base = KeyBase {
        check: CheckName::new("unit").unwrap(),
        command: vec!["pytest".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let keyer = Keyer::new(&tree, &sets, &base, adapter::KeysOutside::None);
    let row = store::TestRow {
        state: State::Passed,
        duration_ms: 1,
        not_followed: BTreeSet::new(),
        not_kept: None,
        list: None,
        trusted: None,
    };
    let mut map = store::Map::default();
    for (unit, n) in [("tests/test_a.py", 25_000), ("tests/test_b.py", 25_001)] {
        map.units.insert(
            unit.into(),
            Mapped {
                tests: (0..n).map(|i| (format!("t{i}"), row.clone())).collect(),
                ..Mapped::default()
            },
        );
    }
    let keyed: Keyed = paths.iter().map(|p| (p.clone(), Vec::new())).collect();
    let results = Hints {
        refuse: Cell::new(false),
        sent: RefCell::new(Vec::new()),
    };
    let passed = BTreeMap::new();
    let plan = |map: &store::Map| {
        plan_tests(&TestsAt {
            test_lists: &adapter::TestLists::new(),
            listed: &BTreeMap::new(),
            keyer: &keyer,
            reads: Reads::File,
            tree: &tree,
            keyed: &keyed,
            map,
            shared: &Shared::default(),
            passed: &passed,
            keys: &BTreeMap::new(),
            store: &results,
            counts: &|_| true,
            started: "2026-11-11T12:00:00Z",
            audit: units::Audit::AtLeastOne,
        })
        .map(|_| ())
        .map_err(|TooMany(n)| n)
    };
    assert_eq!(plan(&map), Err(50_001));
    // At the limit, it plans.
    map.units
        .get_mut("tests/test_b.py")
        .unwrap()
        .tests
        .remove("t0");
    assert_eq!(plan(&map), Ok(()));
}

// covers: C-39, C-10
#[test]
fn a_test_file_reused_whole_counts_its_known_tests_as_reused() {
    // The adapter left the test file out whole and told none of its tests, as Gradle's and CTest's
    // do: its tests count from what this machine knows of them, every one reused.
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let left_out = || Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            deselected: true,
            ..Facts::default()
        },
        reads: BTreeSet::new(),
        duration_ms: 0,
        tests: None,
    };
    let row = store::TestRow {
        state: State::Passed,
        duration_ms: 7,
        not_followed: BTreeSet::new(),
        not_kept: None,
        list: None,
        trusted: None,
    };
    // \[C-33\] A run that reused nothing took a second here: what reuse can save at most.
    let mut map = store::Map {
        reported: true,
        whole_ms: Some(1_000),
        ..store::Map::default()
    };
    map.units.insert(
        "tests/test_a.py".into(),
        Mapped {
            tests: BTreeMap::from([
                ("test_one".to_string(), row.clone()),
                ("test_two".to_string(), row.clone()),
            ]),
            ..Mapped::default()
        },
    );
    let mut plan = Plan::default();
    plan.reuse.insert("tests/test_a.py".into());
    let (o, _) = decided(dir.path(), &tree, left_out(), &map, &plan);
    assert_eq!(o.units["tests/test_a.py"].0, State::Reused);
    let counts = o.counts.as_ref().unwrap();
    assert_eq!((counts.total, counts.ran, counts.reused), (1, 0, 1));
    assert_eq!(
        counts.tests,
        Some(TestCounts {
            total: 2,
            ran: 0,
            reused: 2
        })
    );
    // Its tests known nowhere: no count of tests that would understate them.
    let (o, _) = decided(dir.path(), &tree, left_out(), &store::Map::default(), &plan);
    assert_eq!(o.units["tests/test_a.py"].0, State::Reused);
    assert_eq!(o.counts.as_ref().unwrap().tests, None);
}

// covers: C-36
#[test]
fn a_run_in_ci_that_imported_an_older_store_says_what_to_change_in_its_cache_step() {
    let check = CheckName::new("unit").unwrap();
    assert_eq!(
        upgraded(&check, "abc.v1.sqlite"),
        "unit: what its test files read was taken from abc.v1.sqlite, which an older hushrun keeps: a CI cache step that names `units/*.v1.sqlite` restores a file no run updates, so name `units/*.sqlite` in it instead"
    );
    // Outside CI, or with nothing to import, nothing is said.
    let cache = tempfile::tempdir().unwrap();
    let path = db::path(cache.path(), None);
    assert_eq!(db::upgrade(&path), None);
}

// covers: C-39
#[test]
fn each_adapter_counts_its_test_files_in_its_own_word() {
    assert_eq!(super::test_files(1, "test program"), "1 test program");
    assert_eq!(super::test_files(22, "test program"), "22 test programs");
    assert_eq!(super::test_files(7, "test target"), "7 test targets");
    assert_eq!(super::test_files(3, "test binary"), "3 test binaries");
    assert_eq!(super::test_files(2, "test class"), "2 test classes");
    assert_eq!(super::test_files(5, "package"), "5 packages");
    assert_eq!(super::test_files(2, "test file"), "2 test files");
    assert_eq!(
        super::test_files_grouped(2140, "test target"),
        "2,140 test targets"
    );
}

// covers: C-22, C-39
#[test]
fn ready_counts_each_adapters_units_in_its_own_word() {
    let plan = |run, reused| Previewed::Plan {
        total: 5,
        run,
        reused,
        audited: 0,
        tests: None,
        noun: "test program",
        why: None,
    };
    assert_eq!(
        previewed_line(&plan(5, 0), "unit", false),
        "unit: CI would run all 5 test programs"
    );
    assert_eq!(
        previewed_line(&plan(2, 3), "unit", true),
        "unit: a run here would run 2 of 5 test programs; 3 already passed here on the files they read"
    );
    let tests = Previewed::Plan {
        total: 2,
        run: 2,
        reused: 0,
        audited: 0,
        tests: Some(TestsCounted {
            tests: Some((10, 7)),
            files_total: 2,
            files_run: 1,
            files_reused: 1,
            one_by_one: 2,
        }),
        noun: "test class",
        why: None,
    };
    assert_eq!(
        previewed_line(&tests, "unit", false),
        "unit: CI would run 3 of 10 tests, in 1 of 2 test classes; 7 already passed on the files they read"
    );
}

// covers: C-34
#[test]
fn the_plans_reason_never_calls_a_file_on_disk_gone() {
    // The sets now: tests/test_*.py are test files, `.py` sources, `vendor/**` ignored.
    let paths: Vec<String> = [
        "tests/test_a.py",
        "tests/test_b.py",
        "lib.py",
        "vendor/old.py",
        "notes.txt",
    ]
    .map(String::from)
    .to_vec();
    let tree = tree(&paths);
    let ignore = [hushrun_core::glob::Pattern::new("vendor/**").unwrap()];
    let sets = units::classify(
        tree.paths(),
        &|p| p.starts_with("tests/test_"),
        units::Sources::Kinds(&[".py"]),
        &ignore,
    );
    let rest = rest_of(&sets, &tree);
    let said = |map: &store::Map| {
        why_every(
            map,
            &tree,
            &sets,
            ["tests/test_a.py".to_string()].iter(),
            "test file",
            None,
        )
    };
    let then = |rest_then: &[&str], sources_then: &[&str]| {
        let mut map = store::Map {
            reported: true,
            ..store::Map::default()
        };
        for path in rest_then {
            let entry = rest.get(*path).cloned().unwrap_or_else(|| "f 0".into());
            map.rest.insert((*path).to_string(), entry);
        }
        map.sources = sources_then.iter().map(|p| (*p).to_string()).collect();
        map
    };
    // A file of the rest set then that is a test file now (the rules that name test files
    // changed, or a build that failed named none): it is there.
    assert_eq!(
        said(&then(&["notes.txt", "tests/test_b.py"], &["lib.py"])),
        "tests/test_b.py is now a test file, which can change what tests load"
    );
    // A source then that `tests.ignore` names now.
    assert_eq!(
        said(&then(&["notes.txt"], &["lib.py", "vendor/old.py"])),
        "vendor/old.py is now in `tests.ignore`, which can change what tests load"
    );
    // A source then that is in the rest set now isn't new there.
    assert_eq!(
        said(&then(&[], &["lib.py", "notes.txt"])),
        "notes.txt is no longer a source, and any test may read it"
    );
    // One that isn't on disk is gone.
    assert_eq!(
        said(&then(&["notes.txt", "gone.txt"], &["lib.py"])),
        "gone.txt is gone, and any test may have read it"
    );
    assert_eq!(
        said(&then(&["notes.txt"], &["lib.py", "gone.py"])),
        "gone.py is gone, which can change what tests load"
    );
}

// covers: C-50
#[test]
fn an_adapter_s_node_options_go_after_the_build_s_hook() {
    use std::ffi::OsString;
    let os = OsString::from;
    // The build's hook and the adapter's each added to what the environment had.
    assert_eq!(
        super::beside(
            Some(os("--max-old-space-size=4096 --require /s/tsc.cjs")),
            Some(os("--max-old-space-size=4096")),
            &os("--max-old-space-size=4096 --require /c/jest.cjs"),
        ),
        os("--max-old-space-size=4096 --require /s/tsc.cjs --require /c/jest.cjs")
    );
    assert_eq!(
        super::beside(
            Some(os("--require /s/tsc.cjs")),
            None,
            &os("--require /c/jest.cjs")
        ),
        os("--require /s/tsc.cjs --require /c/jest.cjs")
    );
    // Without the build's, the adapter's alone.
    assert_eq!(
        super::beside(None, None, &os("--require /c/jest.cjs")),
        os("--require /c/jest.cjs")
    );
}

// covers: C-146
#[test]
fn a_mapped_test_is_keyed_by_its_map_with_its_test_files_outside() {
    let outside = units::Outside {
        env: Some(Digest::of(b"env")),
        scripts: Some(Digest::of(b"scripts")),
    };
    let file = built_list(
        &["src/lib.rs", "src/a.rs", "src/b.rs", "Cargo.toml"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        outside,
    );
    let reads: BTreeSet<String> = ["src/lib.rs", "src/a.rs", "Cargo.toml"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let lists = mapped_lists(Some(&Ok(reads.clone())), std::slice::from_ref(&file));
    assert_eq!(lists.len(), 1);
    assert!(lists[0].own);
    assert_eq!(lists[0].list.files, reads);
    assert_eq!(lists[0].list.outside, outside);
    // One the map can't narrow, or has nothing of: its test file's.
    for mapped in [Some(&Err("why".to_string())), None] {
        let lists = mapped_lists(mapped, std::slice::from_ref(&file));
        assert_eq!(lists.len(), 1);
        assert!(!lists[0].own);
        assert_eq!(lists[0].list, file);
    }
}

/// Results in which every key asked has a pass.
struct AllPassed;

impl UnitResults for AllPassed {
    fn lookup(&self, keys: &[Digest], _: &dyn Fn(&RunResult) -> bool) -> Result<Lookup, String> {
        Ok(Lookup {
            found: keys
                .iter()
                .map(|key| {
                    (
                        *key,
                        Found {
                            passed: true,
                            duration_ms: 1,
                        },
                    )
                })
                .collect(),
            reuse: ReuseState::default(),
        })
    }
    fn suspend(&self, _: &str, _: &Digest, _: &Digest, _: &str) -> Result<ReuseState, String> {
        unreachable!()
    }
    fn resume(&self, _: i64, _: &str) -> Result<Resumed, String> {
        unreachable!()
    }
}

// covers: C-39, C-146
// \[ADR 0162\] A machine whose store has no row of a test binary, a fresh CI runner, keys each
// test its adapter listed before COMMAND by the map, and reuses those whose keys passed; a binary
// that listed no test is known to hold none.
#[test]
fn a_test_its_adapter_listed_is_keyed_though_this_machine_never_ran_it() {
    let paths: Vec<String> = ["src/lib.rs", "src/a.rs", "tests/none.rs"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let sets = units::classify(
        tree.paths(),
        &|p| p == "src/lib.rs" || p == "tests/none.rs",
        units::Sources::Kinds(&[".rs"]),
        &[],
    );
    let base = KeyBase {
        check: CheckName::new("unit").unwrap(),
        command: vec!["cargo".into(), "nextest".into(), "run".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let keyer = Keyer::new(&tree, &sets, &base, adapter::KeysOutside::None);
    let all: BTreeSet<String> = paths.iter().cloned().collect();
    let file = built_list(&all, units::Outside::default());
    let keyed: Keyed = ["src/lib.rs", "tests/none.rs"]
        .iter()
        .map(|unit| {
            let key = keyer.key(unit, &file.files, &file.outside);
            (unit.to_string(), vec![(key, file.clone())])
        })
        .collect();
    let lib = BTreeSet::from(["src/lib.rs".to_string()]);
    let test_lists: adapter::TestLists = BTreeMap::from([(
        "src/lib.rs".to_string(),
        BTreeMap::from([
            ("tests::one".to_string(), Ok(lib.clone())),
            ("tests::two".to_string(), Err("it falls back".to_string())),
        ]),
    )]);
    let listed = BTreeMap::from([
        (
            "src/lib.rs".to_string(),
            BTreeSet::from(["tests::one".to_string(), "tests::two".to_string()]),
        ),
        ("tests/none.rs".to_string(), BTreeSet::new()),
    ]);
    let plan = |listed: &BTreeMap<String, BTreeSet<String>>| {
        plan_tests(&TestsAt {
            keyer: &keyer,
            reads: Reads::File,
            test_lists: &test_lists,
            listed,
            tree: &tree,
            keyed: &keyed,
            map: &store::Map::default(),
            shared: &Shared::default(),
            passed: &BTreeMap::new(),
            keys: &BTreeMap::new(),
            store: &AllPassed,
            counts: &|_| true,
            started: "2026-11-27T12:00:00Z",
            audit: units::Audit::AtLeastOne,
        })
        .map_err(|TooMany(n)| n)
        .unwrap()
    };
    let tested = plan(&listed);
    // Both are keyed: the one the map narrows by its own list, the one it can't by its binary's.
    let names: BTreeSet<&str> = tested.passed.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        BTreeSet::from([
            units::test_name("src/lib.rs", "tests::one").as_str(),
            units::test_name("src/lib.rs", "tests::two").as_str(),
        ])
    );
    let one = &tested.passed[&units::test_name("src/lib.rs", "tests::one")];
    assert_eq!(
        one.key,
        keyer
            .test_key("src/lib.rs", "tests::one", &lib, &file.outside)
            .unwrap()
    );
    assert_eq!(
        tested.known,
        BTreeMap::from([
            ("src/lib.rs".to_string(), 2),
            ("tests/none.rs".to_string(), 0)
        ])
    );
    // Listed nowhere and run nowhere here: nothing is known, and nothing is asked.
    let tested = plan(&BTreeMap::new());
    assert!(tested.passed.is_empty());
    assert!(tested.known.is_empty());
}

// covers: C-39, C-10
// \[ADR 0162\] A test file reused whole whose tests this machine never ran counts the tests its
// adapter listed before COMMAND as reused.
#[test]
fn a_test_file_reused_whole_counts_the_tests_its_adapter_listed() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<String> = ["app.py", "tests/test_a.py"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let tree = tree(&paths);
    let left_out = Seen {
        outside: Default::default(),
        declared: None,
        getenv: Default::default(),
        facts: Facts {
            deselected: true,
            ..Facts::default()
        },
        reads: BTreeSet::new(),
        duration_ms: 0,
        tests: None,
    };
    let mut plan = Plan::default();
    plan.reuse.insert("tests/test_a.py".into());
    plan.listed.insert(
        "tests/test_a.py".into(),
        BTreeSet::from(["test_one".to_string(), "test_two".to_string()]),
    );
    let (o, _) = decided(dir.path(), &tree, left_out, &store::Map::default(), &plan);
    assert_eq!(o.units["tests/test_a.py"].0, State::Reused);
    assert_eq!(
        o.counts.as_ref().unwrap().tests,
        Some(TestCounts {
            total: 2,
            ran: 0,
            reused: 2
        })
    );
}
