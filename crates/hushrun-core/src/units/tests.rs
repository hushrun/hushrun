use std::collections::BTreeSet;

use serde_json::Value;

use super::*;
use crate::glob::Pattern;

fn globs(patterns: &[&str]) -> Vec<Pattern> {
    patterns.iter().map(|p| Pattern::new(p).unwrap()).collect()
}

// covers: C-30
#[test]
fn every_file_of_the_scope_is_in_exactly_one_set() {
    let scope = [
        "app/settings.py",
        "conftest.py",
        "docs/adr/0001.md",
        "requirements.txt",
        "tests/test_a.py",
        "tests/data.txt",
        "native/ext.rs",
    ];
    let is_unit = |path: &str| path.starts_with("tests/test_") && path.ends_with(".py");
    let sets = classify(
        scope,
        &is_unit,
        Sources::Kinds(&[".py"]),
        &globs(&["docs/**"]),
    );
    assert_eq!(sets.of("tests/test_a.py"), Some(Set::Units));
    assert_eq!(sets.of("app/settings.py"), Some(Set::Sources));
    assert_eq!(sets.of("conftest.py"), Some(Set::Sources));
    assert_eq!(sets.of("requirements.txt"), Some(Set::Rest));
    assert_eq!(sets.of("tests/data.txt"), Some(Set::Rest));
    // A native source isn't a kind pytest observes: a change to it runs everything.
    assert_eq!(sets.of("native/ext.rs"), Some(Set::Rest));
    assert_eq!(sets.of("docs/adr/0001.md"), Some(Set::Ignored));
    assert_eq!(sets.of("elsewhere.py"), None);
    let all: usize = [Set::Units, Set::Sources, Set::Rest, Set::Ignored]
        .iter()
        .map(|set| sets.files(*set).count())
        .sum();
    assert_eq!(all, scope.len());
    // `ignore` wins over the unit rule.
    let sets = classify(
        ["tests/test_a.py"],
        &is_unit,
        Sources::Kinds(&[".py"]),
        &globs(&["tests/**"]),
    );
    assert_eq!(sets.of("tests/test_a.py"), Some(Set::Ignored));
}

// covers: C-30
#[test]
fn a_compiler_given_adapters_sources_are_the_rs_files_a_build_names() {
    let named: BTreeSet<String> = [
        "crates/core/src/lib.rs",
        "crates/core/src/util.rs",
        "crates/core/greeting.txt",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let units = ["crates/core/src/lib.rs"];
    let sets = classify(
        [
            "crates/core/src/lib.rs",
            "crates/core/src/util.rs",
            "crates/core/greeting.txt",
            "testdata/fixture/main.rs",
            "Cargo.lock",
        ],
        &|path| units.contains(&path),
        Sources::Named(&named, &[".rs"]),
        &[],
    );
    assert_eq!(sets.of("crates/core/src/lib.rs"), Some(Set::Units));
    assert_eq!(sets.of("crates/core/src/util.rs"), Some(Set::Sources));
    // An include_str! target: a build names it, and a test may open it too.
    assert_eq!(sets.of("crates/core/greeting.txt"), Some(Set::Rest));
    // A .rs file no build names is data some test may open (M1's hole): the rest set.
    assert_eq!(sets.of("testdata/fixture/main.rs"), Some(Set::Rest));
    assert_eq!(sets.of("Cargo.lock"), Some(Set::Rest));
    // What a key commits to of what a unit read.
    let keyed = sets.keyed([
        "crates/core/src/lib.rs",
        "crates/core/src/util.rs",
        "crates/core/greeting.txt",
        "outside/scope.rs",
    ]);
    assert_eq!(
        keyed.into_iter().collect::<Vec<_>>(),
        ["crates/core/src/lib.rs", "crates/core/src/util.rs"]
    );
}

fn tree(files: &[(&str, &str, &str)]) -> Tree {
    let mut entries: Vec<(&str, &str, &str)> = files.to_vec();
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut bytes = format!("{}\n", crate::CANONICALIZATION).into_bytes();
    for (path, kind, text) in entries {
        bytes.extend_from_slice(
            format!("{kind} {} {path}", Digest::of(text.as_bytes()).hex()).as_bytes(),
        );
        bytes.push(0);
    }
    Tree::from_manifest(&bytes).expect("a manifest")
}

/// The vectors `tools/refdigest.py unit-keys` checks independently.
// covers: C-31
#[test]
fn unit_keys_match_the_golden_vectors() {
    let doc: Value =
        serde_json::from_str(include_str!("../../../../testdata/digest/unit-keys.json")).unwrap();
    let vectors = doc["vectors"].as_array().unwrap();
    assert!(vectors.len() >= 4);
    for vector in vectors {
        let name = vector["name"].as_str().unwrap();
        let strings = |field: &str| -> Vec<String> {
            vector[field]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        let files: Vec<(String, String, String)> = vector["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f["path"].as_str().unwrap().to_string(),
                    f["kind"].as_str().unwrap().to_string(),
                    f["text"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str, &str)> = files
            .iter()
            .map(|(p, k, t)| (p.as_str(), k.as_str(), t.as_str()))
            .collect();
        let tree = tree(&borrowed);
        let units = strings("units");
        let sources = strings("sources");
        let sets = classify(
            tree.paths().collect::<Vec<_>>(),
            &|path| units.iter().any(|u| u == path),
            Sources::Named(&sources.iter().cloned().collect(), &[""]),
            &[],
        );
        let rest: Vec<&str> = sets.files(Set::Rest).collect();
        assert_eq!(
            rest,
            strings("rest")
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "{name}"
        );
        let reads_list = strings("reads");
        let reads = tree.digest(sets.keyed(reads_list.iter().map(String::as_str)));
        let rest = tree.digest(rest);
        let shape = shape(sets.files(Set::Sources));
        let base = &vector["base"];
        let key_base = KeyBase {
            check: CheckName::new(base["check"].as_str().unwrap()).unwrap(),
            command: base["command"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
            cwd: base["cwd"].as_str().unwrap().to_string(),
            scope: ScopeName::new(base["scope"].as_str().unwrap()).unwrap(),
            external: base.get("external").cloned(),
            counts_from: base.get("counts_from").cloned(),
        };
        let unit = vector["unit"].as_str().unwrap();
        // \[ADR 0095\] A vector that lists `env`, each entry its name and its value with roots
        // replaced or null, is a Cargo test binary's key, which holds their digest.
        let env = vector.get("env").map(|entries| {
            let entries: Vec<(&str, Option<&str>)> = entries
                .as_array()
                .unwrap()
                .iter()
                .map(|e| (e[0].as_str().unwrap(), e[1].as_str()))
                .collect();
            env(entries)
        });
        // \[ADR 0096\] A vector that lists `scripts`, each entry a string, is a Cargo test
        // binary's key, which holds their digest beside `env`.
        let scripts_digest = vector.get("scripts").map(|entries| {
            scripts(
                entries
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e.as_str().unwrap().to_string()),
            )
        });
        let outside = Outside {
            env,
            scripts: scripts_digest,
        };
        // \[ADR 0080\] A vector that names a test is a test's key (C-39); the others, a unit's.
        let key = match vector.get("test").and_then(Value::as_str) {
            Some(test) => test_key(&key_base, unit, test, &reads, &rest, &shape, &outside).unwrap(),
            None => unit_key(&key_base, unit, &reads, &rest, &shape, &outside).unwrap(),
        };
        let expect = &vector["expect"];
        assert_eq!(
            env.map(|e| e.to_string()),
            expect
                .get("env")
                .and_then(Value::as_str)
                .map(str::to_string),
            "{name}: env"
        );
        assert_eq!(
            scripts_digest.map(|e| e.to_string()),
            expect
                .get("scripts")
                .and_then(Value::as_str)
                .map(str::to_string),
            "{name}: scripts"
        );
        assert_eq!(reads.to_string(), expect["reads"], "{name}: reads");
        assert_eq!(rest.to_string(), expect["rest"], "{name}: rest");
        assert_eq!(shape.to_string(), expect["shape"], "{name}: shape");
        assert_eq!(key.to_string(), expect["key"], "{name}: key");
    }
}

// covers: C-39
#[test]
fn a_tests_key_is_its_unit_keys_fields_and_its_id_and_never_a_units_key() {
    let base = KeyBase {
        check: CheckName::new("unit").unwrap(),
        command: vec!["pytest".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let (reads, rest, shape) = (Digest::of(b"r"), Digest::of(b"s"), Digest::of(b"t"));
    let file = unit_key(
        &base,
        "tests/test_a.py",
        &reads,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    let a = test_key(
        &base,
        "tests/test_a.py",
        "test_x",
        &reads,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    let b = test_key(
        &base,
        "tests/test_a.py",
        "test_y",
        &reads,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    // A test's key is never its file's, nor another test's of the same file and files.
    assert_ne!(a, file);
    assert_ne!(a, b);
    // An id that looks like a path doesn't make another unit's test the same key.
    let c = test_key(
        &base,
        "tests/test_a.py::x",
        "y",
        &reads,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    let d = test_key(
        &base,
        "tests/test_a.py",
        "x::y",
        &reads,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    assert_ne!(c, d);
    // Every byte a key holds of what it read moves it.
    let other = test_key(
        &base,
        "tests/test_a.py",
        "test_x",
        &shape,
        &rest,
        &shape,
        &Outside::default(),
    )
    .unwrap();
    assert_ne!(a, other);
    assert_eq!(
        test_name("tests/test_a.py", "TestA::test_x[1]"),
        "tests/test_a.py::TestA::test_x[1]"
    );
    assert_eq!(MOST_TESTS, 50_000);
}

// covers: C-31
#[test]
fn env_is_the_sorted_entries_each_with_a_nul_and_a_key_holds_it_only_when_given() {
    // No variable: the SHA-256 of nothing, which a Cargo key still holds.
    assert_eq!(
        env([]).to_string(),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        env([("B", Some("2")), ("A", None), ("B", Some("2"))]),
        Digest::of(b"A\0B=2\0")
    );
    // Unset, set to nothing and set are three entries; the same name with two values, two.
    assert_ne!(env([("A", None)]), env([("A", Some(""))]));
    assert_eq!(
        env([("A", Some("1")), ("A", Some("2"))]),
        Digest::of(b"A=1\0A=2\0")
    );
    let base = KeyBase {
        check: CheckName::new("test").unwrap(),
        command: vec!["cargo".into(), "test".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let (reads, rest, shape) = (Digest::of(b"r"), Digest::of(b"s"), Digest::of(b"t"));
    let key = |env: Option<Digest>| {
        unit_key(
            &base,
            "src/lib.rs",
            &reads,
            &rest,
            &shape,
            &Outside { env, scripts: None },
        )
    };
    let none = key(None).unwrap();
    let empty = key(Some(env([]))).unwrap();
    let set = key(Some(env([("A", Some("1"))]))).unwrap();
    assert_ne!(none, empty, "a key with `env` is never one without it");
    assert_ne!(empty, set);
    assert_ne!(set, key(Some(env([("A", Some("2"))]))).unwrap());
}

// covers: C-31, C-39
// \[ADR 0096\] `scripts` is the sorted entries, each with a NUL, as `env` is; a key holds it only
// when given, apart from `env`; and a test's key holds both as its unit's does.
#[test]
fn scripts_is_the_sorted_entries_and_a_key_holds_it_apart_from_env() {
    assert_eq!(
        scripts([]).to_string(),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        scripts([
            "output /o\nrustc-cfg=b".to_string(),
            "file x".to_string(),
            "file x".to_string()
        ]),
        Digest::of(b"file x\0output /o\nrustc-cfg=b\0")
    );
    let base = KeyBase {
        check: CheckName::new("test").unwrap(),
        command: vec!["cargo".into(), "test".into()],
        cwd: String::new(),
        scope: ScopeName::new("default").unwrap(),
        external: None,
        counts_from: None,
    };
    let (reads, rest, shape) = (Digest::of(b"r"), Digest::of(b"s"), Digest::of(b"t"));
    let same = Digest::of(b"same");
    let key = |outside: Outside| unit_key(&base, "src/lib.rs", &reads, &rest, &shape, &outside);
    let env_only = key(Outside {
        env: Some(same),
        scripts: None,
    })
    .unwrap();
    let scripts_only = key(Outside {
        env: None,
        scripts: Some(same),
    })
    .unwrap();
    let both = Outside {
        env: Some(same),
        scripts: Some(scripts([])),
    };
    // The same digest as `env` or as `scripts` is two keys, and an empty `scripts` is one.
    assert_ne!(env_only, scripts_only);
    assert_ne!(env_only, key(both).unwrap());
    let test = |outside: &Outside| {
        test_key(&base, "src/lib.rs", "t", &reads, &rest, &shape, outside).unwrap()
    };
    assert_ne!(test(&Outside::default()), test(&both));
    assert_ne!(
        test(&both),
        test(&Outside {
            env: Some(env([("A", None)])),
            scripts: Some(scripts([])),
        })
    );
}

// covers: C-31
#[test]
fn shape_is_the_sorted_paths_each_with_a_nul_and_an_empty_rest_is_the_header() {
    // Sorted by bytes, deduplicated, each followed by NUL.
    assert_eq!(shape(["b.py", "a.py", "b.py"]), Digest::of(b"a.py\0b.py\0"));
    assert_eq!(shape([]), Digest::of(b""));
    let empty = Tree::default();
    assert_eq!(empty.digest([]), Digest::of(b"hushrun-source-v1\n"));
    // A path the tree doesn't hold is left out of a digest, not an error.
    let t = tree(&[("a.py", "f", "x\n")]);
    assert_eq!(t.digest(["a.py", "gone.py"]), t.digest(["a.py"]));
    assert_ne!(t.digest(["a.py"]), t.digest([]));
    // Contents change reads, never shape.
    let t2 = tree(&[("a.py", "f", "y\n")]);
    assert_ne!(t.digest(["a.py"]), t2.digest(["a.py"]));
    assert!(Tree::from_manifest(b"not a manifest").is_none());
}

fn facts(complete: bool, failed: bool, not_followed: bool) -> Facts {
    let mut facts = Facts {
        complete,
        failed,
        ..Facts::default()
    };
    if not_followed {
        facts.not_followed.insert(NotFollowed {
            why: "subprocess".into(),
            detail: "python".into(),
        });
    }
    facts
}

const PASSED: RunFacts = RunFacts {
    command_passed: true,
    failures_by_unit: true,
    planned: false,
};

// covers: C-32
#[test]
fn a_units_state_is_decided_once_from_its_facts() {
    assert_eq!(state(&facts(true, false, false), &PASSED), State::Passed);
    assert_eq!(state(&facts(true, true, false), &PASSED), State::Failed);
    // A failure is a failure, even when the runner stopped inside it or something wasn't followed.
    assert_eq!(state(&facts(false, true, true), &PASSED), State::Failed);
    assert_eq!(
        state(&facts(true, false, true), &PASSED),
        State::NotObserved
    );
    assert_eq!(state(&facts(false, false, false), &PASSED), State::NotRun);
    assert_eq!(state(&facts(false, false, true), &PASSED), State::NotRun);
    // COMMAND failed: a pass holds only when the adapter reports each failure by unit.
    let failed_run = RunFacts {
        command_passed: false,
        failures_by_unit: false,
        planned: false,
    };
    assert_eq!(
        state(&facts(true, false, false), &failed_run),
        State::NotRun
    );
    let attributed = RunFacts {
        failures_by_unit: true,
        ..failed_run
    };
    assert_eq!(
        state(&facts(true, false, false), &attributed),
        State::Passed
    );
    // Deselected: reused when the plan listed it, else nothing ran.
    let deselected = Facts {
        deselected: true,
        ..Facts::default()
    };
    assert_eq!(state(&deselected, &PASSED), State::NotRun);
    let planned = RunFacts {
        planned: true,
        ..PASSED
    };
    assert_eq!(state(&deselected, &planned), State::Reused);
    // What each records.
    assert_eq!(State::Passed.recorded(), Some(true));
    assert_eq!(State::Failed.recorded(), Some(false));
    for nothing in [State::Reused, State::NotObserved, State::NotRun] {
        assert_eq!(nothing.recorded(), None, "{nothing:?}");
    }
}

// covers: C-39
#[test]
fn a_tests_state_comes_from_its_own_facts_and_a_file_partly_reused_didnt_pass_whole() {
    // A test: the same function, from what happened inside its own window.
    assert_eq!(state(&facts(true, false, false), &PASSED), State::Passed);
    assert_eq!(
        state(&facts(true, false, true), &PASSED),
        State::NotObserved
    );
    assert_eq!(state(&facts(false, false, false), &PASSED), State::NotRun);
    // A test file some of whose tests were reused one by one: not run whole, so no pass of its
    // own; a failure of one of its tests is still its failure.
    let partly = Facts {
        tests_reused: true,
        ..facts(true, false, false)
    };
    assert_eq!(state(&partly, &PASSED), State::NotRun);
    assert_eq!(State::NotRun.recorded(), None);
    let partly_failed = Facts {
        tests_reused: true,
        ..facts(true, true, false)
    };
    assert_eq!(state(&partly_failed, &PASSED), State::Failed);
    let words = |unit: Unit, reads: Reads| (unit.word(), reads.word());
    assert_eq!(words(Unit::default(), Reads::default()), ("file", "file"));
    assert_eq!(Unit::from_word("test"), Some(Unit::Test));
    assert_eq!(Reads::from_word("test"), Some(Reads::Test));
    assert_eq!(Unit::from_word("case"), None);
}

// covers: C-32, C-39
#[test]
fn a_skip_in_a_run_whose_command_failed_proves_nothing() {
    let skipped = Facts {
        skipped: true,
        ..facts(true, false, false)
    };
    // COMMAND passed: a skip is a pass, as before.
    assert_eq!(state(&skipped, &PASSED), State::Passed);
    // COMMAND failed, though the adapter reports each failure by unit: not run, nothing recorded.
    let failed_run = RunFacts {
        command_passed: false,
        ..PASSED
    };
    assert_eq!(state(&skipped, &failed_run), State::NotRun);
    assert_eq!(
        state(&facts(true, false, false), &failed_run),
        State::Passed
    );
    // A failure is still a failure.
    let skipped_failed = Facts {
        failed: true,
        ..skipped.clone()
    };
    assert_eq!(state(&skipped_failed, &failed_run), State::Failed);
    // A test of a test file that failed with no test failing: not run, whatever COMMAND did.
    let unexplained = Facts {
        unexplained: true,
        ..facts(true, false, false)
    };
    assert_eq!(state(&unexplained, &PASSED), State::NotRun);
    assert_eq!(state(&unexplained, &failed_run), State::NotRun);
}

// covers: C-5
#[test]
fn modes_read_as_written() {
    for mode in [Mode::Off, Mode::Observe, Mode::Reuse] {
        assert_eq!(Mode::from_word(mode.word()), Some(mode));
    }
    assert_eq!(Mode::from_word("on"), None);
    let tests = Tests {
        mode: Mode::Observe,
        ignore: Vec::new(),
        always: globs(&["xtask/**"]),
        ..Tests::default()
    };
    assert!(tests.is_on());
    assert!(tests.always_runs("xtask/src/main.rs"));
    assert!(!tests.always_runs("crates/a/src/lib.rs"));
    assert!(!Tests::default().is_on());
}

// covers: C-32
#[test]
fn a_failure_outranks_a_deselection_the_plan_listed() {
    // One process (an xdist worker that may deselect) reports the unit deselected; another, which
    // may not, ran it and saw it fail. Reused would hide the failure: a failure is a failure.
    let both = Facts {
        deselected: true,
        failed: true,
        complete: true,
        ..Facts::default()
    };
    let planned = RunFacts {
        planned: true,
        ..PASSED
    };
    assert_eq!(state(&both, &planned), State::Failed);
    assert_eq!(state(&both, &PASSED), State::Failed);
}

// covers: C-34
#[test]
fn the_test_rule_audits_two_percent_at_least_one_chosen_by_key_and_start() {
    assert_eq!(audit_share(0), 0);
    assert_eq!(audit_share(1), 1);
    assert_eq!(audit_share(50), 1);
    assert_eq!(audit_share(51), 2);
    assert_eq!(audit_share(328), 7);
    let keys: Vec<(String, Digest)> = (0..120)
        .map(|n| {
            (
                format!("tests/test_{n}.py"),
                Digest::of(format!("{n}").as_bytes()),
            )
        })
        .collect();
    let pick = |started: &str| {
        audited(
            keys.iter().map(|(u, k)| (u.as_str(), k)),
            started,
            Audit::AtLeastOne,
        )
    };
    let one = pick("2026-11-10T12:00:00.000Z");
    assert_eq!(one.len(), 3);
    // The same run picks the same; another start picks others.
    assert_eq!(one, pick("2026-11-10T12:00:00.000Z"));
    assert_ne!(one, pick("2026-11-10T12:00:00.001Z"));
    assert!(audited([], "x", Audit::AtLeastOne).is_empty());
    assert!(audited([], "x", Audit::EachUnit).is_empty());
}

// covers: C-180
#[test]
fn planning_stands_down_only_when_a_known_saving_is_less_than_a_known_cost() {
    let cost = |plan_ms, read_ms| Some(PlanCost { plan_ms, read_ms });
    let down = PlanMode::StandDown {
        why: STANDS_DOWN.to_string(),
    };
    // A change that reaches most binaries: little to save, a plan that costs.
    assert_eq!(plan_mode(Some(40), cost(900, 500)), down);
    assert_eq!(plan_mode(Some(0), cost(1, 0)), down);
    // A small change: much to save.
    assert_eq!(plan_mode(Some(8_000), cost(900, 500)), PlanMode::Plan);
    assert_eq!(plan_mode(Some(1_400), cost(900, 500)), PlanMode::Plan);
    // What isn't known plans, so that the next run knows: no cost measured here yet, or a saving
    // that can't be told.
    assert_eq!(plan_mode(Some(0), None), PlanMode::Plan);
    assert_eq!(plan_mode(None, cost(900, 500)), PlanMode::Plan);
    // A plan that costs nothing always pays.
    assert_eq!(plan_mode(Some(0), cost(0, 0)), PlanMode::Plan);
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

// covers: C-40
#[test]
fn a_tests_list_is_what_ran_what_that_imports_directly_and_what_it_opened() {
    let file = set(&[
        "tests/test_a.py",
        "app/cart.py",
        "app/settings.py",
        "app/defaults.py",
    ]);
    let none = BTreeSet::new();
    let imports = BTreeMap::from([
        (
            "tests/test_a.py".to_string(),
            set(&["app/cart.py", "app/greet.py"]),
        ),
        ("app/cart.py".to_string(), set(&["app/settings.py"])),
        ("app/settings.py".to_string(), set(&["app/defaults.py"])),
        ("app/fixtures.py".to_string(), set(&["app/db.py"])),
    ]);
    let opens = BTreeMap::from([("app/prices.py".to_string(), set(&["prices.json"]))]);
    let (loaded_ran, loaded_opened) = (set(&["app/registry.py"]), set(&["schema.json"]));
    let every = set(&["conftest.py"]);
    let shared = vec![(
        set(&["test_x"]),
        set(&["app/fixtures.py"]),
        set(&["fixture.json"]),
    )];
    let no_reexports = BTreeMap::new();
    let watch = FileWatch {
        unit: "tests/test_a.py",
        file: &file,
        file_dirs: &none,
        imports: &imports,
        reexports: &no_reexports,
        opens: &opens,
        loaded: Some((&loaded_ran, &loaded_opened)),
        every: &every,
        shared: &shared,
    };
    let (ran, opened, dirs) = (
        set(&["app/cart.py", "app/prices.py"]),
        set(&["data.txt"]),
        set(&["tests/data"]),
    );
    let test = |id| TestWatch {
        id,
        ran: Some(&ran),
        opened: Some(&opened),
        dirs: Some(&dirs),
    };
    let list = test_list(Reads::Test, &watch, &test("test_x"));
    assert!(list.own);
    assert_eq!(
        list.files,
        set(&[
            // 1. its own file, and 3. what that imports directly
            "tests/test_a.py",
            "app/greet.py",
            // 2. what ran, 3. what that imports directly, and 4. what it opened and kept
            "app/cart.py",
            "app/settings.py",
            "app/prices.py",
            "prices.json",
            // 4. what the test opened
            "data.txt",
            // what ran and was opened while its file was loaded
            "app/registry.py",
            "schema.json",
            // what the runner loads for every test
            "conftest.py",
            // the shared setup that served it: what it ran, imports and opened
            "app/fixtures.py",
            "app/db.py",
            "fixture.json",
        ])
    );
    assert_eq!(list.dirs, dirs);
    // Two imports away with no function of the way called: a known miss of `reads: test`.
    assert!(!list.files.contains("app/defaults.py"));
    // A shared setup that didn't serve it isn't its.
    let other = test_list(Reads::Test, &watch, &test("test_y"));
    assert!(!other.files.contains("app/fixtures.py"));
    // `reads: file`, a test not watched alone, or a file whose loading wasn't said: its file's.
    let whole = TestList {
        files: file.clone(),
        dirs: none.clone(),
        own: false,
    };
    assert_eq!(test_list(Reads::File, &watch, &test("test_x")), whole);
    let unwatched = TestWatch {
        ran: None,
        ..test("test_x")
    };
    assert_eq!(test_list(Reads::Test, &watch, &unwatched), whole);
    let no_loaded = FileWatch {
        loaded: None,
        ..watch
    };
    assert_eq!(test_list(Reads::Test, &no_loaded, &test("test_x")), whole);
}

// covers: C-40
#[test]
fn a_tests_list_follows_reexports_to_the_end() {
    // The test calls a function of index.ts, which re-exports everything of api.ts, which
    // re-exports impl.ts's `run`: no function of api.ts is called, and impl.ts isn't imported
    // directly by anything that ran. Its list holds both, and never what impl.ts merely imports.
    let file = set(&[
        "test/a.test.ts",
        "src/index.ts",
        "src/api.ts",
        "src/impl.ts",
    ]);
    let none = BTreeSet::new();
    let imports = BTreeMap::from([
        ("test/a.test.ts".to_string(), set(&["src/index.ts"])),
        ("src/index.ts".to_string(), set(&["src/api.ts"])),
        ("src/api.ts".to_string(), set(&["src/impl.ts"])),
        ("src/impl.ts".to_string(), set(&["src/deep.ts"])),
    ]);
    let reexports = BTreeMap::from([
        ("src/index.ts".to_string(), set(&["src/api.ts"])),
        ("src/api.ts".to_string(), set(&["src/impl.ts"])),
        // A cycle ends.
        ("src/impl.ts".to_string(), set(&["src/index.ts"])),
    ]);
    let opens = BTreeMap::new();
    let (loaded_ran, loaded_opened) = (BTreeSet::new(), BTreeSet::new());
    let watch = FileWatch {
        unit: "test/a.test.ts",
        file: &file,
        file_dirs: &none,
        imports: &imports,
        reexports: &reexports,
        opens: &opens,
        loaded: Some((&loaded_ran, &loaded_opened)),
        every: &none,
        shared: &[],
    };
    let ran = set(&["src/index.ts"]);
    let list = test_list(
        Reads::Test,
        &watch,
        &TestWatch {
            id: "a",
            ran: Some(&ran),
            opened: Some(&none),
            dirs: Some(&none),
        },
    );
    assert!(list.own);
    assert_eq!(
        list.files,
        set(&[
            "test/a.test.ts",
            "src/index.ts",
            "src/api.ts",
            "src/impl.ts"
        ])
    );
}

// covers: C-32, C-37
#[test]
fn each_rule_that_keeps_a_result_from_a_unit_or_a_test_says_why_with_its_state() {
    let complete = facts(true, false, false);
    let failed_run = RunFacts {
        command_passed: false,
        failures_by_unit: false,
        planned: false,
    };
    let attributed = RunFacts {
        failures_by_unit: true,
        ..failed_run
    };
    let not_run = |why| Decision {
        state: State::NotRun,
        not_kept: Some(why),
    };
    let cases = [
        (
            Facts {
                deselected: true,
                ..complete.clone()
            },
            PASSED,
            not_run(NotKept::LeftOut),
        ),
        (
            facts(false, false, false),
            PASSED,
            not_run(NotKept::Unfinished),
        ),
        (
            Facts {
                tests_reused: true,
                ..complete.clone()
            },
            PASSED,
            not_run(NotKept::TestsReused),
        ),
        (
            Facts {
                unfinished_start: true,
                ..complete.clone()
            },
            PASSED,
            not_run(NotKept::UnfinishedStart),
        ),
        (
            Facts {
                left_out_again: true,
                ..complete.clone()
            },
            PASSED,
            not_run(NotKept::LeftOutAgain),
        ),
        (
            Facts {
                skipped: true,
                ..complete.clone()
            },
            attributed,
            not_run(NotKept::SkippedInFailedRun),
        ),
        (
            Facts {
                unexplained: true,
                ..complete.clone()
            },
            attributed,
            not_run(NotKept::Unexplained),
        ),
        (
            Facts {
                stale_build: true,
                ..complete.clone()
            },
            attributed,
            not_run(NotKept::StaleBuild),
        ),
        (
            complete.clone(),
            failed_run,
            not_run(NotKept::CommandFailed),
        ),
        (
            Facts {
                never_left_out: true,
                ..complete.clone()
            },
            PASSED,
            Decision {
                state: State::Passed,
                not_kept: Some(NotKept::NeverLeftOut),
            },
        ),
    ];
    for (facts, run, want) in &cases {
        let got = decided(facts, run);
        assert_eq!(got, *want, "{facts:?}");
        assert_eq!(state(facts, run), want.state);
        // What it records: nothing, the pass of a test never left out included.
        assert_eq!(got.recorded(), None, "{facts:?}");
        let why = got.not_kept.unwrap();
        assert!(!why.sentence(true).is_empty() && !why.sentence(false).is_empty());
    }
    // A failure, a reuse, what wasn't followed and a pass kept say nothing: their state says it.
    for (facts, run) in [
        (facts(true, true, false), &PASSED),
        (facts(true, false, true), &PASSED),
        (complete.clone(), &PASSED),
        (
            Facts {
                deselected: true,
                ..complete.clone()
            },
            &RunFacts {
                planned: true,
                ..PASSED
            },
        ),
    ] {
        assert_eq!(decided(&facts, run).not_kept, None, "{facts:?}");
    }
    // A failure records, whatever else holds for the run.
    let failed = Facts {
        unfinished_start: true,
        stale_build: true,
        ..facts(true, true, false)
    };
    assert_eq!(decided(&failed, &failed_run).recorded(), Some(false));
}

// covers: C-34
#[test]
fn a_run_with_two_units_it_could_reuse_audits_about_two_percent_of_them() {
    let keys = [
        ("tests/a.py".to_string(), Digest::of(b"a")),
        ("tests/b.py".to_string(), Digest::of(b"b")),
    ];
    let audited_units: usize = (0..1000)
        .map(|n| {
            let started = format!(
                "2026-12-04T10:{:02}:{:02}.{:03}Z",
                n / 600,
                (n / 10) % 60,
                n
            );
            audited(
                keys.iter().map(|(u, k)| (u.as_str(), k)),
                &started,
                Audit::EachUnit,
            )
            .len()
        })
        .sum();
    // 2,000 draws at 2%: about 40, never the 1,000 a floor of one a run would give.
    assert!((15..=70).contains(&audited_units), "{audited_units}");
    // Each unit's draw is its own: the same run audits the same, and a unit audited alone is
    // audited beside others.
    let started = "2026-12-04T10:00:00.000Z";
    let many: Vec<(String, Digest)> = (0..500)
        .map(|n| {
            (
                format!("tests/t{n}.py"),
                Digest::of(format!("{n}").as_bytes()),
            )
        })
        .collect();
    let all = audited(
        many.iter().map(|(u, k)| (u.as_str(), k)),
        started,
        Audit::EachUnit,
    );
    for (unit, key) in &many {
        let alone = audited([(unit.as_str(), key)], started, Audit::EachUnit);
        assert_eq!(alone.contains(unit), all.contains(unit), "{unit}");
    }
    // The test rule never stays under one.
    assert_eq!(
        audited(
            keys.iter().map(|(u, k)| (u.as_str(), k)),
            started,
            Audit::AtLeastOne
        )
        .len(),
        1
    );
}

// covers: C-34
#[test]
fn only_a_debug_build_takes_the_test_rule_from_its_variable() {
    assert_eq!(Audit::of(None), Audit::EachUnit);
    assert_eq!(Audit::of(Some("other")), Audit::EachUnit);
    let expected = if cfg!(debug_assertions) {
        Audit::AtLeastOne
    } else {
        Audit::EachUnit
    };
    assert_eq!(Audit::of(Some("at-least-one")), expected);
}
