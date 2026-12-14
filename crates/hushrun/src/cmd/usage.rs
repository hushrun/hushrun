//! `hushrun repository usage` (C-19, ADR 0032): the org's plan and this period's recorded checks
//! on the server `hushrun run` records results to here (C-11), against what the plan includes
//! and its limit, with this repository's share, and what it recorded for free, outside the plan;
//! \[ADR 0210\] and, from a server that prices by team size, the people the plan counts, what
//! skips saved this period, and whether watch mode is on. It asks `GET {base}/v0/usage` (C-12),
//! with the credential `hushrun run` sends there (C-13), and nothing else.

use std::fmt::Write as _;

use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::App;
use crate::cmd::login::repository_root;
use crate::cmd::token::{now, when};
use crate::cmd::whoami::{named, named_by_key};
use crate::exit::{CmdResult, Exit, Failure};
use crate::output::{self, Format};
use crate::results::{Backend, Place, Selection, Usage};

const SCHEMA: &str = "hushrun.repository.usage/v1";

/// `GET {base}/v0/usage`'s answer (C-12). Only `used` is sure to be there: `included` and
/// `limit` are null for a plan without them, and a server may leave out what it doesn't track.
#[derive(Debug, Clone, Deserialize, Serialize)]
struct Answer {
    #[serde(default)]
    org: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    plan_name: Option<String>,
    #[serde(default)]
    period_start: Option<String>,
    #[serde(default)]
    period_end: Option<String>,
    used: u64,
    #[serde(default)]
    included: Option<u64>,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    overage: Option<u64>,
    #[serde(default)]
    overage_cents: Option<u64>,
    #[serde(default)]
    state: Option<String>,
    /// Each repository's checks this period, most first; `""` for checks without one.
    #[serde(default)]
    repositories: Option<Vec<Share>>,
    /// What open source repositories recorded for free this period, most first: in no other
    /// number here. A server from before the field leaves it out.
    #[serde(default)]
    free: Option<Vec<Share>>,
    #[serde(default)]
    dashboard: Option<String>,
    /// The org's shared store of build blocks (B-25): what it holds of its allowance. `null` for
    /// an org that never shared and holds nothing; a server from before the field leaves it out.
    #[serde(default)]
    shared_store: Option<SharedStore>,
    /// \[ADR 0210\] The people the plan counts: a server that prices by team size sends it.
    #[serde(default)]
    people: Option<People>,
    /// \[ADR 0210\] What skips saved this period, and what watch mode says they would have.
    #[serde(default)]
    savings: Option<Savings>,
    /// \[ADR 0210\] Whether watch mode is on for this repository, or the org.
    #[serde(default)]
    watching: Option<Watching>,
}

/// \[ADR 0210\] `people` in the usage answer: who used hushrun in the org lately, against the
/// plan's size. A server's `members` is left out: it names people.
#[derive(Debug, Clone, Deserialize, Serialize)]
struct People {
    /// The people active in the last `window_days`.
    active: u64,
    #[serde(default)]
    window_days: Option<u64>,
    /// Only public repositories recorded checks lately, so no one counts.
    #[serde(default)]
    public_only: bool,
    /// The plan that fits `active`.
    #[serde(default)]
    required_plan: Option<String>,
    /// The most people the plan is for; null for no most.
    #[serde(default)]
    plan_people_max: Option<u64>,
    /// The most before the org's admins are emailed; null for no most.
    #[serde(default)]
    grace_max: Option<u64>,
    /// `ok`, `grace` (over the plan's size, within its room) or `over`.
    #[serde(default)]
    state: Option<String>,
}

/// \[ADR 0210\] What skips saved, or would have, this period.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
struct Saved {
    #[serde(default)]
    checks: u64,
    /// The time the skipped checks took when they ran.
    #[serde(default)]
    saved_ms: u64,
    /// Of it, in CI.
    #[serde(default)]
    ci_saved_ms: u64,
}

/// \[ADR 0210\] `savings` in the usage answer.
#[derive(Debug, Clone, Deserialize, Serialize)]
struct Savings {
    #[serde(default)]
    skipped: Saved,
    /// What watch mode says skips would have saved.
    #[serde(default)]
    would_skip: Saved,
    /// The runner's price a minute, in millionths of a dollar.
    #[serde(default)]
    runner_price_microdollars: Option<u64>,
    /// The price is the server's default, not one the org set.
    #[serde(default)]
    runner_price_is_default: bool,
    #[serde(default)]
    ci_saved_cents: Option<u64>,
    #[serde(default)]
    would_ci_saved_cents: Option<u64>,
}

/// \[ADR 0210\] `watching` in the usage answer.
#[derive(Debug, Clone, Deserialize, Serialize)]
struct Watching {
    watching: bool,
    /// The repository it is about; null for the org.
    #[serde(default)]
    repository: Option<String>,
    /// Why: `trial` or `admin`, when the server says.
    #[serde(default)]
    reason: Option<String>,
    /// When it ends, RFC 3339, when it does.
    #[serde(default)]
    until: Option<String>,
}

/// `shared_store` in the usage answer: bytes held, of the allowance in force, and, when a smaller
/// allowance is coming and the store holds more than it, `trimming` and the day it starts.
#[derive(Debug, Clone, Deserialize, Serialize)]
struct SharedStore {
    #[serde(default)]
    held_bytes: u64,
    #[serde(default)]
    allowance_bytes: u64,
    /// What plan, contract and bonus give today: the allowance from `smaller_from` on.
    #[serde(default)]
    today_bytes: Option<u64>,
    /// The day the allowance in force falls to `today_bytes`, when it will (`YYYY-MM-DD`).
    #[serde(default)]
    smaller_from: Option<String>,
    /// `ok`, `over` (more than the allowance, being brought down) or `trimming`.
    #[serde(default)]
    state: Option<String>,
    /// Whether the org shares: `off`, `observe` or `on`.
    #[serde(default)]
    sharing: Option<String>,
    /// Why the allowance is 0, in `open`'s word, when the server says: the plan includes no
    /// shared store, or sets its storage by contract alone and none is set yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<hushrun_core::blocks::OffReason>,
}

impl SharedStore {
    /// The line `hushrun repository usage` writes: `3.2 GB held, of 10 GB`, and why it shrinks.
    /// With no allowance there is nothing to hold it against: the line says why there is none,
    /// in the server's word when it gave one, never `0 of 0`.
    fn line(&self) -> String {
        use hushrun_core::blocks::OffReason;
        let size = crate::cmd::build::size;
        let held = match self.held_bytes {
            0 => "nothing held".to_string(),
            bytes => format!("{} held", size(bytes)),
        };
        let mut line = match (self.allowance_bytes, self.reason) {
            (0, Some(OffReason::Contract)) => {
                format!("{held}: the plan sets its storage by contract, and none is set yet")
            }
            (0, Some(OffReason::Plan)) => format!("{held}: the plan includes no shared storage"),
            (0, Some(OffReason::Unknown) | None) => format!("{held}: no storage is set for it"),
            (allowance, _) => format!("{} held, of {}", size(self.held_bytes), size(allowance)),
        };
        match (self.state.as_deref(), self.today_bytes, &self.smaller_from) {
            (Some("trimming"), Some(today), Some(from)) => {
                let _ = write!(line, ": being trimmed to {} from {from}", size(today));
            }
            (Some("trimming"), _, _) => line.push_str(": being trimmed"),
            (Some("over"), _, _) => line.push_str(": over, and being brought down"),
            _ => {}
        }
        line
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Share {
    #[serde(default)]
    repository: String,
    checks: u64,
}

impl Answer {
    /// The checks of `repository` this period.
    fn share(&self, repository: &str) -> u64 {
        checks_of(self.repositories.as_deref(), repository)
    }

    /// What `repository` recorded for free this period.
    fn free_share(&self, repository: &str) -> u64 {
        checks_of(self.free.as_deref(), repository)
    }

    /// What the org's repositories recorded for free this period.
    fn free_total(&self) -> u64 {
        self.free.iter().flatten().map(|share| share.checks).sum()
    }
}

/// The checks of `repository` in `shares`: its entries, ignoring case, as hosts and GitHub's names
/// do.
fn checks_of(shares: Option<&[Share]>, repository: &str) -> u64 {
    shares
        .unwrap_or_default()
        .iter()
        .filter(|share| share.repository.eq_ignore_ascii_case(repository))
        .map(|share| share.checks)
        .sum()
}

/// What the command found.
struct Report {
    /// Where results go; `None` when they are off, and why.
    place: Option<Place>,
    off: Option<String>,
    /// This repository, as `hushrun run`'s results name it (C-10).
    repository: Option<String>,
    /// The server's answer, when it reports usage.
    usage: Option<Answer>,
    /// The status of a server that doesn't report usage: 404 or 405.
    unreported: Option<u16>,
}

pub fn run(app: &App<'_>) -> CmdResult {
    let global = app.global;
    let repository = crate::cmd::wrap::results_repository(global);
    let mut report = Report {
        place: None,
        off: None,
        repository,
        usage: None,
        unreported: None,
    };
    // Results off: nothing is recorded, so nothing is metered, as `whoami` says.
    let backend = match Backend::select(repository_root(global).as_deref()) {
        Ok(Selection::On(backend)) => backend,
        Ok(Selection::Off(off)) => {
            report.off = Some(off.reason().to_string());
            return finish(app, &report);
        }
        Err(err) => {
            report.off = Some(format!("{err:#}"));
            return finish(app, &report);
        }
    };
    let place = backend.place();
    let answer = backend
        .usage(report.repository.as_deref())
        .map_err(|err| Failure::new(Exit::Ledger, err))?;
    match answer {
        Usage::Directory => {}
        Usage::Unreported(status) => report.unreported = Some(status),
        Usage::Reported(value) => {
            let base = match &place {
                Place::Server { base, .. } => base.as_str(),
                Place::Directory { .. } => "",
            };
            let usage: Answer = serde_json::from_value(value).map_err(|e| {
                Failure::new(
                    Exit::Ledger,
                    anyhow!("{base}: GET {base}/v0/usage didn't answer the org's usage: {e}"),
                )
            })?;
            report.usage = Some(usage);
        }
    }
    report.place = Some(place);
    finish(app, &report)
}

fn finish(app: &App<'_>, report: &Report) -> CmdResult {
    match app.global.format {
        Format::Json => output::print_json(&json_of(report))?,
        _ => output::print(&text(report, now(app.global)))?,
    }
    Ok(Exit::Ok)
}

fn text(report: &Report, now: i64) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<11}{value}");
    };
    let Some(place) = &report.place else {
        line(
            "backend",
            format!(
                "none: results are off ({})",
                report.off.as_deref().unwrap_or("?")
            ),
        );
        line(
            "usage",
            "nothing is recorded, so nothing is metered".to_string(),
        );
        return out;
    };
    let (base, named_by) = match place {
        Place::Directory { dir, local } => {
            line(
                "backend",
                format!("this machine only, in {}", dir.display()),
            );
            line(
                "usage",
                match local.org() {
                    // \[ADR 0067\] The repository names an org, and nobody here is signed in to it.
                    Some(org) => format!(
                        "results stay on this machine, so nothing is metered: hushrun login shares them with {org}, whose plan then counts them"
                    ),
                    None => "results stay on this machine, so nothing is metered".to_string(),
                },
            );
            return out;
        }
        Place::Server { base, named_by, .. } => (base, *named_by),
    };
    line("backend", format!("{base} ({})", named(named_by)));
    let Some(usage) = &report.usage else {
        line(
            "usage",
            format!(
                "this server doesn't report usage: GET {base}/v0/usage answered {}",
                report.unreported.unwrap_or(404)
            ),
        );
        return out;
    };
    if let Some(org) = usage.org.clone().or_else(|| crate::hosted::org_of(base)) {
        line("org", org);
    }
    if let Some(plan) = usage.plan_name.as_ref().or(usage.plan.as_ref()) {
        line(
            "plan",
            match &usage.people {
                Some(people) => format!("{plan} · {}", people_words(people)),
                None => plan.clone(),
            },
        );
    }
    match (&usage.period_start, &usage.period_end) {
        (Some(start), Some(end)) => line("period", format!("{} to {}", utc(start), when(end, now))),
        (None, Some(end)) => line("period", format!("until {}", when(end, now))),
        (Some(start), None) => line("period", format!("since {}", utc(start))),
        (None, None) => {}
    }
    line(
        "checks",
        match usage.included {
            Some(included) => format!(
                "{} recorded, of {} included",
                thousands(usage.used),
                thousands(included)
            ),
            None => format!("{} recorded", thousands(usage.used)),
        },
    );
    // \[ADR 0210\] Only from a server that has a limit: one that prices by team size has none.
    match usage.limit {
        Some(limit) if usage.used >= limit => line(
            "limit",
            format!(
                "{}, reached: checks still run, but their results aren't recorded until the period ends or the org upgrades",
                thousands(limit)
            ),
        ),
        Some(limit) => line(
            "limit",
            format!(
                "{}: past it, checks still run, but their results aren't recorded",
                thousands(limit)
            ),
        ),
        None => {}
    }
    if let Some(overage) = usage.overage.filter(|n| *n > 0) {
        let cost = usage
            .overage_cents
            .filter(|c| *c > 0)
            .map(|c| format!(", {}", dollars(c)))
            .unwrap_or_default();
        line(
            "overage",
            format!("{} past what the plan includes{cost}", thousands(overage)),
        );
    }
    if let Some(repository) = &report.repository {
        let share = usage.share(repository);
        line(
            "repository",
            match (share, usage.used) {
                (0, _) => format!("{repository}: none of them"),
                (share, used) if used > 0 => format!(
                    "{repository}: {} of them ({}%)",
                    thousands(share),
                    (share * 100 + used / 2) / used
                ),
                (share, _) => format!("{repository}: {}", thousands(share)),
            },
        );
    }
    // Only when there are some, so an org without free checks sees what it always did.
    let (whose, free) = match &report.repository {
        Some(repository) => (format!("{repository}: "), usage.free_share(repository)),
        None => (String::new(), usage.free_total()),
    };
    if free > 0 {
        line(
            "free",
            format!(
                "{whose}{} recorded for free, outside the plan",
                thousands(free)
            ),
        );
    }
    // \[ADR 0210\] Only when the server says them, so an older server's lines stay what they were.
    if let Some(savings) = &usage.savings {
        line(
            "saved",
            saved_words(&savings.skipped, savings.ci_saved_cents, "", savings),
        );
        if savings.would_skip.checks > 0 {
            line(
                "would save",
                saved_words(
                    &savings.would_skip,
                    savings.would_ci_saved_cents,
                    " in watch mode",
                    savings,
                ),
            );
        }
    }
    if let Some(watching) = usage.watching.as_ref().filter(|w| w.watching) {
        let whose = watching
            .repository
            .as_deref()
            .map(|r| format!(" for {r}"))
            .unwrap_or_default();
        let until = watching
            .until
            .as_deref()
            .map(|until| format!(" (until {})", day(until)))
            .unwrap_or_default();
        line("watch", format!("on{whose}{until}: every check runs"));
    }
    // Only when the server says it, so an org that never shared sees what it always did.
    if let Some(store) = &usage.shared_store {
        line("shared", store.line());
    }
    if let Some(dashboard) = &usage.dashboard {
        line("dashboard", dashboard.clone());
    }
    out
}

fn json_of(report: &Report) -> Value {
    let (backend, named_by, directory) = match &report.place {
        None => (None, None, None),
        Some(Place::Directory { dir, .. }) => (None, None, Some(dir.display().to_string())),
        Some(Place::Server { base, named_by, .. }) => {
            (Some(base.clone()), Some(named_by_key(*named_by)), None)
        }
    };
    let usage = report.usage.as_ref().map(|usage| {
        let mut answer = json!({
            "org": usage.org,
            "plan": usage.plan,
            "plan_name": usage.plan_name,
            "period_start": usage.period_start,
            "period_end": usage.period_end,
            "used": usage.used,
            "included": usage.included,
            "limit": usage.limit,
            "overage": usage.overage,
            "overage_cents": usage.overage_cents,
            "state": usage.state,
            "repositories": usage.repositories.clone().unwrap_or_default(),
            "repository_checks": report.repository.as_deref().map(|r| usage.share(r)),
            "dashboard": usage.dashboard,
        });
        // Only when the server sent it: `[]` is a server with none, and no field is one that
        // doesn't say, so an older server's output stays what it was.
        if let Some(free) = &usage.free {
            answer["free"] = json!(free);
        }
        if let Some(store) = &usage.shared_store {
            answer["shared_store"] = json!(store);
        }
        // \[ADR 0210\] The same: left out when the server doesn't send them.
        if let Some(people) = &usage.people {
            answer["people"] = json!(people);
        }
        if let Some(savings) = &usage.savings {
            answer["savings"] = json!(savings);
        }
        if let Some(watching) = &usage.watching {
            answer["watching"] = json!(watching);
        }
        answer
    });
    json!({
        "schema": SCHEMA,
        "backend": backend,
        "named_by": named_by,
        "directory": directory,
        "off": report.off,
        "repository": report.repository,
        "usage": usage,
    })
}

/// An RFC 3339 time as `2026-10-01 00:00 UTC`; as given when it doesn't parse.
fn utc(time: &str) -> String {
    match time.parse::<jiff::Timestamp>() {
        Ok(at) => at.strftime("%Y-%m-%d %H:%M UTC").to_string(),
        Err(_) => time.to_string(),
    }
}

/// \[ADR 0210\] The people the plan counts: `4 of 5 people (active in the last 30 days)`, and
/// where that leaves the org when it is past the plan's size.
fn people_words(people: &People) -> String {
    if people.public_only {
        return "public repositories only, so no one counts".to_string();
    }
    let noun = |n: u64| if n == 1 { "person" } else { "people" };
    let counted = match people.plan_people_max {
        Some(most) => format!("{} of {most} {}", thousands(people.active), noun(most)),
        None => format!("{} {}", thousands(people.active), noun(people.active)),
    };
    let window = people
        .window_days
        .map(|days| format!(" (active in the last {days} days)"))
        .unwrap_or_default();
    let fits = people
        .required_plan
        .as_deref()
        .map(|plan| format!("; {} fits", capitalized(plan)))
        .unwrap_or_default();
    let standing = match (people.state.as_deref(), people.grace_max) {
        (Some("grace"), Some(room)) => {
            format!(": over the plan's size, within the room for {room}")
        }
        (Some("over"), Some(room)) => format!(": past the room for {room}{fits}"),
        (Some("over"), None) => format!(": past the plan's size{fits}"),
        _ => String::new(),
    };
    format!("{counted}{window}{standing}")
}

/// `team` as `Team`.
fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// \[ADR 0210\] What skips saved: `41 h 20 min this period; $14.88 of CI at $0.006/min`, with
/// `how` after the period.
fn saved_words(saved: &Saved, cents: Option<u64>, how: &str, savings: &Savings) -> String {
    let mut words = format!("{} this period{how}", hours(saved.saved_ms));
    if let (Some(cents), Some(price)) = (cents, savings.runner_price_microdollars)
        && saved.ci_saved_ms > 0
    {
        let _ = write!(
            words,
            "; {} of CI at {}/min",
            dollars(cents),
            price_words(price)
        );
    }
    words
}

/// Milliseconds as `41 h 20 min`, `12 min` or `40 s`.
fn hours(ms: u64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => format!("{} s", ms / 1000),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{} h", thousands(h)),
        (h, m) => format!("{} h {m} min", thousands(h)),
    }
}

/// Millionths of a dollar as `$0.006`: no more digits than it has, and at least two.
fn price_words(microdollars: u64) -> String {
    let whole = microdollars / 1_000_000;
    let mut fraction = format!("{:06}", microdollars % 1_000_000);
    while fraction.len() > 2 && fraction.ends_with('0') {
        fraction.pop();
    }
    format!("${}.{fraction}", thousands(whole))
}

/// An RFC 3339 time as its day, `2026-12-28`; as given when it doesn't parse.
fn day(time: &str) -> String {
    match time.parse::<jiff::Timestamp>() {
        Ok(at) => at.strftime("%Y-%m-%d").to_string(),
        Err(_) => time.to_string(),
    }
}

/// `1,234,567`: [`crate::units::words::thousands`], which a run's lines share.
pub(crate) use crate::units::words::thousands;

/// Cents as dollars, the currency of hushrun's plans: `$7.04`, `$1,500.00`.
fn dollars(cents: u64) -> String {
    format!("${}.{:02}", thousands(cents / 100), cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_like_people_write_them() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(2000), "2,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(dollars(704), "$7.04");
        assert_eq!(dollars(150_000), "$1,500.00");
        assert_eq!(utc("2026-10-01T00:00:00Z"), "2026-10-01 00:00 UTC");
        assert_eq!(utc("soon"), "soon");
    }

    // covers: C-19
    #[test]
    fn this_repositorys_share_ignores_case() {
        let answer: Answer = serde_json::from_value(json!({
            "used": 10,
            "repositories": [
                {"repository": "github.com/Acme/Shop", "checks": 6},
                {"repository": "github.com/acme/shop", "checks": 1},
                {"repository": "", "checks": 3},
            ],
        }))
        .unwrap();
        assert_eq!(answer.share("github.com/acme/shop"), 7);
        assert_eq!(answer.share("github.com/acme/other"), 0);
        // A server that names no repositories, or sends null.
        let bare: Answer =
            serde_json::from_value(json!({"used": 1, "repositories": null})).unwrap();
        assert_eq!(bare.share("github.com/acme/shop"), 0);
        assert!(serde_json::from_value::<Answer>(json!({"plan": "free"})).is_err());
    }

    // covers: C-19
    #[test]
    fn free_checks_add_up_by_repository_and_for_the_org() {
        let answer: Answer = serde_json::from_value(json!({
            "used": 0,
            "free": [
                {"repository": "github.com/Acme/OSS", "checks": 6},
                {"repository": "github.com/acme/oss", "checks": 1},
                {"repository": "github.com/acme/docs", "checks": 3},
            ],
        }))
        .unwrap();
        assert_eq!(answer.free_share("github.com/acme/oss"), 7);
        assert_eq!(answer.free_share("github.com/acme/other"), 0);
        assert_eq!(answer.free_total(), 10);
        // Neither is `repositories`' number.
        assert_eq!(answer.share("github.com/acme/oss"), 0);

        // An older server leaves it out; `null` reads the same. So with the shared store.
        for answer in [
            json!({"used": 1}),
            json!({"used": 1, "free": null, "shared_store": null}),
        ] {
            let answer: Answer = serde_json::from_value(answer).unwrap();
            assert!(answer.free.is_none());
            assert!(answer.shared_store.is_none());
            assert_eq!(answer.free_share("github.com/acme/oss"), 0);
            assert_eq!(answer.free_total(), 0);
        }
    }
}
