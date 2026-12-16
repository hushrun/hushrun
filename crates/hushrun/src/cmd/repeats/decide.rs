//! Which step executions are repeats (C-211): a step that ran a check on files that had already
//! passed that check, so hushrun would have skipped it.
//!
//! Two executions with the same [`Identity`] (workflow, job, matrix, check, the scope's key at
//! the run's tree) would give the same result. An execution is a repeat when it started after an
//! earlier one of its identity had completed with success: hushrun would have had that result
//! and skipped the step. One that started while the earlier pass was still running is not:
//! hushrun would not yet have known. Conservative on purpose.

// Until mod.rs's run calls it.
#![allow(dead_code)]

use std::collections::HashMap;

use hushrun_core::time::Time;

use super::model::{Execution, Identity, Verdict};

/// Events whose repeats are counted apart: such runs are often meant to run again.
const SCHEDULED_OR_MANUAL: &[&str] = &["schedule", "workflow_dispatch"];

/// The verdict on each execution, in the order given.
pub fn decide(executions: &[Execution]) -> Vec<Verdict> {
    let mut verdicts = vec![Verdict::Needed; executions.len()];
    let mut groups: HashMap<&Identity, Vec<usize>> = HashMap::new();
    for (i, e) in executions.iter().enumerate() {
        groups.entry(&e.identity).or_default().push(i);
    }
    for mut group in groups.into_values() {
        // Earlier first; ties in start time broken by run, attempt, job and input order, so the
        // answer never depends on how the input was ordered beyond that.
        group.sort_by_key(|&i| {
            let e = &executions[i];
            (e.started, e.run_id, e.run_attempt, e.job_id, i)
        });
        // The earliest completion of a pass among the executions seen so far.
        let mut first_pass_done: Option<Time> = None;
        for i in group {
            let e = &executions[i];
            verdicts[i] = match first_pass_done {
                _ if did_not_run(e) => Verdict::DidNotRun,
                Some(done) if done <= e.started => repeat_kind(e),
                Some(_) => Verdict::Parallel,
                None => Verdict::Needed,
            };
            if e.conclusion == "success" {
                first_pass_done = Some(first_pass_done.map_or(e.completed, |d| d.min(e.completed)));
            }
        }
    }
    verdicts
}

/// Skipped or cancelled before it ran: it took no time, so there is nothing to save.
fn did_not_run(e: &Execution) -> bool {
    matches!(e.conclusion.as_str(), "skipped" | "cancelled") && e.ms == 0
}

/// What kind of repeat `e` is: scheduled and manual runs apart first, then failures.
fn repeat_kind(e: &Execution) -> Verdict {
    if SCHEDULED_OR_MANUAL.contains(&e.event.as_str()) {
        Verdict::ScheduledOrManual
    } else if e.conclusion == "failure" {
        Verdict::FlakyRerun
    } else {
        Verdict::Repeat
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::repeats::model::RunnerClass;

    fn minute(m: i64) -> Time {
        Time::from_millis(1_790_000_000_000 + m * 60_000).unwrap()
    }

    fn identity(check: &str, scope_key: &str) -> Identity {
        Identity {
            workflow: ".github/workflows/ci.yml".into(),
            job_key: "test".into(),
            matrix: "os=ubuntu-latest".into(),
            check: check.into(),
            scope_key: scope_key.into(),
        }
    }

    /// A `test` step on scope key `k1`, in run `run`, from minute `from` to `to`.
    fn exec(run: u64, from: i64, to: i64, conclusion: &str) -> Execution {
        Execution {
            identity: identity("test", "k1"),
            run_id: run,
            run_attempt: 1,
            job_id: run * 10,
            job_name: "test (ubuntu-latest)".into(),
            event: "push".into(),
            head_sha: format!("{run:040}"),
            tree: "t1".into(),
            branch: Some("main".into()),
            started: minute(from),
            completed: minute(to),
            conclusion: conclusion.into(),
            runner: RunnerClass::Linux,
            ms: u64::try_from((to - from) * 60_000).unwrap(),
        }
    }

    // covers: C-211
    #[test]
    fn a_step_that_starts_after_a_pass_of_its_identity_is_a_repeat() {
        let runs = [exec(1, 0, 5, "success"), exec(2, 10, 15, "success")];
        assert_eq!(decide(&runs), [Verdict::Needed, Verdict::Repeat]);
    }

    // covers: C-211
    #[test]
    fn verdicts_come_in_the_order_given_whatever_the_times() {
        let runs = [exec(2, 10, 15, "success"), exec(1, 0, 5, "success")];
        assert_eq!(decide(&runs), [Verdict::Repeat, Verdict::Needed]);
    }

    // covers: C-211
    #[test]
    fn other_files_or_another_check_is_another_identity() {
        let mut other_scope = exec(2, 10, 15, "success");
        other_scope.identity = identity("test", "k2");
        let mut other_check = exec(3, 20, 25, "success");
        other_check.identity = identity("lint", "k1");
        let runs = [exec(1, 0, 5, "success"), other_scope, other_check];
        assert_eq!(decide(&runs), [Verdict::Needed; 3]);
    }

    // covers: C-211
    #[test]
    fn a_step_that_started_before_the_earlier_pass_finished_ran_in_parallel() {
        let runs = [exec(1, 0, 5, "success"), exec(2, 3, 8, "success")];
        assert_eq!(decide(&runs), [Verdict::Needed, Verdict::Parallel]);
    }

    // covers: C-211
    #[test]
    fn nothing_repeats_until_a_pass() {
        let runs = [
            exec(1, 0, 5, "failure"),
            exec(2, 10, 15, "failure"),
            exec(3, 20, 25, "success"),
            exec(4, 30, 35, "success"),
        ];
        assert_eq!(
            decide(&runs),
            [
                Verdict::Needed,
                Verdict::Needed,
                Verdict::Needed,
                Verdict::Repeat
            ]
        );
    }

    // covers: C-211
    #[test]
    fn a_repeat_that_failed_is_a_flaky_rerun() {
        let runs = [exec(1, 0, 5, "success"), exec(2, 10, 12, "failure")];
        assert_eq!(decide(&runs), [Verdict::Needed, Verdict::FlakyRerun]);
    }

    // covers: C-211
    #[test]
    fn repeats_in_scheduled_and_manual_runs_are_apart() {
        let mut scheduled = exec(2, 10, 15, "success");
        scheduled.event = "schedule".into();
        let mut manual = exec(3, 20, 25, "failure");
        manual.event = "workflow_dispatch".into();
        let runs = [exec(1, 0, 5, "success"), scheduled, manual];
        assert_eq!(
            decide(&runs),
            [
                Verdict::Needed,
                Verdict::ScheduledOrManual,
                Verdict::ScheduledOrManual
            ]
        );
    }

    // covers: C-211
    #[test]
    fn a_scheduled_pass_counts_as_the_earlier_pass_for_a_push() {
        let mut scheduled = exec(1, 0, 5, "success");
        scheduled.event = "schedule".into();
        let runs = [scheduled, exec(2, 10, 15, "success")];
        assert_eq!(decide(&runs), [Verdict::Needed, Verdict::Repeat]);
    }

    // covers: C-211
    #[test]
    fn a_rerun_attempt_of_a_job_that_had_passed_is_a_repeat() {
        let first = exec(1, 0, 5, "success");
        let mut again = exec(1, 30, 35, "success");
        again.run_attempt = 2;
        again.job_id = 99;
        assert_eq!(decide(&[first, again]), [Verdict::Needed, Verdict::Repeat]);
    }

    // covers: C-211
    #[test]
    fn a_rerun_attempt_after_a_failure_is_needed() {
        let first = exec(1, 0, 5, "failure");
        let mut again = exec(1, 30, 35, "success");
        again.run_attempt = 2;
        again.job_id = 99;
        assert_eq!(decide(&[first, again]), [Verdict::Needed, Verdict::Needed]);
    }

    // covers: C-211
    #[test]
    fn skipped_and_cancelled_steps_with_no_time_did_not_run() {
        let skipped = exec(2, 10, 10, "skipped");
        let cancelled = exec(3, 20, 20, "cancelled");
        let first_skipped = exec(0, -5, -5, "skipped");
        let runs = [first_skipped, exec(1, 0, 5, "success"), skipped, cancelled];
        assert_eq!(
            decide(&runs),
            [
                Verdict::DidNotRun,
                Verdict::Needed,
                Verdict::DidNotRun,
                Verdict::DidNotRun
            ]
        );
    }

    // covers: C-211
    #[test]
    fn a_step_cancelled_after_it_ran_a_while_is_still_a_repeat() {
        let runs = [exec(1, 0, 5, "success"), exec(2, 10, 12, "cancelled")];
        assert_eq!(decide(&runs), [Verdict::Needed, Verdict::Repeat]);
    }

    // covers: C-211
    #[test]
    fn the_earliest_finished_pass_decides_not_the_earliest_started() {
        // Run 1 starts first but finishes last; run 2's pass is done by minute 6.
        let runs = [
            exec(1, 0, 20, "success"),
            exec(2, 1, 6, "success"),
            exec(3, 8, 12, "success"),
        ];
        assert_eq!(
            decide(&runs),
            [Verdict::Needed, Verdict::Parallel, Verdict::Repeat]
        );
    }

    // covers: C-211
    #[test]
    fn ties_in_start_time_are_broken_the_same_way_whatever_the_order() {
        let a = exec(1, 0, 0, "success");
        let b = exec(2, 0, 0, "success");
        let forward = decide(&[a.clone(), b.clone()]);
        let backward = decide(&[b, a]);
        assert_eq!(forward, [Verdict::Needed, Verdict::Repeat]);
        assert_eq!(backward, [Verdict::Repeat, Verdict::Needed]);
    }
}
