//! \[ADR 0142\] `hushrun flush` (C-143): sends what the outbox holds for the backend `hushrun run`
//! records to here, and says what it did. Run at the end of an agent's session, by the hooks
//! `hushrun init` writes, so what a session passed reaches the backend before the sandbox goes.

use crate::cli::{FetchArgs, FlushArgs, GlobalOpts};
use crate::cmd::login::repository_root;
use crate::exit::{CmdResult, Exit};
use crate::output::{self, Format};
use crate::results::{Backend, Selection};

/// `1 result`, `3 results`.
pub fn results(n: usize) -> String {
    if n == 1 {
        "1 result".to_string()
    } else {
        format!("{n} results")
    }
}

/// What a flush did: what the backend took, refused or gave up on, and how many still wait.
#[derive(Debug, Default)]
pub struct Flushed {
    pub sent: usize,
    pub refused: usize,
    pub expired: usize,
    pub waiting: usize,
    /// \[ADR 0173\] Results of runs whose files changed while they ran, or right after.
    pub dropped: usize,
}

/// Sends what the outbox holds for the backend `hushrun run` records to here, and prints
/// nothing.
pub fn send(global: &GlobalOpts) -> Flushed {
    let root = repository_root(global);
    let flushed = match Backend::select(root.as_deref()) {
        Ok(Selection::On(backend)) => {
            backend.flush_waiting(&mut |entry| crate::cmd::wrap::as_it_ran(global, entry))
        }
        _ => None,
    };
    let waiting = crate::outbox::directory()
        .map(|dir| {
            crate::outbox::entries(&dir)
                .iter()
                .filter(|entry| {
                    matches!(
                        crate::outbox::decide(
                            entry.state,
                            entry.created_at,
                            crate::outbox::now_ms(),
                            None,
                        ),
                        crate::outbox::State::Pending | crate::outbox::State::Ran
                    )
                })
                .count()
        })
        .unwrap_or(0);
    let flushed = flushed.unwrap_or_default();
    Flushed {
        sent: flushed.sent,
        refused: flushed.refused,
        expired: flushed.expired,
        waiting,
        dropped: flushed.dropped,
    }
}

pub fn run(global: &GlobalOpts, args: &FlushArgs) -> CmdResult {
    if args.detached {
        left_behind(global, args);
        return Ok(Exit::Ok);
    }
    let flushed = send(global);
    if global.format == Format::Json {
        output::print_json(&serde_json::json!({
            "schema": "hushrun.flush/v1",
            "sent": flushed.sent,
            "refused": flushed.refused,
            "expired": flushed.expired,
            "waiting": flushed.waiting,
            "dropped": flushed.dropped,
        }))?;
        return Ok(Exit::Ok);
    }
    if global.quiet == 0 {
        eprintln!("hushrun: {}", said(&flushed));
    }
    Ok(Exit::Ok)
}

/// \[ADR 0172\] What the process a run left behind does (C-172), and says nothing of: it sends
/// what the outbox holds, then asks the server about each own pass the run skipped on (C-171).
/// It ends itself after [`crate::detach::MOST`]; what it leaves is in the outbox, for the next
/// flush.
fn left_behind(global: &GlobalOpts, args: &FlushArgs) {
    crate::detach::bound();
    let root = repository_root(global);
    let Ok(Selection::On(backend)) = Backend::select(root.as_deref()) else {
        return;
    };
    let _ = backend.flush(&mut |entry| crate::cmd::wrap::as_it_ran(global, entry));
    for key in &args.refresh {
        if let Ok(key) = hushrun_core::digest::Digest::from_hex(key) {
            backend.refresh_own_pass(&key);
        }
    }
}

/// What a flush did, as a line says it after `hushrun: `.
pub fn said(flushed: &Flushed) -> String {
    let mut parts = Vec::new();
    if flushed.sent > 0 {
        parts.push(format!("sent {}", results(flushed.sent)));
    }
    if flushed.refused > 0 {
        parts.push(format!(
            "{} refused by the backend",
            results(flushed.refused)
        ));
    }
    if flushed.expired > 0 {
        parts.push(format!(
            "{} given up after 7 days",
            results(flushed.expired)
        ));
    }
    if flushed.dropped > 0 {
        parts.push(format!(
            "{} not recorded: files changed while the check ran, or right after",
            results(flushed.dropped)
        ));
    }
    if flushed.waiting > 0 {
        parts.push(format!(
            "{} still waiting: the backend is out of reach, or they are for another",
            results(flushed.waiting)
        ));
    }
    if parts.is_empty() {
        "nothing waits to be sent".to_string()
    } else {
        parts.join("; ")
    }
}

/// \[ADR 0142\] `hushrun fetch [CHECK]...` (C-144): `hushrun ready`'s lookups of every check of
/// the worktree, each answer kept for 24 hours, then `hushrun build fetch` of the checks named.
/// What can't be fetched is a line, never a failure: the setup script goes on.
pub fn fetch(global: &GlobalOpts, args: &FetchArgs) -> CmdResult {
    crate::results::keep_fetched();
    let target = crate::cmd::ready::Target {
        snapshot: hushrun_vcs::Snapshot::Worktree,
        flag: Some("--worktree".to_string()),
        branch: None,
        scopes: None,
    };
    let checks = match crate::cmd::ready::evaluate(global, &target) {
        Ok(report) => Some(report.checks.len()),
        Err(failure) => {
            eprintln!("hushrun: fetch: no results: {:#}", failure.error);
            None
        }
    };
    let kept = crate::results::fetched_count();
    if let Some(checks) = checks {
        eprintln!(
            "hushrun: fetch: {kept} of {checks} checks have a newest result, kept here for 24 hours"
        );
    }
    // Compiled code: what build reuse fetches, where it shares.
    if let Err(failure) = crate::cmd::build::fetch_blocks(global, &args.checks) {
        eprintln!("hushrun: fetch: no compiled code: {:#}", failure.error);
    }
    Ok(Exit::Ok)
}
