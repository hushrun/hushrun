//! Minutes and money for `hushrun repeats` (C-211): which runner a job ran on, from its labels;
//! runner time, billed-equivalent minutes and list-price dollars for a set of steps; and how long
//! pull requests waited for CI, with and without the repeats.
//!
//! Standard GitHub-hosted runners are free for public repositories, so dollars are what the time
//! costs a private repository, and for a public one only "at list price if this were private",
//! labeled. Self-hosted runners' cost is the owner's: minutes only. A larger runner's label
//! doesn't say its size, so its price is unknown too.

use std::collections::{BTreeMap, HashMap};

use super::model::{
    CheckCost, Cost, Execution, JobRecord, Measured, RunRecord, RunnerClass, TimeToGreen, Verdict,
    at,
};

/// GitHub's list price per minute of a standard GitHub-hosted runner, in US dollars, by class.
///
/// Read 2026-12-16 from <https://docs.github.com/en/billing/reference/actions-runner-pricing>.
/// docs.github.com is blocked from where this was written, so it was read from the page's source,
/// `github/docs` at commit c5b9dcb (2026-12-16): `data/reusables/billing/actions-standard-runner-prices.md`.
/// Each class is priced at its standard x64 2-core runner (`actions_linux`, `actions_windows`,
/// `actions_macos`). The page also lists `ubuntu-slim` (1-core, $0.002), Linux arm64 ($0.005)
/// and Windows arm64 ($0.010): those land in the same class at its x64 price, a little high for
/// `ubuntu-slim` and Linux arm64.
pub const PRICES: &[(RunnerClass, &str, f64)] = &[
    (RunnerClass::Linux, "actions_linux", 0.006),
    (RunnerClass::Windows, "actions_windows", 0.010),
    (RunnerClass::Macos, "actions_macos", 0.062),
];

/// Where [`PRICES`] came from, for [`Measured::prices`].
pub const PRICES_SOURCE: &str = "GitHub's list prices per minute for standard runners (Linux $0.006, Windows $0.010, macOS $0.062), read 2026-12-16 from https://docs.github.com/en/billing/reference/actions-runner-pricing";

/// The per-minute list price of a class, when known.
pub fn price(class: RunnerClass) -> Option<f64> {
    PRICES
        .iter()
        .find(|(c, _, _)| *c == class)
        .map(|(_, _, p)| *p)
}

/// How many Linux minutes one minute of `class` bills as: its price over Linux's. GitHub no
/// longer publishes multipliers (the old `actions-minute-multipliers` page now redirects to the
/// price page above; `redirect_from` in its source), so they follow from the prices: Linux 1,
/// Windows 1.67, macOS 10.33 (they were 1, 2 and 10). None when the price is unknown.
pub fn multiplier(class: RunnerClass) -> Option<f64> {
    Some(price(class)? / price(RunnerClass::Linux)?)
}

/// The labels of GitHub's standard hosted runner images, by class, without the version: a label
/// is standard when it is one of these with `-latest`, a version, or a version and `-arm`, as in
/// `runs-on` reference: <https://docs.github.com/en/actions/reference/runners/github-hosted-runners>
/// (checked on real data: `hushrun/hushrun` runs on `ubuntu-latest`, `ubuntu-22.04-arm`,
/// `macos-latest`).
const IMAGES: &[(&str, RunnerClass)] = &[
    ("ubuntu", RunnerClass::Linux),
    ("windows", RunnerClass::Windows),
    ("macos", RunnerClass::Macos),
];

/// The runner a job ran on, from its `labels` (`runs-on`).
pub fn runner_class(labels: &[String]) -> RunnerClass {
    if labels.is_empty() {
        return RunnerClass::Unknown;
    }
    if labels.iter().any(|l| l.eq_ignore_ascii_case("self-hosted")) {
        return RunnerClass::SelfHosted;
    }
    if let Some(class) = labels.iter().find_map(|l| standard(l)) {
        return class;
    }
    if labels.iter().any(|l| l.eq_ignore_ascii_case("linux")) {
        return RunnerClass::Linux;
    }
    // `ubuntu-latest-8-cores`, `macos-14-xlarge`, `windows-2022-16core`, or a name the
    // organization gave its larger runners: GitHub-hosted, larger than standard, size unknown.
    RunnerClass::Larger
}

/// The class of a standard runner's label: `ubuntu-latest`, `ubuntu-24.04`, `ubuntu-24.04-arm`,
/// `ubuntu-slim`, `windows-2025`, `windows-11-arm`, `macos-15`, `macos-15-intel`, …
fn standard(label: &str) -> Option<RunnerClass> {
    let label = label.to_ascii_lowercase();
    IMAGES.iter().find_map(|(image, class)| {
        let rest = label.strip_prefix(image)?.strip_prefix('-')?;
        let rest = rest
            .strip_suffix("-arm")
            .or_else(|| rest.strip_suffix("-intel"))
            .unwrap_or(rest);
        let version = rest == "latest"
            || (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.'));
        let slim = *class == RunnerClass::Linux && rest == "slim";
        (version || slim).then_some(*class)
    })
}

/// Runner time, billed-equivalent minutes and dollars for `executions`' own step times.
/// `private` is the repository's visibility, when known.
pub fn cost<'a>(
    executions: impl IntoIterator<Item = &'a Execution>,
    private: Option<bool>,
) -> Cost {
    let mut by_runner: BTreeMap<RunnerClass, u64> = BTreeMap::new();
    let mut steps = 0;
    for e in executions {
        steps += 1;
        *by_runner.entry(e.runner).or_default() += e.ms;
    }
    let ms = by_runner.values().sum();
    let minutes = |ms: u64| ms as f64 / 60_000.0;
    let billed_equivalent_minutes = by_runner
        .iter()
        .filter_map(|(class, ms)| Some(minutes(*ms) * multiplier(*class)?))
        .sum();
    let priced: Vec<f64> = by_runner
        .iter()
        .filter_map(|(class, ms)| Some(minutes(*ms) * price(*class)?))
        .collect();
    // Dollars when some of the time has a price, or there is no time at all (then truly $0);
    // [`unpriced_ms`] says how much time they leave out.
    let list = (!priced.is_empty() || ms == 0).then(|| priced.iter().sum::<f64>());
    let (dollars, dollars_if_private) = match private {
        Some(true) => (list, None),
        _ => (None, list),
    };
    Cost {
        steps,
        ms,
        billed_equivalent_minutes,
        self_hosted_ms: by_runner
            .get(&RunnerClass::SelfHosted)
            .copied()
            .unwrap_or(0),
        dollars,
        dollars_if_private,
        by_runner: by_runner.into_iter().collect(),
    }
}

/// Runner time in `cost` on runners without a known price, self-hosted apart: larger runners and
/// jobs whose runner is unknown. Its dollars leave this time out.
pub fn unpriced_ms(cost: &Cost) -> u64 {
    cost.by_runner
        .iter()
        .filter(|(class, _)| *class != RunnerClass::SelfHosted && price(*class).is_none())
        .map(|(_, ms)| ms)
        .sum()
}

/// The measured half from the executions and their verdicts ([`super::decide::decide`]), in the
/// same order. The caller fills in `not_counted` and `time_to_green`, from what it read.
pub fn measure(executions: &[Execution], verdicts: &[Verdict], private: Option<bool>) -> Measured {
    let with = |wanted: Verdict| {
        executions
            .iter()
            .zip(verdicts)
            .filter(move |(_, v)| **v == wanted)
            .map(|(e, _)| e)
    };
    let mut checks: BTreeMap<&str, Vec<&Execution>> = BTreeMap::new();
    for e in with(Verdict::Repeat) {
        checks.entry(e.identity.check.as_str()).or_default().push(e);
    }
    let mut by_check: Vec<CheckCost> = checks
        .into_iter()
        .map(|(check, es)| CheckCost {
            check: check.to_string(),
            cost: cost(es, private),
        })
        .collect();
    // The most time first; by name when equal.
    by_check.sort_by(|a, b| b.cost.ms.cmp(&a.cost.ms).then(a.check.cmp(&b.check)));
    Measured {
        repeats: cost(with(Verdict::Repeat), private),
        by_check,
        flaky_reruns: cost(with(Verdict::FlakyRerun), private),
        scheduled_and_manual: cost(with(Verdict::ScheduledOrManual), private),
        counted_ms: executions.iter().map(|e| e.ms).sum(),
        not_counted: Vec::new(),
        time_to_green: None,
        prices: PRICES_SOURCE.to_string(),
    }
}

/// How long pull requests waited for CI: per push to a pull request (its `head_sha`), whose
/// `pull_request` runs all completed with success, the time from the first run's start to the
/// last one's last update (its completion); the median of those, and the same with the steps
/// hushrun would have skipped taken out. A push is green when all its workflows are: one run
/// alone would let a short workflow (a release plan of 30 s) stand for CI's wait (an hour).
/// `jobs` are the runs' jobs, any attempt; `executions` and `verdicts` are
/// [`super::decide::decide`]'s input and answer.
///
/// Without the repeats is a lower bound: each job ends earlier by its own skipped steps' time and
/// by the most any job that had finished before it started was moved, as if every such job were
/// one it waited for (`needs:`). The run ends with its last job.
pub fn time_to_green(
    runs: &[RunRecord],
    jobs: &[JobRecord],
    executions: &[Execution],
    verdicts: &[Verdict],
) -> Option<TimeToGreen> {
    let mut saved: HashMap<u64, u64> = HashMap::new();
    for (e, v) in executions.iter().zip(verdicts) {
        if matches!(
            v,
            Verdict::Repeat | Verdict::FlakyRerun | Verdict::ScheduledOrManual
        ) {
            *saved.entry(e.job_id).or_default() += e.ms;
        }
    }
    let mut by_run: HashMap<u64, Vec<&JobRecord>> = HashMap::new();
    for job in jobs {
        by_run.entry(job.run_id).or_default().push(job);
    }
    let mut waits = Vec::new();
    let mut without = Vec::new();
    // Per push: its first start, its last end with and without the repeats, and whether every
    // run of it passed.
    let mut pushes: BTreeMap<&str, (i64, i64, i64, bool)> = BTreeMap::new();
    for run in runs {
        if run.event != "pull_request" {
            continue;
        }
        let push =
            pushes
                .entry(run.head_sha.as_str())
                .or_insert((i64::MAX, i64::MIN, i64::MIN, true));
        if !run.completed() || run.conclusion.as_deref() != Some("success") {
            push.3 = false;
            continue;
        }
        let (Some(start), Some(end)) = (
            at(run.run_started_at.as_deref()),
            at(run.updated_at.as_deref()),
        ) else {
            push.3 = false;
            continue;
        };
        let Ok(wait) = u64::try_from(end.millis_since(start)) else {
            push.3 = false;
            continue;
        };
        // This attempt's jobs, earliest start first.
        let mut spans: Vec<(i64, i64, u64)> = by_run
            .get(&run.id)
            .into_iter()
            .flatten()
            .filter(|j| j.run_attempt == run.run_attempt)
            .filter_map(|j| {
                let from = at(j.started_at.as_deref())?.millis();
                let to = at(j.completed_at.as_deref())?.millis();
                Some((from, to, saved.get(&j.id).copied().unwrap_or(0)))
            })
            .collect();
        spans.sort();
        let mut moved: Vec<(i64, u64)> = Vec::new(); // (completed, how much earlier it ends)
        for (from, to, own) in &spans {
            let before = moved
                .iter()
                .filter(|(done, _)| done <= from)
                .map(|(_, m)| *m)
                .max()
                .unwrap_or(0);
            moved.push((*to, own + before));
        }
        let last = moved
            .iter()
            .map(|(to, m)| to - i64::try_from(*m).unwrap_or(i64::MAX))
            .max();
        let shorter = match last {
            Some(last) if spans.iter().all(|(_, to, _)| *to <= end.millis()) => {
                // The run's own end, moved by as much as its last job's end moved.
                let latest = spans.iter().map(|(_, to, _)| *to).max().unwrap_or(last);
                wait.saturating_sub(u64::try_from(latest - last).unwrap_or(0))
            }
            _ => wait,
        };
        let shorter = i64::try_from(shorter.min(wait)).unwrap_or(i64::MAX);
        push.0 = push.0.min(start.millis());
        push.1 = push.1.max(end.millis());
        push.2 = push.2.max(start.millis().saturating_add(shorter));
    }
    for (start, end, end_without, green) in pushes.into_values() {
        if green && start <= end {
            waits.push(u64::try_from(end - start).unwrap_or(0));
            without.push(u64::try_from(end_without - start).unwrap_or(0));
        }
    }
    Some(TimeToGreen {
        runs: waits.len() as u64,
        median_ms: median(&mut waits)?,
        median_without_repeats_ms: median(&mut without)?,
    })
}

/// The middle value; for an even count, the mean of the two middle ones. None when empty.
fn median(values: &mut [u64]) -> Option<u64> {
    values.sort_unstable();
    let n = values.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(values[n / 2]),
        _ => Some((values[n / 2 - 1] + values[n / 2]) / 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::repeats::model::{HeadCommit, Identity};
    use hushrun_core::time::Time;

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    // covers: C-211
    #[test]
    fn standard_labels_name_their_os() {
        // Labels seen on real jobs (hushrun/hushrun: ubuntu-latest, ubuntu-22.04-arm,
        // macos-latest) and in GitHub's list of standard images.
        for (label, class) in [
            ("ubuntu-latest", RunnerClass::Linux),
            ("ubuntu-24.04", RunnerClass::Linux),
            ("ubuntu-22.04-arm", RunnerClass::Linux),
            ("ubuntu-slim", RunnerClass::Linux),
            ("windows-latest", RunnerClass::Windows),
            ("windows-2025", RunnerClass::Windows),
            ("windows-11-arm", RunnerClass::Windows),
            ("macos-latest", RunnerClass::Macos),
            ("macos-15", RunnerClass::Macos),
            ("macos-15-intel", RunnerClass::Macos),
            ("macos-13", RunnerClass::Macos),
        ] {
            assert_eq!(runner_class(&labels(&[label])), class, "{label}");
        }
    }

    // covers: C-211
    #[test]
    fn self_hosted_wins_over_its_other_labels() {
        assert_eq!(
            runner_class(&labels(&["self-hosted", "linux", "x64"])),
            RunnerClass::SelfHosted
        );
        assert_eq!(
            runner_class(&labels(&["self-hosted", "macos-14"])),
            RunnerClass::SelfHosted
        );
    }

    // covers: C-211
    #[test]
    fn larger_runner_labels_and_custom_names_are_larger() {
        for label in [
            "ubuntu-latest-8-cores",
            "ubuntu-22.04-16core",
            "windows-2022-16core",
            "macos-14-xlarge",
            "macos-latest-large",
            "linux-arm64-4core",
            "my-org-big-runner",
        ] {
            assert_eq!(
                runner_class(&labels(&[label])),
                RunnerClass::Larger,
                "{label}"
            );
        }
    }

    // covers: C-211
    #[test]
    fn a_bare_linux_label_is_linux_and_no_label_is_unknown() {
        assert_eq!(runner_class(&labels(&["linux"])), RunnerClass::Linux);
        assert_eq!(runner_class(&[]), RunnerClass::Unknown);
    }

    // covers: C-211
    #[test]
    fn multipliers_follow_the_prices() {
        assert_eq!(multiplier(RunnerClass::Linux), Some(1.0));
        let windows = multiplier(RunnerClass::Windows).unwrap();
        let macos = multiplier(RunnerClass::Macos).unwrap();
        assert!((windows - 10.0 / 6.0).abs() < 1e-9);
        assert!((macos - 62.0 / 6.0).abs() < 1e-9);
        assert_eq!(multiplier(RunnerClass::SelfHosted), None);
        assert_eq!(multiplier(RunnerClass::Larger), None);
    }

    fn minute(m: i64) -> Time {
        Time::from_millis(1_790_000_000_000 + m * 60_000).unwrap()
    }

    fn exec(job: u64, check: &str, runner: RunnerClass, minutes: u64) -> Execution {
        Execution {
            identity: Identity {
                workflow: "ci.yml".into(),
                job_key: "test".into(),
                matrix: String::new(),
                check: check.into(),
                command: String::new(),
                scope_key: "k".into(),
            },
            run_id: 1,
            run_attempt: 1,
            job_id: job,
            job_name: "test".into(),
            event: "pull_request".into(),
            head_sha: "a".repeat(40),
            tree: "t".into(),
            branch: None,
            started: minute(0),
            completed: minute(minutes as i64),
            conclusion: "success".into(),
            runner,
            ms: minutes * 60_000,
        }
    }

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    // covers: C-211
    #[test]
    fn cost_of_a_private_repository_is_dollars() {
        let es = [
            exec(1, "test", RunnerClass::Linux, 60),
            exec(2, "test", RunnerClass::Macos, 6),
            exec(3, "test", RunnerClass::Windows, 12),
        ];
        let c = cost(&es, Some(true));
        assert_eq!(c.steps, 3);
        assert_eq!(c.ms, 78 * 60_000);
        // 60 + 6 × 62/6 + 12 × 10/6 = 60 + 62 + 20.
        assert!((c.billed_equivalent_minutes - 142.0).abs() < 1e-9);
        // 60 × 0.006 + 6 × 0.062 + 12 × 0.010.
        assert!(close(c.dollars, 0.36 + 0.372 + 0.12));
        assert_eq!(c.dollars_if_private, None);
        assert_eq!(
            c.by_runner,
            [
                (RunnerClass::Linux, 3_600_000),
                (RunnerClass::Windows, 720_000),
                (RunnerClass::Macos, 360_000),
            ]
        );
    }

    // covers: C-211
    #[test]
    fn cost_of_a_public_repository_is_only_if_it_were_private() {
        let es = [exec(1, "test", RunnerClass::Linux, 100)];
        for private in [Some(false), None] {
            let c = cost(&es, private);
            assert_eq!(c.dollars, None);
            assert!(close(c.dollars_if_private, 0.6));
        }
    }

    // covers: C-211
    #[test]
    fn self_hosted_time_is_minutes_only() {
        let es = [
            exec(1, "test", RunnerClass::SelfHosted, 30),
            exec(2, "test", RunnerClass::Larger, 10),
        ];
        let c = cost(&es, Some(true));
        assert_eq!(c.ms, 40 * 60_000);
        assert_eq!(c.self_hosted_ms, 30 * 60_000);
        assert_eq!(c.billed_equivalent_minutes, 0.0);
        assert_eq!(c.dollars, None, "no price known: unknown, not $0");
        assert_eq!(unpriced_ms(&c), 10 * 60_000);
    }

    // covers: C-211
    #[test]
    fn no_steps_cost_nothing() {
        let c = cost(&[], Some(true));
        assert_eq!(c.steps, 0);
        assert_eq!(c.dollars, Some(0.0));
    }

    // covers: C-211
    #[test]
    fn measure_puts_each_verdict_in_its_place() {
        let es = [
            exec(1, "test", RunnerClass::Linux, 10),
            exec(2, "test", RunnerClass::Linux, 10),
            exec(3, "lint", RunnerClass::Linux, 20),
            exec(4, "test", RunnerClass::Linux, 5),
            exec(5, "test", RunnerClass::Linux, 7),
            exec(6, "test", RunnerClass::Linux, 3),
        ];
        let vs = [
            Verdict::Needed,
            Verdict::Repeat,
            Verdict::Repeat,
            Verdict::FlakyRerun,
            Verdict::ScheduledOrManual,
            Verdict::Parallel,
        ];
        let m = measure(&es, &vs, Some(false));
        assert_eq!(m.repeats.steps, 2);
        assert_eq!(m.repeats.ms, 30 * 60_000);
        let checks: Vec<_> = m
            .by_check
            .iter()
            .map(|c| (c.check.as_str(), c.cost.ms))
            .collect();
        assert_eq!(checks, [("lint", 20 * 60_000), ("test", 10 * 60_000)]);
        assert_eq!(m.flaky_reruns.ms, 5 * 60_000);
        assert_eq!(m.scheduled_and_manual.ms, 7 * 60_000);
        assert_eq!(m.counted_ms, 55 * 60_000);
        assert_eq!(m.prices, PRICES_SOURCE);
    }

    fn run(id: u64, event: &str, from: i64, to: i64) -> RunRecord {
        RunRecord {
            id,
            workflow_id: 1,
            path: ".github/workflows/ci.yml".into(),
            name: None,
            event: event.into(),
            head_sha: "a".repeat(40),
            head_branch: Some("feature".into()),
            head_commit: Some(HeadCommit {
                id: "a".repeat(40),
                tree_id: "t".into(),
            }),
            run_attempt: 1,
            status: "completed".into(),
            conclusion: Some("success".into()),
            run_started_at: Some(minute(from).to_string()),
            updated_at: Some(minute(to).to_string()),
            created_at: None,
            pull_requests: Vec::new(),
        }
    }

    fn job(id: u64, run_id: u64, from: i64, to: i64) -> JobRecord {
        JobRecord {
            id,
            run_id,
            name: format!("job {id}"),
            run_attempt: 1,
            status: "completed".into(),
            conclusion: Some("success".into()),
            started_at: Some(minute(from).to_string()),
            completed_at: Some(minute(to).to_string()),
            labels: labels(&["ubuntu-latest"]),
            runner_name: None,
            steps: Vec::new(),
        }
    }

    // covers: C-211
    #[test]
    fn time_to_green_takes_repeats_off_the_longest_job() {
        // Run 1: lint 0–5, test 0–12 (8 min of it a repeat): 13 min, then test ends at 4, lint
        // at 5, the run at 13 - (12 - 5) = 6. Run 2, of another push: one job, nothing skipped,
        // 20 min. Run 3 is a push to a branch: not a pull request's wait.
        let mut other = run(2, "pull_request", 0, 20);
        other.head_sha = "b".repeat(40);
        let runs = [run(1, "pull_request", 0, 13), other, run(3, "push", 0, 50)];
        let jobs = [job(11, 1, 0, 5), job(12, 1, 0, 12), job(21, 2, 0, 19)];
        let mut repeat = exec(12, "test", RunnerClass::Linux, 8);
        repeat.run_id = 1;
        let ttg = time_to_green(&runs, &jobs, &[repeat], &[Verdict::Repeat]).unwrap();
        assert_eq!(ttg.runs, 2);
        assert_eq!(ttg.median_ms, (13 + 20) * 60_000 / 2);
        assert_eq!(ttg.median_without_repeats_ms, (6 + 20) * 60_000 / 2);
    }

    // covers: C-211
    #[test]
    fn time_to_green_moves_jobs_that_waited_for_a_shorter_one() {
        // build 0–10 (6 min skipped), then test 11–20: test can start 6 min earlier too.
        let runs = [run(1, "pull_request", 0, 21)];
        let jobs = [job(1, 1, 0, 10), job(2, 1, 11, 20)];
        let mut repeat = exec(1, "build", RunnerClass::Linux, 6);
        repeat.run_id = 1;
        let ttg = time_to_green(&runs, &jobs, &[repeat], &[Verdict::Repeat]).unwrap();
        assert_eq!(ttg.median_ms, 21 * 60_000);
        assert_eq!(ttg.median_without_repeats_ms, 15 * 60_000);
    }

    // covers: C-211
    #[test]
    fn a_push_waits_for_all_its_workflows_and_is_green_only_when_all_pass() {
        // One push: CI from 0 to 50, a release plan from 1 to 2. Its wait is CI's, 50 min, not
        // the median of 50 and 1.
        let runs = [run(1, "pull_request", 0, 50), run(2, "pull_request", 1, 2)];
        let jobs = [job(11, 1, 0, 49), job(21, 2, 1, 2)];
        let ttg = time_to_green(&runs, &jobs, &[], &[]).unwrap();
        assert_eq!((ttg.runs, ttg.median_ms), (1, 50 * 60_000));
        // A push one of whose workflows failed never went green: no wait to count.
        let mut failed = run(3, "pull_request", 0, 5);
        failed.head_sha = "c".repeat(40);
        failed.conclusion = Some("failure".into());
        let mut passed = run(4, "pull_request", 0, 9);
        passed.head_sha = "c".repeat(40);
        let more = [runs[0].clone(), runs[1].clone(), failed, passed];
        let ttg = time_to_green(&more, &jobs, &[], &[]).unwrap();
        assert_eq!((ttg.runs, ttg.median_ms), (1, 50 * 60_000));
    }

    // covers: C-211
    #[test]
    fn no_pull_request_runs_is_no_time_to_green() {
        let runs = [run(1, "push", 0, 10)];
        assert_eq!(time_to_green(&runs, &[], &[], &[]), None);
    }

    #[test]
    fn median_of_an_even_count_is_the_mean_of_the_middle_two() {
        assert_eq!(median(&mut [4, 1, 3, 2]), Some(2));
        assert_eq!(median(&mut [5, 1, 3]), Some(3));
        assert_eq!(median(&mut []), None);
    }
}
