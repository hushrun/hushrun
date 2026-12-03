//! `hushrun doctor`'s `hushrun.yaml` and `server` lines: what the file says, and where the
//! repository's events go, as [`App::events_place`] decides it. A repository that uses
//! `hushrun run` alone has neither a file nor a server, and nothing about that is wrong (C-22).

use hushrun_core::ledger_url::LedgerUrl;
use hushrun_core::policy::Policy;
use hushrun_ledger::Ledger;

use super::{Level, Report};
use crate::app::{App, Events};
use crate::context::Content;
use crate::results::Place;

/// The `hushrun.yaml` lines: the file's scopes, deploy and repository, and what it says that this
/// release reads past; or that there is none, which `hushrun run` doesn't need.
pub(super) fn policy<'c>(report: &mut Report, content: &'c Content) -> Option<&'c Policy> {
    let Some(policy) = content.policy.as_ref() else {
        report.add("hushrun.yaml", Level::Ok, NO_FILE);
        return None;
    };
    report.add(
        "hushrun.yaml",
        Level::Ok,
        format!(
            "{} scope(s), {}, repository {}{}",
            content.scopes.len(),
            match policy.deploy.as_ref().map(|d| d.branch.as_deref()) {
                Some(Some(branch)) => format!("deploys from {branch}"),
                Some(None) => "deploys".to_string(),
                None => "no deploy".to_string(),
            },
            policy.repository,
            policy.repository_from.note()
        ),
    );
    // \[ADR 0062\] What an older file says that this release reads past.
    for retired in &policy.retired {
        report.add("hushrun.yaml", Level::Warning, retired.notice(&policy.file));
    }
    Some(policy)
}

/// What the `hushrun.yaml` line says of a repository without one.
pub(super) const NO_FILE: &str = "none: one scope, every file";

/// The `server` line, and the repository's server opened when there is one to reach. A
/// repository that records no events says so, with where results go instead, and nothing more is
/// asked: no protocol, clock, signers or log.
pub(super) fn server(
    report: &mut Report,
    app: &App<'_>,
    policy: Option<&Policy>,
    remotes: &crate::moved::Remotes,
    results: Option<&Place>,
    off: Option<&str>,
) -> Option<(LedgerUrl, Box<dyn Ledger>)> {
    let url = match app.events_place(policy) {
        Events::None => {
            report.add("server", Level::Ok, no_events(results, off));
            return None;
        }
        Events::Misconfigured(failure) => {
            report.add("server", Level::Error, format!("{:#}", failure.error));
            return None;
        }
        Events::At(url) => url,
    };
    let ledger = match hushrun_ledger::open_with(&url, &app.ledger_options_for(&url, None)) {
        Ok(ledger) => ledger,
        Err(e) => {
            report.add(
                "server",
                Level::Error,
                format!("{:#}", crate::app::ledger_failure(e).error),
            );
            return None;
        }
    };
    match ledger.list_first("v1/", 1) {
        Ok(_) => {
            report.add("server", Level::Ok, format!("{url} is reachable"));
            if let Some(policy) = policy {
                super::protocol(report, app, &url, policy, remotes);
            }
            super::clock(report, &url, app);
            Some((url, ledger))
        }
        Err(e) => {
            report.add("server", Level::Error, format!("{url}: {e}"));
            None
        }
    }
}

/// The `server` line of a repository that records no events: where its results go instead.
fn no_events(results: Option<&Place>, off: Option<&str>) -> String {
    let place = match results {
        Some(Place::Directory { .. }) => "this machine only".to_string(),
        Some(Place::Server { base, .. }) => base.clone(),
        None => format!("off ({})", off.unwrap_or("results are off")),
    };
    format!("none: this repository records no events (no repository_url); results: {place}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::Local;

    // covers: C-17, C-22
    #[test]
    fn a_repository_that_records_no_events_says_where_results_go() {
        let dir = Place::Directory {
            dir: "/tmp/r".into(),
            local: Local::Unnamed,
        };
        assert_eq!(
            no_events(Some(&dir), None),
            "none: this repository records no events (no repository_url); results: this machine only"
        );
        assert_eq!(
            no_events(None, Some("results are off: HUSHRUN_BACKEND is empty")),
            "none: this repository records no events (no repository_url); results: off (results are off: HUSHRUN_BACKEND is empty)"
        );
    }
}
