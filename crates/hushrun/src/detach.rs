//! \[ADR 0172\] What a run leaves to a process of its own (C-172), so that hushrun's requests
//! aren't between a person and COMMAND: the refresh of this machine's own pass (C-171), the
//! flush of the outbox (C-143), and the check and record of a run that just ended.
//!
//! [`mode`] alone says whether a run may leave work behind, and every caller asks it. It is
//! [`Mode::Detached`] only where a process that outlives the run is known to finish: on a
//! person's machine, Linux or macOS, outside CI. In CI everything is done before the run reports,
//! as it was. In a hosted platform's sandbox, where nothing says whether a process left behind
//! outlives the tool call that started it, and on Windows, where a job object ends it with its
//! parent, the run does its work itself, unless `HUSHRUN_DETACH=on` says the sandbox keeps such
//! a process. `HUSHRUN_DETACH=off` keeps everything in the run anywhere.
//!
//! The process left behind is `hushrun flush --detached`: it holds none of the run's output, is
//! in a process group of its own, and ends itself after [`MOST`]. What it doesn't finish stays in
//! the outbox, in its own state, for the next `hushrun run`, `hushrun ready` or `hushrun flush`
//! (C-143): nothing is known only to the process.

use std::process::{Command, Stdio};
use std::time::Duration;

use hushrun_ci::Env;
use hushrun_ci::platforms::Kind;

use crate::cli::GlobalOpts;

/// The variable that says whether a run leaves work to a process of its own: `on` or `off`.
pub const VARIABLE: &str = "HUSHRUN_DETACH";

/// The longest a process left behind lives: its requests have the run's budget (L-4, 10 s) each
/// way, and a worktree's digest comes before them.
pub const MOST: Duration = Duration::from_secs(30);

/// Whether a run may leave work to a process of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A process left behind finishes here.
    Detached,
    /// The run does all of its work before it ends.
    Synchronous,
}

/// What [`VARIABLE`] says, when it says `on` or `off`.
fn asked(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("on" | "1" | "true") => Some(true),
        Some("off" | "0" | "false") => Some(false),
        _ => None,
    }
}

/// The one decision: `in_ci`, the hosted `sandbox` this runs in if any, whether this is Windows,
/// and what [`VARIABLE`] holds.
pub fn decide(in_ci: bool, sandbox: Option<Kind>, windows: bool, variable: Option<&str>) -> Mode {
    // CI records before it reports, whatever a variable says; and on Windows a process left
    // behind ends with the job object of whoever started the run.
    if in_ci || windows {
        return Mode::Synchronous;
    }
    match (asked(variable), sandbox) {
        (Some(false), _) => Mode::Synchronous,
        (Some(true), _) => Mode::Detached,
        // Nothing says a hosted sandbox keeps a process past the tool call that started it.
        (None, Some(Kind::Platform)) => Mode::Synchronous,
        (None, _) => Mode::Detached,
    }
}

/// Whether this run records a skip before it returns (C-171). It doesn't when a process left
/// behind will, or when this is a hosted sandbox whose stop hook or `hushrun ready` will: the
/// pass is already on the server, and the skip only says how long it saved. `HUSHRUN_DETACH=off`
/// records it in the run, and CI always does.
pub fn holds_the_skip() -> bool {
    let env = Env::from_process();
    if hushrun_ci::in_ci(&env) || cfg!(windows) {
        return false;
    }
    match asked(hushrun_ci::var(VARIABLE).ok().as_deref()) {
        Some(false) => false,
        Some(true) => true,
        None => {
            mode() == Mode::Detached
                || hushrun_ci::sandbox(&env).is_some_and(|platform| platform.kind == Kind::Platform)
        }
    }
}

/// [`decide`] for this process.
pub fn mode() -> Mode {
    let env = Env::from_process();
    decide(
        hushrun_ci::in_ci(&env),
        hushrun_ci::sandbox(&env).map(|platform| platform.kind),
        cfg!(windows),
        hushrun_ci::var(VARIABLE).ok().as_deref(),
    )
}

/// Starts `hushrun flush --detached`, with `refresh` the keys whose own pass it asks the server
/// about, and returns at once: the process has no pipe of this one's, and a process group of its
/// own, so whoever waits for this run doesn't wait for it. Whether it started; a run never fails
/// for it, since what it would have done waits in the outbox.
pub fn start(global: &GlobalOpts, refresh: &[String]) -> bool {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if mode() != Mode::Detached {
        return false;
    }
    // One a run: what it leaves is in the outbox, which one process sends whole.
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = Command::new(exe);
    if let Some(repo) = &global.repo {
        cmd.arg("-C").arg(repo);
    }
    cmd.args(["--quiet", "flush", "--detached"]);
    for key in refresh {
        cmd.args(["--refresh", key]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    match cmd.spawn() {
        Ok(_) => true,
        Err(err) => {
            tracing::debug!("the work left for after the run didn't start: {err}");
            false
        }
    }
}

/// Ends this process after [`MOST`], whatever it is doing: called first by the process left
/// behind, so that none outlives its use.
pub fn bound() {
    std::thread::spawn(|| {
        std::thread::sleep(MOST);
        std::process::exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: C-172
    #[test]
    fn work_is_left_behind_only_where_a_process_left_behind_finishes() {
        use Mode::{Detached, Synchronous};
        // A person's machine, and an agent on one.
        assert_eq!(decide(false, None, false, None), Detached);
        assert_eq!(decide(false, Some(Kind::Agent), false, None), Detached);
        // A hosted sandbox only when it says so.
        assert_eq!(
            decide(false, Some(Kind::Platform), false, None),
            Synchronous
        );
        assert_eq!(
            decide(false, Some(Kind::Platform), false, Some("on")),
            Detached
        );
        assert_eq!(decide(false, None, false, Some("off")), Synchronous);
        // Never in CI, never on Windows, whatever the variable says.
        for variable in [None, Some("on"), Some("off")] {
            assert_eq!(decide(true, None, false, variable), Synchronous);
            assert_eq!(decide(false, None, true, variable), Synchronous);
        }
        // A value hushrun doesn't know is no value.
        assert_eq!(decide(false, None, false, Some("maybe")), Detached);
        assert_eq!(
            decide(false, Some(Kind::Platform), false, Some("")),
            Synchronous
        );
    }
}
