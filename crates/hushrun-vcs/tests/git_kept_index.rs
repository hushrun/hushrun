//! \[ADR 0184\] A worktree digest starts from the index the last one kept. The kept index is one
//! slot per process, so this test has a binary of its own: another test digesting another
//! repository at the same time would take the slot, and the second digest here would copy the
//! real index again.

use std::path::Path;

use hushrun_testkit::git;
use hushrun_vcs::git::{Git, ReaderChoice};
use hushrun_vcs::{Options, Snapshot, Vcs, digest_scopes};

fn digest(vcs: &dyn Vcs, at: &Snapshot) -> Result<String, hushrun_vcs::Error> {
    let scopes = hushrun_core::scope::Scopes::default_scope(Vec::new());
    let selected: Vec<_> = scopes.iter().collect();
    let listing = vcs.list(at)?;
    let run = digest_scopes(vcs, &listing, &scopes, &selected, false)?;
    Ok(run.scopes[0].digest.to_string())
}

fn open(dir: &Path, reader: ReaderChoice) -> Git {
    Git::open(
        dir,
        Options {
            git_reader: reader,
            ..Options::default()
        },
    )
    .unwrap()
}

fn write(dir: &Path, path: &str, bytes: &[u8]) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

// covers: D-10
#[test]
fn a_second_worktree_digest_starts_from_the_firsts_index_and_agrees_with_a_fresh_one() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git::init(repo, "sha1");
    write(repo, "a.txt", b"one\n");
    write(repo, "b.txt", b"bee\n");
    write(repo, "gone.txt", b"gone\n");
    git::commit_all(repo, "one");
    // Dirty: an edit, a new file and a file removed, which the real index knows nothing of.
    write(repo, "a.txt", b"two\n");
    write(repo, "new.txt", b"new\n");
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    let vcs = open(repo, ReaderChoice::Auto);
    let first = digest(&vcs, &Snapshot::Worktree).unwrap();
    let fresh = |vcs: &Git| {
        hushrun_vcs::git::forget_kept_index();
        digest(vcs, &Snapshot::Worktree).unwrap()
    };
    // Nothing changed: the second digest starts from the first's index, and says the same.
    let reused = hushrun_vcs::git::kept_index_reuses();
    let again = digest(&vcs, &Snapshot::Worktree).unwrap();
    assert!(hushrun_vcs::git::kept_index_reuses() > reused);
    assert_eq!(again, first);
    // What COMMAND changes shows in the second digest as in a fresh one: an edit of the same
    // size right after the first digest, a file it makes, one it removes.
    write(repo, "a.txt", b"six\n");
    write(repo, "made.txt", b"made\n");
    std::fs::remove_file(repo.join("new.txt")).unwrap();
    let reused = hushrun_vcs::git::kept_index_reuses();
    let after = digest(&vcs, &Snapshot::Worktree).unwrap();
    assert!(hushrun_vcs::git::kept_index_reuses() > reused);
    assert_ne!(after, first);
    assert_eq!(after, fresh(&vcs));
}
