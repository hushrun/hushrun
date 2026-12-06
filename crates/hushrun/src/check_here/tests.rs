use super::*;

const DAY: i64 = 24 * 60 * 60 * 1000;
/// 2026-12-01T00:00:00Z.
const NOW: i64 = 1_796_083_200_000;

fn name() -> Name {
    Name {
        check: "test".into(),
        cwd: String::new(),
        scope: "default".into(),
        repository: Some("github.com/acme/shop".into()),
        command: vec!["cargo".into(), "test".into()],
    }
}

fn run(key: &str, verdict: Verdict, at: i64) -> Run {
    Run {
        key: key.into(),
        tree: Some(format!("tree-{key}")),
        verdict,
        at,
        duration_ms: 1500,
    }
}

fn record(runs: &[Run]) -> Record {
    Record {
        runs: runs.to_vec(),
        ..Record::new(&name())
    }
}

use Verdict::{Fail, Pass};

// covers: C-175
#[test]
fn a_check_never_passed_here_after_three_fails_over_two_versions_and_no_pass() {
    let at = NOW - 1000;
    assert_eq!(standing(None, None, NOW), Here::Unknown);
    assert_eq!(standing(Some(&record(&[])), None, NOW), Here::Unknown);
    // Two fails, or three of one version, are too few to say.
    let two = record(&[run("a", Fail, at), run("b", Fail, at)]);
    assert_eq!(standing(Some(&two), None, NOW), Here::Unknown);
    let one_version = record(&[run("a", Fail, at), run("a", Fail, at), run("a", Fail, at)]);
    assert_eq!(standing(Some(&one_version), None, NOW), Here::Unknown);
    // Three over two versions, with no pass.
    let never = record(&[
        run("a", Fail, at - 5),
        run("a", Fail, at),
        run("b", Fail, at),
    ]);
    assert_eq!(
        standing(Some(&never), None, NOW),
        Here::NeverPassed {
            fails: 3,
            keys: 2,
            since: at - 5
        }
    );
    // A pass clears it.
    let mut passed = never.clone();
    passed.runs.push(run("c", Pass, at));
    assert_eq!(standing(Some(&passed), None, NOW), Here::Mixed);
    assert_eq!(
        standing(Some(&record(&[run("c", Pass, at)])), None, NOW),
        Here::Passes
    );
    // What is 30 days old counts no more: a pass that old clears nothing, and fails that old say
    // nothing.
    let mut old_pass = never.clone();
    old_pass.runs.insert(0, run("c", Pass, NOW - 31 * DAY));
    assert!(matches!(
        standing(Some(&old_pass), None, NOW),
        Here::NeverPassed { fails: 3, .. }
    ));
    let old = record(&[
        run("a", Fail, NOW - 31 * DAY),
        run("a", Fail, NOW - 31 * DAY),
        run("b", Fail, NOW - 31 * DAY),
    ]);
    assert_eq!(standing(Some(&old), None, NOW), Here::Unknown);
    // Judged when read: the same record, read later, says less.
    assert_eq!(standing(Some(&never), None, NOW + 31 * DAY), Here::Unknown);
}

// covers: C-175
#[test]
fn a_fail_here_of_code_that_passed_elsewhere_fails_here_only() {
    let at = NOW - 60_000;
    let ci = Elsewhere {
        key: "a".into(),
        by: By::Ci,
    };
    let failed = record(&[run("a", Fail, at)]);
    assert_eq!(
        standing(Some(&failed), Some(&ci), NOW),
        Here::FailsHereOnly {
            key: "a".into(),
            at,
            by: By::Ci
        }
    );
    // It passed here too: flaky, not this machine's alone.
    let both = record(&[run("a", Fail, at), run("a", Pass, at)]);
    assert_eq!(standing(Some(&both), Some(&ci), NOW), Here::Mixed);
    // A pass elsewhere of other code says nothing of this.
    let other = Elsewhere {
        key: "b".into(),
        by: By::AnotherMachine,
    };
    assert_eq!(standing(Some(&failed), Some(&other), NOW), Here::Unknown);
    let note = ready_note("test", &standing(Some(&failed), Some(&ci), NOW), NOW);
    assert_eq!(
        note.as_deref(),
        Some(
            "test passes in CI and failed here on the same files (1 min ago): this machine differs from CI; hushrun doctor says what it knows"
        )
    );
    let by_a_machine = Elsewhere {
        key: "a".into(),
        by: By::AnotherMachine,
    };
    let note = ready_note(
        "test",
        &standing(Some(&failed), Some(&by_a_machine), NOW),
        NOW,
    );
    assert!(
        note.as_deref()
            .is_some_and(|n| n.starts_with("test passed on another machine and failed here")),
        "{note:?}"
    );
}

// covers: C-175
#[test]
fn the_run_says_never_passed_once_for_each_version() {
    let mut said = Vec::new();
    let mut kept: Option<Record> = None;
    for (key, verdict) in [
        ("a", Fail),
        ("a", Fail),
        ("b", Fail),
        ("b", Fail),
        ("c", Fail),
        ("c", Pass),
        ("d", Fail),
    ] {
        let new = run(key, verdict, NOW);
        let mut after = kept.clone().unwrap_or_else(|| Record::new(&name()));
        after.runs.push(new.clone());
        said.push(run_note(kept.as_ref(), &after, &new, NOW));
        kept = Some(after);
    }
    assert_eq!(
        said,
        vec![
            None,
            None,
            Some(
                "; test has failed here 3 times on 2 versions of the code and never passed here"
                    .to_string()
            ),
            None,
            Some(
                "; test has failed here 5 times on 3 versions of the code and never passed here"
                    .to_string()
            ),
            None,
            None,
        ]
    );
}

// covers: C-175
#[test]
fn doctor_says_when_a_check_never_passed_here() {
    let never = record(&[
        run("a", Fail, NOW - 2 * DAY),
        run("a", Fail, NOW),
        run("b", Fail, NOW),
        run("b", Fail, NOW),
    ]);
    let here = standing(Some(&never), None, NOW);
    assert_eq!(
        doctor_line("test", &here).as_deref(),
        Some("test: never passed on this machine (4 runs since 2026-11-29)")
    );
    assert_eq!(doctor_line("test", &Here::Mixed), None);
}

// covers: C-175
#[test]
fn a_record_keeps_the_newest_twenty_runs_of_thirty_days_written_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let name = name();
    let (before, _) = keep(
        dir.path(),
        &name,
        run("old", Fail, NOW - 31 * DAY),
        NOW - 31 * DAY,
    )
    .expect("kept");
    assert!(before.is_none());
    for i in 0..25 {
        keep(
            dir.path(),
            &name,
            run(&format!("k{i}"), Pass, NOW + i),
            NOW + i,
        )
        .expect("kept");
    }
    let record = read(dir.path(), &name).expect("a record");
    assert_eq!(record.runs.len(), MOST_RUNS);
    assert_eq!(record.runs.first().map(|r| r.key.as_str()), Some("k5"));
    assert_eq!(record.runs.last().map(|r| r.key.as_str()), Some("k24"));
    // Written whole: no temporary file is left, and the file is the record's id.
    let files: Vec<String> = std::fs::read_dir(dir.path())
        .expect("dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let mut files = files;
    files.sort();
    assert_eq!(
        files,
        vec![format!("{}.json", name.id()), "checks.lock".into()]
    );
    // Another check's record by the same id is none of this one's.
    let other = Name {
        check: "lint".into(),
        ..name.clone()
    };
    std::fs::copy(
        dir.path().join(format!("{}.json", name.id())),
        dir.path().join(format!("{}.json", other.id())),
    )
    .expect("copy");
    assert!(read(dir.path(), &other).is_none());
    assert_eq!(all(dir.path(), Some("github.com/acme/shop")).len(), 1);
    assert!(all(dir.path(), Some("github.com/acme/other")).is_empty());
}

// covers: C-175
#[test]
fn a_record_cut_short_reads_as_unknown_and_the_next_run_starts_it_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let name = name();
    for key in ["a", "a", "b"] {
        keep(dir.path(), &name, run(key, Fail, NOW), NOW).expect("kept");
    }
    let path = dir.path().join(format!("{}.json", name.id()));
    let bytes = std::fs::read(&path).expect("read");
    std::fs::write(&path, &bytes[..bytes.len() / 2]).expect("cut");
    let record = read(dir.path(), &name);
    assert!(record.is_none());
    assert_eq!(standing(record.as_ref(), None, NOW), Here::Unknown);
    let (before, after) = keep(dir.path(), &name, run("c", Fail, NOW), NOW).expect("kept");
    assert!(before.is_none());
    assert_eq!(after.runs.len(), 1);
}

// covers: C-175
#[test]
fn two_runs_at_once_keep_both() {
    let dir = tempfile::tempdir().expect("tempdir");
    let threads = 16;
    let each = 1;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|t| {
            let dir = dir.path().to_path_buf();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                for i in 0..each {
                    keep(&dir, &name(), run(&format!("t{t}-{i}"), Fail, NOW), NOW).expect("kept");
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("thread");
    }
    let record = read(dir.path(), &name()).expect("a record");
    let keys: BTreeSet<&str> = record.runs.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys.len(), threads * each, "{keys:?}");
}

// covers: C-176
#[test]
fn why_says_what_changed_since_the_last_pass_and_what_a_scope_could_leave_out() {
    // Not a repository: what its files would say of readers is unknown, so every reader counts.
    let dir = tempfile::tempdir().expect("a folder");
    let root = dir.path();
    let command = vec!["cargo".to_string(), "test".to_string()];
    let readme = vec!["README.md".to_string()];
    assert_eq!(
        why_line(
            "test",
            Tense::Ran,
            &command,
            Some(&readme),
            "2 min ago",
            root
        ),
        "test ran: only README.md changed since it last passed here. Nothing hushrun can read says test reads it; a scope that leaves it out would have skipped this run: hushrun init leaves documentation out"
    );
    let docs = vec!["CHANGELOG.md".to_string(), "docs/guide.md".to_string()];
    assert_eq!(
        why_line(
            "test",
            Tense::Runs,
            &command,
            Some(&docs),
            "2 min ago",
            root
        ),
        "test runs: only CHANGELOG.md and docs/guide.md changed since it last passed here. Nothing hushrun can read says test reads them; a scope that leaves them out would skip it: hushrun init leaves documentation out"
    );
    // A tool that reads prose, or a file the command names, reads it.
    let dprint = vec!["dprint".to_string(), "check".to_string()];
    assert_eq!(
        why_line("fmt", Tense::Ran, &dprint, Some(&readme), "2 min ago", root),
        "fmt ran: only README.md changed since it last passed here"
    );
    let named = vec!["./check-links".to_string(), "README.md".to_string()];
    assert!(!why_line("links", Tense::Ran, &named, Some(&readme), "now", root).contains("Nothing"));
    // Code changed: no word of a scope.
    let code = vec!["README.md".to_string(), "src/lib.rs".to_string()];
    assert_eq!(
        why_line("test", Tense::Ran, &command, Some(&code), "2 min ago", root),
        "test ran: only README.md and src/lib.rs changed since it last passed here"
    );
    let many: Vec<String> = (0..5).map(|i| format!("src/{i}.rs")).collect();
    assert_eq!(
        why_line(
            "test",
            Tense::Runs,
            &command,
            Some(&many),
            "2 min ago",
            root
        ),
        "test runs: 5 of its files changed since it last passed here, src/0.rs, src/1.rs and src/2.rs among them"
    );
    // When git can't say, as when the old tree was pruned: less, and nothing wrong.
    assert_eq!(
        why_line("test", Tense::Ran, &command, None, "2 h ago", root),
        "test ran: its files changed since it last passed here, 2 h ago"
    );
}

/// \[ADR 0176\] \[ADR 0181\] `why`'s documentation and its readers are init's, by the same
/// functions: what init leaves out, and only that, is what the sentence says a scope could leave
/// out, and a command init would run under a scope of every file reads it.
// covers: C-176
#[test]
fn why_takes_inits_documentation_and_readers() {
    let dir = tempfile::tempdir().expect("a folder");
    let root = dir.path();
    let command = vec!["cargo".to_string(), "test".to_string()];
    let says = |changed: &str, command: &[String]| {
        why_line(
            "test",
            Tense::Ran,
            command,
            Some(&[changed.to_string()]),
            "now",
            root,
        )
    };
    // Documentation init leaves out.
    for changed in [
        "AUTHORS",
        "CONTRIBUTORS.md",
        "notes.txt",
        "PATENTS",
        "LICENSE-APACHE",
        "guide.rst",
        "docs/adr/0001.md",
    ] {
        assert!(
            says(changed, &command).contains("Nothing hushrun can read says test reads it"),
            "{changed}: {}",
            says(changed, &command)
        );
    }
    // What init leaves in: the file it writes for agents, a text file a build reads by its
    // place, a crate's own README, code and data.
    for changed in [
        "AGENTS.md",
        "requirements.txt",
        "CMakeLists.txt",
        "crates/x/README.md",
        "src/lib.rs",
        "package.json",
    ] {
        assert!(
            !says(changed, &command).contains("Nothing"),
            "{changed}: {}",
            says(changed, &command)
        );
    }
    // A tool init runs under a scope of every file reads it.
    for reader in ["rumdl check", "proselint .", "npx markdown-link-check"] {
        let reader: Vec<String> = reader.split(' ').map(str::to_string).collect();
        assert!(
            !says("README.md", &reader).contains("Nothing"),
            "{reader:?}"
        );
    }
}

// covers: C-194
#[test]
fn what_a_server_said_of_a_checks_time_is_read_for_thirty_days_and_for_that_server_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dir = dir.path();
    let base = "https://hushrun.example/o/acme";
    let repository = "github.com/acme/shop";
    let told = |check: &str, now: i64| told_duration(dir, base, repository, check, now);
    assert_eq!(told("test", NOW), None);
    let figures = [("test".to_string(), 217_000), ("fmt".to_string(), 900)];
    tell(dir, base, repository, &figures, NOW).expect("kept");
    assert_eq!(told("test", NOW), Some(217_000));
    assert_eq!(told("fmt", NOW + 29 * DAY), Some(900));
    // Time is read when it is: a figure said 30 days ago says nothing.
    assert_eq!(told("test", NOW + 30 * DAY), None);
    // Another server's, or another repository's, says nothing of this one; ids keep no case.
    let other = "https://other.example/o/acme";
    assert_eq!(told_duration(dir, other, repository, "test", NOW), None);
    assert_eq!(
        told_duration(dir, base, "github.com/acme/api", "test", NOW),
        None
    );
    assert_eq!(
        told_duration(dir, base, "github.com/Acme/Shop", "test", NOW),
        Some(217_000)
    );
    // A newer figure replaces the older; the others stay.
    let newer = [("test".to_string(), 200_000)];
    tell(dir, base, repository, &newer, NOW + DAY).expect("kept");
    assert_eq!(told("test", NOW + DAY), Some(200_000));
    assert_eq!(told("fmt", NOW + DAY), Some(900));
    // It is no check's record: doctor and why read past it.
    assert!(all(dir, Some(repository)).is_empty());
}

// covers: C-201
#[test]
fn what_was_heard_of_a_server_is_read_in_its_time_and_written_only_when_it_changed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dir = dir.path();
    let base = "https://hushrun.example/o/acme";
    let hour = 60 * 60 * 1000;
    assert_eq!(answer_here(dir, base, NOW), None);
    // Nothing answered: nothing is written.
    hear(dir, base, None, NOW).expect("kept");
    assert_eq!(answer_here(dir, base, NOW), None);
    // A sandbox's first request took 1.2 s.
    hear(dir, base, Some(1200), NOW).expect("kept");
    assert_eq!(answer_here(dir, base, NOW), Some(1200));
    let path = path_of(dir, &heard_id(base));
    let written = std::fs::read(&path).expect("written");
    // An answer within a quarter of the one kept changes nothing written.
    hear(dir, base, Some(1000), NOW + 1000).expect("kept");
    assert_eq!(std::fs::read(&path).expect("read"), written);
    // A quarter faster, or an hour later, it is written.
    hear(dir, base, Some(800), NOW + 2000).expect("kept");
    assert_eq!(answer_here(dir, base, NOW + 2000), Some(800));
    hear(dir, base, Some(790), NOW + 2000 + hour).expect("kept");
    assert_eq!(answer_here(dir, base, NOW + 2000 + hour), Some(790));
    // Time is read when it is: an answer's time counts a day.
    let then = NOW + 2000 + hour;
    assert_eq!(answer_here(dir, base, then + DAY - 1), Some(790));
    assert_eq!(answer_here(dir, base, then + DAY), None);
    // ADR 0202: nothing of sharing is kept; a field this hushrun doesn't know is read past.
    let text = String::from_utf8(std::fs::read(&path).expect("read")).expect("utf-8");
    assert!(!text.contains("sharing"), "{text}");
    let with_sharing = text.replacen('{', r#"{"sharing":{"on":true,"at":1},"#, 1);
    std::fs::write(&path, with_sharing).expect("write");
    assert_eq!(answer_here(dir, base, then), Some(790));
    // Another server's says nothing of this one; it is no check's record.
    assert_eq!(answer_here(dir, "https://other.example/o/acme", NOW), None);
    assert!(all(dir, None).is_empty());
}
