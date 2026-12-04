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
    /// \[ADR 0190\] Each result that ended without the backend taking it, whoever's run left it,
    /// with what came of it in a line's words: what this flush settled, and what earlier ones
    /// settled that nobody was told yet. Told once printed ([`told`]).
    pub outcomes: Vec<(crate::outbox::Entry, String)>,
}

/// Sends what the outbox holds for the backend `hushrun run` records to here, and prints
/// nothing.
pub fn send(global: &GlobalOpts) -> Flushed {
    let root = repository_root(global);
    let mut outcomes = Vec::new();
    let flushed = match Backend::select(root.as_deref()) {
        Ok(Selection::On(backend)) => {
            let flushed =
                backend.flush_waiting(&mut |entry| crate::cmd::wrap::as_it_ran(global, entry));
            // \[ADR 0190\] What this flush settled so, then what earlier ones left untold.
            let org = backend.org().unwrap_or_default();
            if let Some(dir) = crate::outbox::directory() {
                let settled = flushed
                    .as_ref()
                    .map(|f| f.settled.clone())
                    .unwrap_or_default();
                let base = settled.first().map(|entry| entry.base.clone());
                let mut seen: Vec<(String, String)> = Vec::new();
                for entry in settled
                    .into_iter()
                    .chain(crate::outbox::untold(&dir, &|entry| {
                        base.as_deref().is_none_or(|base| entry.base == base)
                    }))
                {
                    let id = (entry.key.clone(), entry.base.clone());
                    if seen.contains(&id) {
                        continue;
                    }
                    seen.push(id);
                    let line = crate::results::outcome_line(&entry, &org);
                    outcomes.push((entry, line));
                }
            }
            flushed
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
        outcomes,
    }
}

/// \[ADR 0190\] Prints what a flush did, `hushrun: ` and its line, then each result that ended
/// without the backend taking it, by check, and marks those told once printed.
pub fn print(flushed: &Flushed) {
    eprintln!("hushrun: {}", said(flushed));
    for (entry, line) in &flushed.outcomes {
        eprintln!("hushrun: {}: {line}", entry.result.check);
    }
    told(flushed);
}

/// \[ADR 0190\] Marks told each result of `flushed` that ended without the backend taking it.
pub fn told(flushed: &Flushed) {
    if let Some(dir) = crate::outbox::directory() {
        let printed: Vec<_> = flushed
            .outcomes
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect();
        crate::outbox::told(&dir, &printed);
    }
}

pub fn run(global: &GlobalOpts, args: &FlushArgs) -> CmdResult {
    if args.detached {
        left_behind(global, args);
        return Ok(Exit::Ok);
    }
    let flushed = send(global);
    if global.format == Format::Json {
        let outcomes: Vec<serde_json::Value> = flushed
            .outcomes
            .iter()
            .map(|(entry, line)| {
                serde_json::json!({
                    "check": entry.result.check,
                    "state": entry.state,
                    "why": line,
                })
            })
            .collect();
        output::print_json(&serde_json::json!({
            "schema": "hushrun.flush/v1",
            "sent": flushed.sent,
            "refused": flushed.refused,
            "expired": flushed.expired,
            "waiting": flushed.waiting,
            "dropped": flushed.dropped,
            "outcomes": outcomes,
        }))?;
        told(&flushed);
        return Ok(Exit::Ok);
    }
    if global.quiet == 0 {
        print(&flushed);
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
