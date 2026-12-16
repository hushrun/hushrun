//! What `hushrun repeats` (C-211) prints: the text a person reads, and the JSON
//! (`hushrun-repeats/v1`) the study reads. Both say the same facts from one [`Report`].
//!
//! The text keeps the two halves apart and labeled: what CI measurably repeated, and the estimate
//! of runs while developing, with their total last. Every number says what it counts; something
//! without data says so and is never printed as 0.

use std::fmt::Write as _;

use super::model::{Cost, Estimated, MappingRow, Measured, Report, SCHEMA, Total};
use super::money::unpriced_ms;

/// The widest a line of prose gets, its indent included.
const WIDTH: usize = 100;
/// The widest the mapping's "what it runs" column gets.
const WHAT: usize = 60;
/// How many checks the "by check" line names before it sums the rest.
const TOP_CHECKS: usize = 8;

/// The total of the two halves: the measured repeats plus the estimate, low with agent-written
/// versions only, high with every pushed version. Flaky reruns and scheduled and manual runs stay
/// apart, out of it.
pub fn total(measured: &Measured, estimated: &Estimated) -> Total {
    Total {
        low_ms: measured.repeats.ms + estimated.agent_ms,
        high_ms: measured.repeats.ms + estimated.every_version_ms,
    }
}

/// Every assumption the numbers rest on, in words, for [`Report::assumptions`].
pub fn assumptions(scopes_from: &str, prices: &str) -> Vec<String> {
    [
        "A step is a repeat when it started after a step with the same workflow, job, matrix \
         values, check, command and files in the check's scope had completed with success. A step that \
         started before that pass finished is not counted: hushrun would not have known yet."
            .to_string(),
        "The time saved is the repeated step's own time, never its job's: checkout, toolchain \
         setup and hushrun's own lookup still run when a check skips."
            .to_string(),
        format!("Scopes: {scopes_from}, applied to every run's files."),
        "A failed repeat (flaky rerun) and repeats in scheduled and manual runs are counted apart \
         and left out of the total."
            .to_string(),
        format!("Prices: {prices}."),
        "Standard GitHub-hosted runners are free for public repositories: their dollars are what \
         the time would cost if the repository were private."
            .to_string(),
        "Billed-equivalent minutes weigh each runner's minutes by its price over Linux's. \
         Self-hosted and larger runners' minutes are left out of them and of the dollars: their \
         price is unknown."
            .to_string(),
        "Pull requests' wait without the repeats is a lower bound: each job ends earlier by its \
         skipped steps and by the most any job that finished before it started was moved."
            .to_string(),
        "Runs while developing are an estimate: a version a coding agent wrote had each of its \
         counted checks run once before the push, taking as long as in CI. Evidence of an agent \
         is a co-author or footer line, a bot author or a branch name of a known coding agent; \
         agents that leave none are not counted."
            .to_string(),
        "The upper figure assumes every pushed version had its checks run once before the push."
            .to_string(),
        "Time on laptops and in sandboxes is not runner money: the estimate is in hours, not \
         dollars."
            .to_string(),
    ]
    .into()
}

/// The answer as JSON: the [`Report`] as it is, its `schema` [`SCHEMA`].
pub fn json(report: &Report) -> serde_json::Value {
    let mut value = serde_json::to_value(report).expect("a report serializes");
    value["schema"] = SCHEMA.into();
    value
}

/// The answer as text, in the form of the plan's §3.8.
pub fn text(report: &Report) -> String {
    let mut out = String::new();
    header(&mut out, report);
    out.push('\n');
    mapping(&mut out, report);
    out.push('\n');
    measured(&mut out, &report.measured, report.private);
    out.push('\n');
    estimated(&mut out, &report.estimated);
    out.push('\n');
    let total = &report.total;
    if report.rarely_repeats {
        let line = format!(
            "CI rarely repeats work here: {} of repeated checks in {} days ({}), so hushrun would \
             save little on CI in this repository.",
            hours(report.measured.repeats.ms),
            report.days,
            plural(report.measured.repeats.steps, "step", "steps"),
        );
        wrap(&mut out, "", &line);
    } else {
        let range = if hours(total.low_ms) == hours(total.high_ms) {
            hours(total.low_ms)
        } else {
            format!("{}–{}", bare_hours(total.low_ms), hours(total.high_ms))
        };
        let estimate =
            if hours(report.estimated.agent_ms) == hours(report.estimated.every_version_ms) {
                hours(report.estimated.agent_ms)
            } else {
                format!(
                    "{}–{}",
                    bare_hours(report.estimated.agent_ms),
                    hours(report.estimated.every_version_ms)
                )
            };
        let _ = writeln!(
            out,
            "Total: {range} in {} days (measured {} plus estimated {estimate}).",
            report.days,
            hours(report.measured.repeats.ms),
        );
    }
    out
}

fn header(out: &mut String, report: &Report) {
    let read = &report.read;
    let mut notes = vec![format!(
        "{} runs, {} jobs read",
        thousands(read.runs),
        thousands(read.jobs)
    )];
    if read.runs_unreadable > 0 {
        notes.push(format!(
            "{} not readable",
            plural(read.runs_unreadable, "run", "runs")
        ));
    }
    if read.runs_not_read_rate_limit > 0 {
        let resets = read
            .rate_limit_resets
            .as_deref()
            .map(|t| format!(", it resets at {t}"))
            .unwrap_or_default();
        notes.push(format!(
            "{} not read: GitHub's rate limit ran out{resets}",
            plural(read.runs_not_read_rate_limit, "run", "runs")
        ));
    }
    if read.runs_in_progress > 0 {
        notes.push(format!(
            "{} still in progress, not counted",
            plural(read.runs_in_progress, "run", "runs")
        ));
    }
    if read.runs_not_repository_workflows > 0 {
        notes.push(format!(
            "{} of GitHub's own workflows, not counted",
            plural(read.runs_not_repository_workflows, "run", "runs")
        ));
    }
    let _ = writeln!(
        out,
        "hushrun repeats: {}, last {} days ({})",
        report.repository,
        report.days,
        notes.join("; ")
    );
}

fn mapping(out: &mut String, report: &Report) {
    // Setup steps (checkout, toolchains) are in the JSON; listed here they would hide the rest.
    let mut rows: Vec<&MappingRow> = report
        .mappings
        .iter()
        .filter(|r| r.why.as_deref() != Some("setup"))
        .collect();
    if rows.is_empty() {
        let _ = writeln!(out, "How CI's jobs map to checks: no jobs read.");
        return;
    }
    let _ = writeln!(
        out,
        "How CI's jobs map to checks (scopes from {}):",
        report.scopes_from
    );
    // By workflow, the counted rows first, then by job; a job's steps keep their order.
    rows.sort_by(|a, b| (&a.workflow, !a.counted, &a.job).cmp(&(&b.workflow, !b.counted, &b.job)));
    // A counted row is a line; a job's steps not counted for the same reason are one line
    // together (each is in the JSON); a line the same as one before isn't said twice.
    let mut groups: Vec<Vec<&MappingRow>> = Vec::new();
    let mut at: std::collections::HashMap<(&str, &str, &str), usize> = Default::default();
    for row in rows {
        if row.counted || row.step.is_none() {
            groups.push(vec![row]);
            continue;
        }
        let key = (row.workflow.as_str(), row.job.as_str(), reason(row));
        match at.get(&key) {
            Some(&i) => groups[i].push(row),
            None => {
                at.insert(key, groups.len());
                groups.push(vec![row]);
            }
        }
    }
    let mut lines: Vec<[String; 4]> = Vec::new();
    for group in groups {
        let mut line = cells(group[0]);
        if group.iter().any(|r| cells(r)[1] != line[1]) {
            line[1] = format!("{} steps", group.len());
        }
        line[1] = cut(&line[1], WHAT);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let width = |i: usize| {
        lines
            .iter()
            .map(|c| c[i].chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths = [width(0), width(1), width(2)];
    for c in &lines {
        let mut line = format!(
            "  {:w0$}   → {:w1$}   ",
            c[0],
            c[1],
            w0 = widths[0],
            w1 = widths[1]
        );
        if widths[2] > 0 {
            let _ = write!(line, "{:w2$}   ", c[2], w2 = widths[2]);
        }
        line.push_str(&c[3]);
        let _ = writeln!(out, "{}", line.trim_end());
    }
}

/// Why a row isn't counted, without its detail: `not recognized`, `deploys`, …
fn reason(row: &MappingRow) -> &str {
    let why = row.why.as_deref().unwrap_or_default();
    why.split_once(": ").map_or(why, |(reason, _)| reason)
}

/// `text`, at most `most` characters, `…` when cut.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(most - 1).collect();
    cut.push('…');
    cut
}

/// A mapping row's columns: the job, what it runs, its scope or why not, and whether it counts.
fn cells(row: &MappingRow) -> [String; 4] {
    let workflow = row.workflow.rsplit('/').next().unwrap_or(&row.workflow);
    let job = format!("{workflow}  {}", row.job);
    let counted = if row.counted {
        "counted"
    } else {
        "not counted"
    };
    let (what, detail) = match (&row.check, row.why.as_deref()) {
        (Some(check), _) if row.counted => (
            format!("check {check}"),
            row.scope
                .as_ref()
                .map(|s| format!("(scope {s})"))
                .unwrap_or_default(),
        ),
        (_, Some(why)) => match why.split_once(": ") {
            // `not recognized: ./ci/e2e.sh` → `./ci/e2e.sh   not recognized`.
            Some((reason, what)) => (what.to_string(), reason.to_string()),
            None => (
                row.step.clone().unwrap_or_else(|| why.to_string()),
                if row.step.is_some() {
                    why.to_string()
                } else {
                    String::new()
                },
            ),
        },
        (Some(check), None) => (format!("check {check}"), String::new()),
        (None, None) => (row.step.clone().unwrap_or_default(), String::new()),
    };
    [job, what, detail, counted.to_string()]
}

fn measured(out: &mut String, m: &Measured, private: Option<bool>) {
    let _ = writeln!(
        out,
        "Measured, CI repeats: checks that ran again on files that had already passed them"
    );
    let r = &m.repeats;
    if r.steps == 0 {
        let _ = writeln!(
            out,
            "  no step ran a check again on files that had already passed it"
        );
    } else {
        let money = money(r, private);
        let money = if money.is_empty() {
            String::new()
        } else {
            format!(" ({money})")
        };
        let _ = writeln!(
            out,
            "  {}, {} of runner time{money}",
            plural(r.steps, "step", "steps"),
            hours(r.ms)
        );
        if m.counted_ms > 0 {
            let _ = writeln!(
                out,
                "  that is {} of the {} CI spent on the checks it could map",
                percent(r.ms, m.counted_ms),
                hours(m.counted_ms)
            );
        }
        let mut checks: Vec<String> = m
            .by_check
            .iter()
            .take(TOP_CHECKS)
            .map(|c| format!("{} {}", c.check, hours(c.cost.ms)))
            .collect();
        if m.by_check.len() > TOP_CHECKS {
            let rest: u64 = m.by_check[TOP_CHECKS..].iter().map(|c| c.cost.ms).sum();
            checks.push(format!(
                "{} more {}",
                m.by_check.len() - TOP_CHECKS,
                hours(rest)
            ));
        }
        if !checks.is_empty() {
            let _ = writeln!(out, "  by check: {}", checks.join(" · "));
        }
    }
    let apart = |c: &Cost| {
        if c.steps == 0 {
            "none".to_string()
        } else {
            format!("{}, {}", plural(c.steps, "step", "steps"), hours(c.ms))
        }
    };
    let _ = writeln!(
        out,
        "  flaky reruns: {} · scheduled and manual runs: {} (apart)",
        apart(&m.flaky_reruns),
        apart(&m.scheduled_and_manual)
    );
    match &m.time_to_green {
        Some(t) => {
            let _ = writeln!(
                out,
                "  pull requests waited a median {} for CI ({}); without the repeats, {} at best",
                hours(t.median_ms),
                plural(t.runs, "push", "pushes"),
                hours(t.median_without_repeats_ms)
            );
        }
        None => {
            let _ = writeln!(
                out,
                "  pull requests' wait for CI: no data (no successful pull request runs read)"
            );
        }
    }
    let not: Vec<String> = m
        .not_counted
        .iter()
        .filter(|n| n.steps > 0)
        .map(|n| {
            format!(
                "{} {}, {}",
                n.why,
                plural(n.steps, "step", "steps"),
                hours(n.ms)
            )
        })
        .collect();
    if !not.is_empty() {
        wrap(out, "  ", &format!("not counted: {}", not.join(" · ")));
    }
}

/// The money part of the measured line: billed-equivalent minutes, dollars, what has no price.
fn money(c: &Cost, private: Option<bool>) -> String {
    let mut parts = Vec::new();
    if c.billed_equivalent_minutes > 0.0 {
        parts.push(format!(
            "{} billed-equivalent",
            hours((c.billed_equivalent_minutes * 60_000.0).round() as u64)
        ));
    }
    let priced_ms = c.ms.saturating_sub(c.self_hosted_ms + unpriced_ms(c));
    if priced_ms > 0 {
        let label = match (private, c.dollars, c.dollars_if_private) {
            (Some(true), Some(d), _) => Some((d, "at list price")),
            (_, _, Some(d)) => Some((d, "at list price if private")),
            _ => None,
        };
        if let Some((d, label)) = label {
            parts.push(format!("{} {label}", dollars(d)));
        }
    }
    if c.self_hosted_ms > 0 {
        parts.push(format!(
            "{} on self-hosted runners, price unknown",
            hours(c.self_hosted_ms)
        ));
    }
    let unpriced = unpriced_ms(c);
    if unpriced > 0 {
        parts.push(format!(
            "{} on larger or unknown runners, price unknown",
            hours(unpriced)
        ));
    }
    parts.join("; ")
}

fn estimated(out: &mut String, e: &Estimated) {
    let _ = writeln!(
        out,
        "Estimated, runs while developing (GitHub can't see these)"
    );
    if e.pushed_versions == 0 {
        let _ = writeln!(
            out,
            "  no data: no version reached CI through a push or a pull request"
        );
        return;
    }
    let every = format!(
        "If every pushed version did: {}.",
        hours(e.every_version_ms)
    );
    let prose = if e.agent_versions == 0 {
        format!(
            "None of {} showed evidence of a coding agent (co-author lines, bot authors, branch \
             names). If every pushed version had its checks run once before the push, at CI's \
             speed: {}.",
            plural(e.pushed_versions, "pushed version", "pushed versions"),
            hours(e.every_version_ms)
        )
    } else {
        format!(
            "{} of {} came from coding agents. If each had its checks run once before the push, \
             at CI's speed: {}. {every}",
            percent(e.agent_versions, e.pushed_versions),
            plural(e.pushed_versions, "pushed version", "pushed versions"),
            hours(e.agent_ms)
        )
    };
    wrap(out, "  ", &prose);
    if !e.by_agent.is_empty() {
        let agents: Vec<String> = e
            .by_agent
            .iter()
            .map(|(agent, n)| format!("{agent} {}", thousands(*n)))
            .collect();
        let _ = writeln!(out, "  versions by agent: {}", agents.join(" · "));
    }
}

/// `text` as lines of at most [`WIDTH`], each starting with `indent`.
fn wrap(out: &mut String, indent: &str, text: &str) {
    // A time's unit stays on its number's line: `57 min`, never `57` then `min`.
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let unit = matches!(
            word.trim_end_matches(|c: char| c.is_ascii_punctuation()),
            "h" | "min"
        );
        match words.last_mut() {
            Some(last) if unit && last.ends_with(|c: char| c.is_ascii_digit()) => {
                last.push(' ');
                last.push_str(word);
            }
            _ => words.push(word.to_string()),
        }
    }
    let mut line = String::from(indent);
    for word in &words {
        let start = line.len() == indent.len();
        if !start && line.chars().count() + 1 + word.chars().count() > WIDTH {
            out.push_str(&line);
            out.push('\n');
            line = String::from(indent);
        } else if !start {
            line.push(' ');
        }
        line.push_str(word);
    }
    if line.len() > indent.len() {
        out.push_str(&line);
        out.push('\n');
    }
}

/// A time in minutes under an hour, else in hours, rounded: `under a minute`, `9 min`, `1,204 h`
/// (as init's estimate, C-16, says them).
fn hours(ms: u64) -> String {
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    match (ms + MINUTE / 2) / MINUTE {
        0 => "under a minute".into(),
        minutes @ 1..60 => format!("{minutes} min"),
        _ => format!("{} h", thousands((ms + HOUR / 2) / HOUR)),
    }
}

/// [`hours`] without its unit when it is in hours, for the first number of a range: `93–125 h`.
fn bare_hours(ms: u64) -> String {
    let h = hours(ms);
    h.strip_suffix(" h").map(str::to_string).unwrap_or(h)
}

/// `n` with a comma every three digits: `9,881`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1 step`, `312 steps`.
fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// `part` of `whole`, rounded: `62%`; `under 1%` rather than a misleading 0.
fn percent(part: u64, whole: u64) -> String {
    match (part * 100 + whole / 2) / whole.max(1) {
        0 if part > 0 => "under 1%".into(),
        p => format!("{p}%"),
    }
}

/// `$27`, `$1,204`; cents under $10: `$0.42`.
fn dollars(d: f64) -> String {
    if d < 10.0 {
        format!("${d:.2}")
    } else {
        format!("${}", thousands(d.round() as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn a_time_keeps_its_unit_on_its_line() {
        let mut out = String::new();
        let text = format!("{} 57 min, then 3 h", "word ".repeat(18));
        wrap(&mut out, "  ", &text);
        assert!(out.contains("57 min,") && out.contains("3 h"), "{out}");
        assert!(
            out.lines().all(|l| l.chars().count() <= super::WIDTH),
            "{out}"
        );
    }

    use super::*;
    use crate::cmd::repeats::model::{CheckCost, NotCounted, ReadCounts, RunnerClass, TimeToGreen};

    const H: u64 = 3_600_000;
    const MIN: u64 = 60_000;

    fn row(
        workflow: &str,
        job: &str,
        check: Option<&str>,
        scope: Option<&str>,
        why: Option<&str>,
    ) -> MappingRow {
        MappingRow {
            workflow: format!(".github/workflows/{workflow}"),
            job: job.into(),
            step: None,
            check: check.map(Into::into),
            scope: scope.map(Into::into),
            counted: why.is_none(),
            why: why.map(Into::into),
            executions: 10,
        }
    }

    fn linux(steps: u64, ms: u64) -> Cost {
        Cost {
            steps,
            ms,
            billed_equivalent_minutes: ms as f64 / MIN as f64,
            self_hosted_ms: 0,
            dollars: None,
            dollars_if_private: Some(ms as f64 / MIN as f64 * 0.006),
            by_runner: vec![(RunnerClass::Linux, ms)],
        }
    }

    /// The plan's example, close to it: acme/shop.
    fn report() -> Report {
        let mut repeats = linux(312, 33 * H);
        // 8 h of it on macOS: 33 h runner time, (25 + 8 × 62/6) h billed-equivalent.
        repeats.by_runner = vec![(RunnerClass::Linux, 25 * H), (RunnerClass::Macos, 8 * H)];
        repeats.billed_equivalent_minutes = 25.0 * 60.0 + 8.0 * 60.0 * 62.0 / 6.0;
        repeats.dollars_if_private = Some(25.0 * 60.0 * 0.006 + 8.0 * 60.0 * 0.062);
        let measured = Measured {
            repeats,
            by_check: vec![
                CheckCost {
                    check: "test".into(),
                    cost: linux(250, 25 * H),
                },
                CheckCost {
                    check: "lint".into(),
                    cost: linux(62, 8 * H),
                },
            ],
            flaky_reruns: linux(14, 2 * H),
            scheduled_and_manual: linux(40, 6 * H),
            counted_ms: 275 * H,
            not_counted: vec![
                NotCounted {
                    why: "not recognized".into(),
                    steps: 1_210,
                    ms: 90 * H,
                },
                NotCounted {
                    why: "deploys".into(),
                    steps: 31,
                    ms: 2 * H + 10 * MIN,
                },
            ],
            time_to_green: Some(TimeToGreen {
                runs: 388,
                median_ms: 9 * MIN,
                median_without_repeats_ms: 6 * MIN,
            }),
            prices: crate::cmd::repeats::money::PRICES_SOURCE.into(),
        };
        let estimated = Estimated {
            pushed_versions: 410,
            agent_versions: 254,
            by_agent: vec![("claude".into(), 200), ("copilot".into(), 54)],
            agent_ms: 52 * H,
            every_version_ms: 84 * H,
        };
        let total = total(&measured, &estimated);
        Report {
            schema: SCHEMA.into(),
            repository: "acme/shop".into(),
            days: 30,
            from: "2026-11-16T00:00:00Z".into(),
            until: "2026-12-16T00:00:00Z".into(),
            private: Some(false),
            hushrun: "0.28.0".into(),
            read: ReadCounts {
                runs: 1_204,
                jobs: 9_881,
                steps: 61_002,
                runs_unreadable: 3,
                ..ReadCounts::default()
            },
            scopes_from: "hushrun.yaml at HEAD".into(),
            mappings: vec![
                row("deploy.yml", "deploy", None, None, Some("deploys")),
                row(
                    "ci.yml",
                    "test (ubuntu-latest, stable)",
                    Some("test"),
                    Some("backend"),
                    None,
                ),
                row(
                    "ci.yml",
                    "e2e",
                    None,
                    None,
                    Some("not recognized: ./ci/e2e.sh"),
                ),
                row("ci.yml", "lint", Some("lint"), Some("all"), None),
                MappingRow {
                    step: Some("Run actions/checkout@v4".into()),
                    ..row("ci.yml", "lint", None, None, Some("setup"))
                },
            ],
            measured,
            estimated,
            total,
            assumptions: assumptions("hushrun.yaml at HEAD", "test prices"),
            rarely_repeats: false,
        }
    }

    // covers: C-211
    #[test]
    fn the_text_keeps_the_two_halves_apart_and_totals_them() {
        let expected = "\
hushrun repeats: acme/shop, last 30 days (1,204 runs, 9,881 jobs read; 3 runs not readable)

How CI's jobs map to checks (scopes from hushrun.yaml at HEAD):
  ci.yml  lint                           → check lint    (scope all)       counted
  ci.yml  test (ubuntu-latest, stable)   → check test    (scope backend)   counted
  ci.yml  e2e                            → ./ci/e2e.sh   not recognized    not counted
  deploy.yml  deploy                     → deploys                         not counted

Measured, CI repeats: checks that ran again on files that had already passed them
  312 steps, 33 h of runner time (108 h billed-equivalent; $39 at list price if private)
  that is 12% of the 275 h CI spent on the checks it could map
  by check: test 25 h · lint 8 h
  flaky reruns: 14 steps, 2 h · scheduled and manual runs: 40 steps, 6 h (apart)
  pull requests waited a median 9 min for CI (388 pushes); without the repeats, 6 min at best
  not counted: not recognized 1,210 steps, 90 h · deploys 31 steps, 2 h

Estimated, runs while developing (GitHub can't see these)
  62% of 410 pushed versions came from coding agents. If each had its checks run once before the
  push, at CI's speed: 52 h. If every pushed version did: 84 h.
  versions by agent: claude 200 · copilot 54

Total: 85–117 h in 30 days (measured 33 h plus estimated 52–84 h).
";
        assert_eq!(text(&report()), expected);
    }

    // covers: C-211
    #[test]
    fn a_job_s_steps_not_counted_for_one_reason_are_one_line() {
        let row = |job: &str, step: &str, check: Option<&str>, why: Option<&str>| MappingRow {
            workflow: ".github/workflows/ci.yml".into(),
            job: job.into(),
            step: Some(step.into()),
            check: check.map(str::to_string),
            scope: check.map(|_| "default".to_string()),
            counted: check.is_some(),
            why: why.map(str::to_string),
            executions: 1,
        };
        let long = format!("not recognized: python3 {}", "x".repeat(80));
        let mut r = report();
        r.mappings = vec![
            row(
                "test",
                "Run hushrun run test -- cargo test",
                Some("test"),
                None,
            ),
            // Another step of the same check: the same line, said once.
            row(
                "test",
                "Run hushrun run test -- cargo test -p a",
                Some("test"),
                None,
            ),
            row("test", "Run ./a.sh", None, Some("not recognized: ./a.sh")),
            row("test", "Run ./b.sh", None, Some("not recognized: ./b.sh")),
            row("test", "Run ./c.sh", None, Some("not recognized: ./c.sh")),
            row("fuzz", "Run python3", None, Some(&long)),
            row("fuzz", "Run actions/checkout@v4", None, Some("setup")),
        ];
        let text = text(&r);
        let table: Vec<&str> = text
            .lines()
            .skip_while(|l| !l.starts_with("How CI's jobs"))
            .skip(1)
            .take_while(|l| !l.is_empty())
            .collect();
        // The "what" column cut at 60 characters; each column as wide as its widest.
        let cut = format!("python3 {}…", "x".repeat(51));
        let line = |job: &str, what: &str, detail: &str, counted: &str| {
            format!("  ci.yml  {job}   → {what:60}   {detail:15}   {counted}")
        };
        assert_eq!(
            table,
            [
                line("test", "check test", "(scope default)", "counted"),
                line("fuzz", &cut, "not recognized", "not counted"),
                line("test", "3 steps", "not recognized", "not counted"),
            ]
        );
    }

    // covers: C-211
    #[test]
    fn below_the_threshold_it_says_ci_rarely_repeats_and_gives_no_total() {
        let mut r = report();
        r.measured.repeats = linux(3, 40 * MIN);
        r.measured.by_check = vec![CheckCost {
            check: "test".into(),
            cost: linux(3, 40 * MIN),
        }];
        r.estimated = Estimated {
            pushed_versions: 12,
            every_version_ms: 3 * H,
            ..Estimated::default()
        };
        r.measured.time_to_green = None;
        r.rarely_repeats = true;
        let expected = "\
hushrun repeats: acme/shop, last 30 days (1,204 runs, 9,881 jobs read; 3 runs not readable)

How CI's jobs map to checks (scopes from hushrun.yaml at HEAD):
  ci.yml  lint                           → check lint    (scope all)       counted
  ci.yml  test (ubuntu-latest, stable)   → check test    (scope backend)   counted
  ci.yml  e2e                            → ./ci/e2e.sh   not recognized    not counted
  deploy.yml  deploy                     → deploys                         not counted

Measured, CI repeats: checks that ran again on files that had already passed them
  3 steps, 40 min of runner time (40 min billed-equivalent; $0.24 at list price if private)
  that is under 1% of the 275 h CI spent on the checks it could map
  by check: test 40 min
  flaky reruns: 14 steps, 2 h · scheduled and manual runs: 40 steps, 6 h (apart)
  pull requests' wait for CI: no data (no successful pull request runs read)
  not counted: not recognized 1,210 steps, 90 h · deploys 31 steps, 2 h

Estimated, runs while developing (GitHub can't see these)
  None of 12 pushed versions showed evidence of a coding agent (co-author lines, bot authors, branch
  names). If every pushed version had its checks run once before the push, at CI's speed: 3 h.

CI rarely repeats work here: 40 min of repeated checks in 30 days (3 steps), so hushrun would save
little on CI in this repository.
";
        assert_eq!(text(&r), expected);
    }

    // covers: C-211
    #[test]
    fn no_data_is_said_never_printed_as_zero() {
        let mut r = report();
        r.measured = Measured::default();
        r.estimated = Estimated::default();
        r.mappings.clear();
        let text = text(&r);
        assert!(text.contains("How CI's jobs map to checks: no jobs read.\n"));
        assert!(text.contains("  no step ran a check again on files that had already passed it\n"));
        assert!(text.contains("  flaky reruns: none · scheduled and manual runs: none (apart)\n"));
        assert!(
            text.contains("  no data: no version reached CI through a push or a pull request\n")
        );
        assert!(!text.contains(" 0 h"), "{text}");
    }

    // covers: C-211
    #[test]
    fn self_hosted_and_larger_runners_have_no_price() {
        let c = Cost {
            steps: 5,
            ms: 5 * H,
            billed_equivalent_minutes: 60.0,
            self_hosted_ms: 3 * H,
            dollars: Some(0.36),
            dollars_if_private: None,
            by_runner: vec![
                (RunnerClass::Linux, H),
                (RunnerClass::Larger, H),
                (RunnerClass::SelfHosted, 3 * H),
            ],
        };
        assert_eq!(
            money(&c, Some(true)),
            "1 h billed-equivalent; $0.36 at list price; 3 h on self-hosted runners, price \
             unknown; 1 h on larger or unknown runners, price unknown"
        );
    }

    // covers: C-211
    #[test]
    fn the_total_is_measured_plus_each_figure_of_the_estimate() {
        let r = report();
        assert_eq!(
            total(&r.measured, &r.estimated),
            Total {
                low_ms: 85 * H,
                high_ms: 117 * H
            }
        );
    }

    // covers: C-211
    #[test]
    fn the_json_is_the_report_with_its_schema() {
        let v = json(&report());
        assert_eq!(v["schema"], "hushrun-repeats/v1");
        assert_eq!(v["repository"], "acme/shop");
        assert_eq!(v["measured"]["repeats"]["steps"], 312);
        assert_eq!(v["measured"]["repeats"]["byRunner"][1][0], "macos");
        assert_eq!(
            v["measured"]["timeToGreen"]["medianWithoutRepeatsMs"],
            360_000
        );
        assert_eq!(v["estimated"]["byAgent"][0][0], "claude");
        assert_eq!(v["total"]["lowMs"], 85 * H);
        assert_eq!(v["mappings"][2]["why"], "not recognized: ./ci/e2e.sh");
        assert!(v["assumptions"].as_array().unwrap().len() > 5);
        assert_eq!(v["rarelyRepeats"], false);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_204), "1,204");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(hours(20_000), "under a minute");
        assert_eq!(hours(9 * MIN), "9 min");
        assert_eq!(hours(59 * MIN + 40_000), "1 h");
        assert_eq!(hours(1_204 * H), "1,204 h");
        assert_eq!(percent(1, 1_000), "under 1%");
        assert_eq!(percent(254, 410), "62%");
        assert_eq!(dollars(0.4), "$0.40");
        assert_eq!(dollars(1_204.4), "$1,204");
    }
}
