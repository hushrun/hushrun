//! \[ADR 0167\] `hushrun doctor`'s `setup` lines, in a sandbox or with `--hosts` (C-140, C-170):
//! for each setup the platform runs that leaves a run in the setup record, and any other run the
//! record holds, when it ran, for which commit, and what each step did; or that it never ran here,
//! with the one thing to check. How a run stands is `setup_record::seen`'s, decided now.

use std::path::Path;

use hushrun_ci::platforms::Platform;
use serde_json::json;

use super::{Level, Report};
use crate::cmd::session_start::{Outcome, Step};
use crate::setup_record::{self, By, Run, Seen, Stale};

pub(super) fn check(
    report: &mut Report,
    platform: Option<&Platform>,
    root: Option<&Path>,
    now: i64,
) {
    let Some(cache) = crate::context::cache_dir() else {
        return;
    };
    let runs = match setup_record::read(&cache) {
        Ok(runs) => runs,
        Err(why) => {
            report.add(
                "setup",
                Level::Warning,
                format!(
                    "{} doesn't read ({why}): the next setup writes it again",
                    cache.join(setup_record::FILE).display()
                ),
            );
            Default::default()
        }
    };
    let id = platform.map(|p| p.id);
    let mut shown: Vec<By> = id.map_or(&[][..], setup_record::expected).to_vec();
    let others: Vec<By> = runs
        .keys()
        .filter(|by| !shown.contains(by))
        .copied()
        .collect();
    shown.extend(others);
    let head = root.and_then(setup_record::commit).map(|(head, _)| head);
    for by in shown {
        let seen = setup_record::seen(runs.get(&by), root, head.as_deref(), now);
        let (level, line) = line(by, seen, id, head.as_deref(), now, &|step| {
            failed_why(&cache, by, step)
        });
        report.add_with("setup", level, line, "setup", value(by, seen));
    }
}

/// The line for `by`'s run as `seen` has it, at `now`; `why` gives a failed step's reason.
pub(super) fn line(
    by: By,
    seen: Seen<'_>,
    platform: Option<&str>,
    head: Option<&str>,
    now: i64,
    why: &dyn Fn(Step) -> String,
) -> (Level, String) {
    let (run, stale) = match seen {
        Seen::Never => return (Level::Warning, by.never(platform)),
        Seen::Current(run) => (run, None),
        Seen::Stale(run, why) => (run, Some(why)),
    };
    let steps: Vec<String> = run
        .steps
        .iter()
        .map(|(step, outcome)| match outcome {
            Outcome::Failed(_) | Outcome::NotStarted(_) => {
                format!("{} {}: {}", step.name(), outcome.said(), why(*step))
            }
            outcome => format!("{} {}", step.name(), outcome.said()),
        })
        .collect();
    let steps = if steps.is_empty() {
        "no step".to_string()
    } else {
        steps.join("; ")
    };
    let commit = run
        .head
        .as_deref()
        .map_or("no commit".to_string(), |head| short(head).to_string());
    let mut line = format!(
        "{} {}, for {commit}: {steps}",
        by.ran(),
        crate::cmd::token::relative(run.at - now)
    );
    // \[ADR 0187\] A disk the platform saves and starts each session from is as old as it is, on
    // the commit it was made from: that is said, and is no fault (C-178).
    let stale = match stale {
        None | Some(Stale::AnotherCommit | Stale::Old) if by.snapshot() => {
            line.push_str(
                "; the environment's sessions start from what it left, and the session-start hook brings each one what is newer",
            );
            None
        }
        stale => stale,
    };
    if let Some(stale) = stale {
        line.push_str("; stale: ");
        line.push_str(&match stale {
            Stale::AnotherRepository => format!(
                "it ran in another repository ({})",
                run.root
                    .as_deref()
                    .map_or("none".to_string(), |root| root.display().to_string())
            ),
            Stale::AnotherCommit => format!(
                "it ran for another commit than HEAD ({}), so what it fetched was for that one",
                head.map_or("none", short)
            ),
            Stale::Old => {
                "that is 24 h or more ago, so the results it fetched are no longer read".to_string()
            }
            Stale::Ahead => {
                "it is dated after this machine's clock, which went back since".to_string()
            }
        });
    }
    let failed = run
        .steps
        .iter()
        .any(|(_, o)| matches!(o, Outcome::Failed(_) | Outcome::NotStarted(_)));
    let level = if stale.is_some() || failed {
        Level::Warning
    } else {
        Level::Ok
    };
    (level, line)
}

fn short(head: &str) -> &str {
    head.get(..7).unwrap_or(head)
}

/// What JSON says of `by`'s run besides the line.
pub(super) fn value(by: By, seen: Seen<'_>) -> serde_json::Value {
    let (run, state, stale) = match seen {
        Seen::Never => return json!({"by": by.word(), "state": "never"}),
        Seen::Current(run) => (run, "current", None),
        Seen::Stale(run, why) => (run, "stale", Some(why.word())),
    };
    let mut value = json!({
        "by": by.word(),
        "state": state,
        "at": jiff::Timestamp::from_millisecond(run.at)
            .map(|at| at.to_string())
            .unwrap_or_default(),
        "steps": steps(run),
    });
    if let Some(stale) = stale {
        value["stale"] = json!(stale);
    }
    if let Some(head) = &run.head {
        value["commit"] = json!(head);
    }
    value
}

fn steps(run: &Run) -> Vec<serde_json::Value> {
    run.steps
        .iter()
        .map(|(step, outcome)| {
            let word = match outcome {
                Outcome::Done => "done",
                Outcome::Failed(_) => "failed",
                Outcome::NotStarted(_) => "not-started",
                Outcome::Skipped(_) => "skipped",
                Outcome::StillRunning => "still-running",
                Outcome::NotPublished => "not-published",
            };
            let mut value = json!({"step": step.word(), "outcome": word});
            if let Outcome::Failed(Some(code)) = outcome {
                value["exit"] = json!(code);
            }
            value
        })
        .collect()
}

/// Why `step` of `by`'s run failed: for session-start, the last line it wrote in
/// `session-start.log`, which the same start wrote; else where to look.
fn failed_why(cache: &Path, by: By, step: Step) -> String {
    if by == By::SessionStart
        && let Ok(log) = std::fs::read_to_string(cache.join("session-start.log"))
        && let Some(last) = last_line(&log, step)
    {
        return last;
    }
    by.log().to_string()
}

/// The last line `step` wrote in session-start's `log`, as a line may show it.
fn last_line(log: &str, step: Step) -> Option<String> {
    let header = format!("== hushrun {}", step.args().join(" "));
    let section = log.split("\n== ").find_map(|part| {
        let part = part.strip_prefix("== ").unwrap_or(part);
        let rest = part.strip_prefix(header.trim_start_matches("== "))?;
        rest.strip_prefix('\n').or(Some(rest))
    })?;
    let line = section.lines().rev().find(|line| !line.trim().is_empty())?;
    let line: String = line
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    Some(line)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const HOUR: i64 = 60 * 60 * 1000;

    fn run(steps: Vec<(Step, Outcome)>) -> Run {
        Run {
            root: Some(PathBuf::from("/repo")),
            head: Some("1a2b3c4d5e6f".into()),
            tree: Some("t".into()),
            steps,
            summary: None,
            at: 100 * HOUR,
        }
    }

    fn said(by: By, seen: Seen<'_>) -> (Level, String) {
        line(
            by,
            seen,
            Some("cursor-cloud"),
            Some("9f8e7d6c5b4a"),
            102 * HOUR,
            &|_| "the Build's log says why".to_string(),
        )
    }

    // covers: C-140, C-170
    #[test]
    fn a_run_says_when_for_which_commit_and_each_step() {
        let r = run(vec![
            (Step::BuildPull, Outcome::Done),
            (Step::Fetch, Outcome::NotPublished),
        ]);
        assert_eq!(
            said(By::CursorBuild, Seen::Current(&r)),
            (
                Level::Ok,
                "Cursor's Build ran .cursor/hushrun-install.sh 2 h ago, for 1a2b3c4: build pull done; fetch none published yet".to_string()
            )
        );
        let failed = run(vec![
            (Step::BuildPull, Outcome::Failed(Some(1))),
            (Step::Fetch, Outcome::Done),
        ]);
        let (level, text) = said(By::CursorBuild, Seen::Current(&failed));
        assert_eq!(level, Level::Warning);
        assert!(
            text.ends_with("build pull failed (exit 1): the Build's log says why; fetch done"),
            "{text}"
        );
        let value = value(By::CursorBuild, Seen::Current(&failed));
        assert_eq!(value["state"], "current");
        assert_eq!(value["commit"], "1a2b3c4d5e6f");
        assert_eq!(
            value["steps"][0],
            json!({"step": "build-pull", "outcome": "failed", "exit": 1})
        );
        assert_eq!(value["at"], "1970-01-05T04:00:00Z");
    }

    // covers: C-140, C-170
    #[test]
    fn a_stale_run_says_why_and_never_is_what_to_check() {
        let r = run(vec![(Step::Fetch, Outcome::Done)]);
        let (level, text) = said(By::SessionStart, Seen::Stale(&r, Stale::AnotherCommit));
        assert_eq!(level, Level::Warning);
        assert!(
            text.ends_with("stale: it ran for another commit than HEAD (9f8e7d6), so what it fetched was for that one"),
            "{text}"
        );
        let (_, text) = said(By::SessionStart, Seen::Stale(&r, Stale::Old));
        assert!(text.contains("24 h or more ago"), "{text}");
        assert_eq!(
            value(By::SessionStart, Seen::Stale(&r, Stale::Old))["stale"],
            "older-than-24h"
        );
        let (level, text) = said(By::CursorBuild, Seen::Never);
        assert_eq!(level, Level::Warning);
        for needle in [
            "or this agent started before the Build ended, as the first one after a change to the environment does: the next agent boots its disk",
            "environment.json location",
            "default branch",
            "root",
            "hushrun init --agent-clouds cursor",
        ] {
            assert!(text.contains(needle), "{needle}: {text}");
        }
        assert_eq!(
            value(By::CursorBuild, Seen::Never),
            json!({"by": "cursor-build", "state": "never"})
        );
        let (_, text) = line(
            By::SessionStart,
            Seen::Never,
            Some("antigravity-remote"),
            None,
            0,
            &|_| String::new(),
        );
        assert!(text.contains(".agents/hooks.json"), "{text}");
        let (_, text) = line(
            By::SessionStart,
            Seen::Never,
            Some("claude-code-web"),
            None,
            0,
            &|_| String::new(),
        );
        assert!(text.contains(".claude/settings.json"), "{text}");
    }

    // covers: C-178 (ADR 0187: the setup script's run is the disk sessions start from: its age
    // and commit, evaluated when read, are said and are no fault)
    #[test]
    fn claudes_setup_says_how_old_the_disk_sessions_start_from_is() {
        let r = run(vec![
            (Step::BuildPull, Outcome::Done),
            (Step::PackagesPull, Outcome::NotPublished),
            (Step::Fetch, Outcome::Done),
        ]);
        let said = |seen| {
            line(
                By::ClaudeSetup,
                seen,
                Some("claude-code-web"),
                Some("9f8e7d6c5b4a"),
                100 * HOUR + 3 * 24 * HOUR,
                &|_| "the environment's setup output says why".to_string(),
            )
        };
        // Three days old and on another commit: what the snapshot is, not a fault.
        for stale in [Stale::AnotherCommit, Stale::Old] {
            let (level, text) = said(Seen::Stale(&r, stale));
            assert_eq!(level, Level::Ok, "{text}");
            assert_eq!(
                text,
                "Claude Code on the web's setup script ran 3 days ago, for 1a2b3c4: build pull done; packages pull none published yet; fetch done; the environment's sessions start from what it left, and the session-start hook brings each one what is newer"
            );
        }
        // Another repository, or a clock gone back, is stale all the same.
        let (level, text) = said(Seen::Stale(&r, Stale::AnotherRepository));
        assert_eq!(level, Level::Warning, "{text}");
        assert!(
            text.contains("stale: it ran in another repository"),
            "{text}"
        );
        // A failed step is a warning, as for any setup.
        let failed = run(vec![(Step::BuildPull, Outcome::Failed(Some(1)))]);
        let (level, text) = said(Seen::Current(&failed));
        assert_eq!(level, Level::Warning, "{text}");
        assert!(
            text.contains("the environment's setup output says why"),
            "{text}"
        );
        // Never: what to check, and what goes without it.
        let (level, text) = said(Seen::Never);
        assert_eq!(level, Level::Warning);
        assert!(
            text.contains("recipes/agent-clouds/claude-code-setup.sh"),
            "{text}"
        );
        assert!(
            text.contains("the session-start hook pulls the stores"),
            "{text}"
        );
    }

    // covers: C-170
    #[test]
    fn a_failed_session_start_step_says_its_last_line_from_the_log() {
        let log = "== hushrun build pull -q\nhushrun: pulling\nerror: registry.hushrun.com refused the pull (401)\n\n== hushrun packages pull -q\n== hushrun fetch -q\nhushrun: fetch: 1 of 2 checks\n";
        assert_eq!(
            last_line(log, Step::BuildPull).as_deref(),
            Some("error: registry.hushrun.com refused the pull (401)")
        );
        assert_eq!(last_line(log, Step::PackagesPull), None);
        assert_eq!(
            last_line(log, Step::Fetch).as_deref(),
            Some("hushrun: fetch: 1 of 2 checks")
        );
        assert_eq!(last_line("", Step::Fetch), None);
        assert_eq!(
            last_line("== hushrun fetch -q\nbad\u{1b}[2J line\n", Step::Fetch).as_deref(),
            Some("bad[2J line")
        );
    }
}
