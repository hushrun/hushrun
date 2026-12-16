//! What `hushrun repeats` (C-211) reads from GitHub: the runs of the period, each run's jobs
//! with their steps (every attempt), and the repository's visibility and default branch.
//!
//! GitHub's facts this rests on, verified on real data from `hushrun/hushrun` on 2026-12-16
//! (docs.github.com was not reachable from where this was written; the URLs are GitHub's pages
//! for these endpoints):
//!
//! - The runs list (<https://docs.github.com/en/rest/actions/workflow-runs#list-workflow-runs-for-a-repository>)
//!   with a `created` filter gives at most 1,000 runs per query: with
//!   `created=2020-01-01..2026-12-31`, `total_count` said 1,962, page 10 held 100 runs and page 11
//!   none. `total_count` on the first page is the true count, so a window over 1,000 is split
//!   before reading more pages. `created=FROM..TO` takes times to the second, both ends
//!   included: two halves of 2026-11-24 gave 297 + 249 = 546, the day's count.
//! - Each run gives `id`, `workflow_id`, `path`, `name`, `event`, `head_sha`, `head_branch`,
//!   `head_commit.tree_id`, `run_attempt`, `status`, `conclusion`, `run_started_at`,
//!   `updated_at`, `created_at` and `pull_requests` (empty for pull requests from other branches
//!   of the same repository too: all 277 `pull_request` runs read had none), see
//!   `testdata/runs-hushrun.json`.
//! - The jobs list with `filter=all` (<https://docs.github.com/en/rest/actions/workflow-jobs#list-jobs-for-a-workflow-run>)
//!   gives every attempt's jobs. After "re-run failed jobs", the jobs that had passed appear
//!   again under the new attempt with a new id but their first attempt's `started_at` and
//!   `completed_at` (run 45661173388, `rustfmt`): copies, not executions, so [`jobs`] drops them.
//!   See `testdata/jobs-hushrun.json`.
//! - `GET .../runs/{id}/timing` is still served: for that public repository's run it gave
//!   `billable.UBUNTU.total_ms: 0` and `billable.MACOS.total_ms: 0`. Nothing here uses it.
//! - A run can be re-run up to 30 days after it first ran
//!   (<https://docs.github.com/en/actions/managing-workflow-runs-and-deployments/managing-workflow-runs/re-running-workflows-and-jobs>),
//!   which changes its record in the runs list: a window's runs are kept for good only once it
//!   is older than that.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hushrun_core::time::Time;
use serde::Deserialize;

use super::cache::Keep;
use super::gh::{Gh, GhError};
use super::model::{JobRecord, RunRecord};

/// GitHub's most results per query with a filter.
pub const CAP: u64 = 1000;
/// How many questions are asked of GitHub at once: each takes it a while to answer, and its
/// secondary rate limit allows 900 a minute (<https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api#about-secondary-rate-limits>).
pub const THREADS: usize = 4;
/// Results per page, GitHub's most.
const PER_PAGE: u64 = 100;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
/// A window isn't halved below this: past it, a window still over [`CAP`] is read as far as
/// GitHub lets, and reported.
const MIN_WINDOW_MS: i64 = 10 * MINUTE_MS;
/// A window that ended this long ago gets no new runs, and its runs no new attempts.
const RERUN_DAYS_MS: i64 = 31 * DAY_MS;
/// A window that ended this long ago rarely changes: its answer is kept for an hour.
const SETTLED_MS: i64 = 6 * HOUR_MS;

/// Where answers come from: [`Gh`], or a test's fake. `Sync`, so jobs may be read from several
/// threads.
pub trait Ask: Sync {
    fn get(
        &self,
        path: &str,
        variant: &str,
        keep: &dyn Fn(&str) -> Keep,
    ) -> Result<String, GhError>;
    /// The run's "now", for what expires.
    fn now(&self) -> Time;
}

impl Ask for Gh {
    fn get(
        &self,
        path: &str,
        variant: &str,
        keep: &dyn Fn(&str) -> Keep,
    ) -> Result<String, GhError> {
        Gh::get(self, path, variant, keep)
    }
    fn now(&self) -> Time {
        Gh::now(self)
    }
}

/// The runs of a period.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunList {
    /// Each run once, by id (oldest first), created within the period.
    pub runs: Vec<RunRecord>,
    /// Windows still over [`CAP`] at the smallest size, `[from, to)`: GitHub gave their newest
    /// 1,000 runs only.
    pub capped: Vec<(Time, Time)>,
}

#[derive(Deserialize)]
struct RunsPage {
    #[serde(default)]
    total_count: u64,
    #[serde(default)]
    workflow_runs: Vec<RunRecord>,
}

#[derive(Deserialize)]
struct JobsPage {
    #[serde(default)]
    total_count: u64,
    #[serde(default)]
    jobs: Vec<JobRecord>,
}

/// The runs of `repo` (`OWNER/NAME`) created in `[from, to)`. The period is read in one-day
/// windows on UTC days (so a rerun asks the same questions, and finds them in the cache), each
/// halved while GitHub counts more than [`CAP`] runs in it; [`THREADS`] days at a time, since
/// each answer takes GitHub a while. The first error, by day, is the answer.
pub fn runs(ask: &dyn Ask, repo: &str, from: Time, to: Time) -> Result<RunList, GhError> {
    let mut days = Vec::new();
    let mut day = from.millis().div_euclid(DAY_MS) * DAY_MS;
    while day < to.millis() {
        days.push(day);
        day += DAY_MS;
    }
    type Day = Result<(BTreeMap<u64, RunRecord>, Vec<(Time, Time)>), GhError>;
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let read: Mutex<Vec<(usize, Day)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..THREADS.min(days.len()) {
            s.spawn(|| {
                while !failed.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&day) = days.get(i) else { break };
                    let mut found = BTreeMap::new();
                    let mut capped = Vec::new();
                    let answer = window(ask, repo, day, day + DAY_MS, &mut found, &mut capped)
                        .map(|()| (found, capped));
                    if answer.is_err() {
                        failed.store(true, Ordering::Relaxed);
                    }
                    read.lock().expect("not poisoned").push((i, answer));
                }
            });
        }
    });
    let mut read = read.into_inner().expect("not poisoned");
    read.sort_by_key(|(i, _)| *i);
    let mut found = BTreeMap::new();
    let mut capped = Vec::new();
    for (_, answer) in read {
        let (runs, windows) = answer?;
        found.extend(runs);
        capped.extend(windows);
    }
    let runs = found
        .into_values()
        .filter(|run: &RunRecord| {
            super::model::at(run.created_at.as_deref())
                .is_none_or(|created| created >= from && created < to)
        })
        .collect();
    Ok(RunList { runs, capped })
}

/// The runs created in `[start, end)` (milliseconds), into `found`.
fn window(
    ask: &dyn Ask,
    repo: &str,
    start: i64,
    end: i64,
    found: &mut BTreeMap<u64, RunRecord>,
    capped: &mut Vec<(Time, Time)>,
) -> Result<(), GhError> {
    let now = ask.now().millis();
    let keep = |body: &str| {
        let settled = end + RERUN_DAYS_MS <= now;
        if settled
            && serde_json::from_str::<RunsPage>(body)
                .is_ok_and(|page| page.workflow_runs.iter().all(RunRecord::completed))
        {
            Keep::Forever
        } else if end + SETTLED_MS <= now {
            Keep::Until(time(now + HOUR_MS))
        } else {
            Keep::Until(time(now + 5 * MINUTE_MS))
        }
    };
    // Both ends are included: the last second before `end`.
    let created = format!("{}..{}", second(start), second(end - 1000));
    let page = |n: u64| -> Result<RunsPage, GhError> {
        let path =
            format!("repos/{repo}/actions/runs?per_page={PER_PAGE}&created={created}&page={n}");
        let body = ask.get(&path, "", &keep)?;
        serde_json::from_str(&body).map_err(|e| GhError::Failed {
            path,
            why: format!("not a list of runs: {e}"),
        })
    };
    let first = page(1)?;
    if first.total_count > CAP && end - start > MIN_WINDOW_MS {
        let middle = start + (end - start) / 2 / 1000 * 1000;
        window(ask, repo, start, middle, found, capped)?;
        return window(ask, repo, middle, end, found, capped);
    }
    if first.total_count > CAP {
        capped.push((time(start), time(end)));
    }
    let pages = first.total_count.min(CAP).div_ceil(PER_PAGE);
    let mut runs = first.workflow_runs;
    for n in 2..=pages {
        let next = page(n)?;
        if next.workflow_runs.is_empty() {
            break;
        }
        runs.extend(next.workflow_runs);
    }
    for run in runs {
        found.insert(run.id, run);
    }
    Ok(())
}

/// Every job of `run`, every attempt, with its steps; the copies GitHub lists under a later
/// attempt of jobs that weren't run again are left out. Kept for good once the run and its jobs
/// are completed, by attempt, since a re-run makes a new one; not kept while in progress.
pub fn jobs(ask: &dyn Ask, repo: &str, run: &RunRecord) -> Result<Vec<JobRecord>, GhError> {
    let completed = run.completed();
    let keep = |body: &str| {
        let all_done = serde_json::from_str::<JobsPage>(body)
            .is_ok_and(|page| page.jobs.iter().all(|job| job.status == "completed"));
        if completed && all_done {
            Keep::Forever
        } else {
            Keep::Never
        }
    };
    let variant = format!("attempt={}", run.run_attempt);
    let mut jobs = Vec::new();
    // GitHub's most jobs per run is 256 per matrix, and a run has at most 1,000 jobs
    // (https://docs.github.com/en/actions/reference/limits): ten pages.
    for n in 1..=10 {
        let path = format!(
            "repos/{repo}/actions/runs/{}/jobs?filter=all&per_page={PER_PAGE}&page={n}",
            run.id
        );
        let body = ask.get(&path, &variant, &keep)?;
        let page: JobsPage = serde_json::from_str(&body).map_err(|e| GhError::Failed {
            path,
            why: format!("not a list of jobs: {e}"),
        })?;
        let empty = page.jobs.is_empty();
        jobs.extend(page.jobs);
        if empty || jobs.len() as u64 >= page.total_count {
            break;
        }
    }
    Ok(drop_carried_over(jobs))
}

/// `jobs` without the copies GitHub lists under a later attempt of jobs that weren't run again:
/// same name, same `started_at` and `completed_at` as in an earlier attempt.
pub fn drop_carried_over(jobs: Vec<JobRecord>) -> Vec<JobRecord> {
    let firsts: Vec<(String, u32, Option<String>, Option<String>)> = jobs
        .iter()
        .map(|j| {
            (
                j.name.clone(),
                j.run_attempt,
                j.started_at.clone(),
                j.completed_at.clone(),
            )
        })
        .collect();
    jobs.into_iter()
        .filter(|job| {
            job.run_attempt <= 1
                || job.started_at.is_none()
                || !firsts.iter().any(|(name, attempt, started, completed)| {
                    *attempt < job.run_attempt
                        && *name == job.name
                        && *started == job.started_at
                        && *completed == job.completed_at
                })
        })
        .collect()
}

/// What the repository says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Repository {
    pub private: bool,
    pub default_branch: String,
}

/// `repo`'s visibility and default branch; kept a day.
pub fn repository(ask: &dyn Ask, repo: &str) -> Result<Repository, GhError> {
    let path = format!("repos/{repo}");
    let until = Keep::Until(time(ask.now().millis() + DAY_MS));
    let body = ask.get(&path, "", &|_| until)?;
    serde_json::from_str(&body).map_err(|e| GhError::Failed {
        path,
        why: format!("not a repository: {e}"),
    })
}

/// `OWNER/NAME` of the `origin` remote of the checkout at `dir`, when it is on github.com:
/// `--repo`'s default. Read as init reads it.
pub fn origin_repo(dir: &Path) -> Option<String> {
    github(&crate::cmd::init::origin_repository(dir)?)
}

/// `--repo`'s value as `OWNER/NAME`: `OWNER/NAME` itself, or a github.com URL or remote.
pub fn parse_repo(text: &str) -> Option<String> {
    let text = text.trim();
    let name = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if let Some((owner, repo)) = text.split_once('/')
        && name(owner)
        && name(repo)
    {
        return Some(format!("{owner}/{repo}"));
    }
    github(&crate::cmd::init::repository_of(text)?)
}

/// `github.com/OWNER/NAME` to `OWNER/NAME`; other hosts, or deeper paths, nothing.
fn github(repository: &str) -> Option<String> {
    let path = repository.strip_prefix("github.com/")?;
    (path.split('/').count() == 2).then(|| path.to_string())
}

fn time(ms: i64) -> Time {
    Time::from_millis(ms).unwrap_or_else(|_| Time::from_millis(0).expect("the epoch"))
}

/// A time as GitHub's `created` filter takes it, to the second.
fn second(ms: i64) -> String {
    time(ms)
        .timestamp()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Answers from a function of the request; notes each request.
    struct Fake<F> {
        answer: F,
        asked: Mutex<Vec<String>>,
        now: Time,
    }

    impl<F: Fn(&str) -> Result<String, GhError> + Sync> Ask for Fake<F> {
        fn get(
            &self,
            path: &str,
            variant: &str,
            _keep: &dyn Fn(&str) -> Keep,
        ) -> Result<String, GhError> {
            self.asked.lock().unwrap().push(format!("{path}#{variant}"));
            (self.answer)(path)
        }
        fn now(&self) -> Time {
            self.now
        }
    }

    fn fake<F: Fn(&str) -> Result<String, GhError> + Sync>(answer: F) -> Fake<F> {
        Fake {
            answer,
            asked: Mutex::new(Vec::new()),
            now: Time::parse("2026-12-16T12:00:00Z").unwrap(),
        }
    }

    fn t(text: &str) -> Time {
        Time::parse(text).unwrap()
    }

    /// A query's value.
    fn query<'a>(path: &'a str, name: &str) -> &'a str {
        let (_, query) = path.split_once('?').unwrap();
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(&format!("{name}=")))
            .unwrap()
    }

    /// GitHub's runs list over `created` times (milliseconds), newest first, capped as GitHub
    /// caps it.
    fn runs_list(path: &str, created: &[i64]) -> String {
        let (from, to) = query(path, "created").split_once("..").unwrap();
        let (from, to) = (t(from).millis(), t(to).millis());
        let page: usize = query(path, "page").parse().unwrap();
        let mut matching: Vec<(u64, i64)> = created
            .iter()
            .enumerate()
            .filter(|(_, c)| (from..=to).contains(*c))
            .map(|(i, c)| (i as u64 + 1, *c))
            .collect();
        matching.reverse();
        let total = matching.len();
        let runs: Vec<String> = matching
            .into_iter()
            .take(CAP as usize)
            .skip((page - 1) * 100)
            .take(100)
            .map(|(id, c)| {
                format!(
                    r#"{{"id":{id},"workflow_id":1,"head_sha":"s","status":"completed","created_at":"{}"}}"#,
                    time(c)
                )
            })
            .collect();
        format!(
            r#"{{"total_count":{total},"workflow_runs":[{}]}}"#,
            runs.join(",")
        )
    }

    // covers: C-211
    #[test]
    fn a_window_over_a_thousand_runs_is_halved_until_each_is_read_whole() {
        // 2,500 runs on 2026-12-01, one every 30 seconds from 02:00; 3 on 2026-12-02.
        let base = t("2026-12-01T02:00:00Z").millis();
        let mut created: Vec<i64> = (0..2500).map(|i| base + i * 30_000).collect();
        created.extend([
            t("2026-12-02T00:00:00Z").millis(),
            t("2026-12-02T10:00:00Z").millis(),
            t("2026-12-02T23:59:59Z").millis(),
        ]);
        let ask = fake(|path: &str| Ok(runs_list(path, &created)));
        let list = runs(
            &ask,
            "acme/shop",
            t("2026-12-01T00:00:00Z"),
            t("2026-12-03T00:00:00Z"),
        )
        .unwrap();
        assert_eq!(list.runs.len(), 2503);
        assert!(list.capped.is_empty());
        assert!(list.runs.windows(2).all(|w| w[0].id < w[1].id));
        let asked = ask.asked.lock().unwrap().clone();
        // The day (2,500) is split into halves (1,200 and 1,300), then quarters; a window is read
        // past its first page only once it is under the cap.
        // Days are read side by side: the order holds within a day.
        let firsts: Vec<&str> = asked
            .iter()
            .filter(|p| p.contains("page=1#") && p.contains("created=2026-12-01"))
            .map(|p| query(p, "created"))
            .collect();
        assert_eq!(
            firsts,
            [
                "2026-12-01T00:00:00Z..2026-12-01T23:59:59Z",
                "2026-12-01T00:00:00Z..2026-12-01T11:59:59Z",
                "2026-12-01T00:00:00Z..2026-12-01T05:59:59Z",
                "2026-12-01T06:00:00Z..2026-12-01T11:59:59Z",
                "2026-12-01T12:00:00Z..2026-12-01T23:59:59Z",
                "2026-12-01T12:00:00Z..2026-12-01T17:59:59Z",
                "2026-12-01T18:00:00Z..2026-12-01T23:59:59Z",
            ]
        );
        assert!(asked.contains(
            &"repos/acme/shop/actions/runs?per_page=100&created=2026-12-02T00:00:00Z..2026-12-02T23:59:59Z&page=1#".to_string()
        ));
        assert!(asked.contains(
            &"repos/acme/shop/actions/runs?per_page=100&created=2026-12-01T00:00:00Z..2026-12-01T23:59:59Z&page=1#".to_string()
        ));
        // Runs from 02:00 to 22:49:30: 480 in the first quarter, five pages; 720 in the second,
        // eight.
        let pages = |window: &str| asked.iter().filter(|p| p.contains(window)).count();
        assert_eq!(pages("2026-12-01T00:00:00Z..2026-12-01T05:59:59Z"), 5);
        assert_eq!(pages("2026-12-01T06:00:00Z..2026-12-01T11:59:59Z"), 8);
    }

    // covers: C-211
    #[test]
    fn runs_outside_the_period_or_read_twice_are_dropped() {
        let created = [
            t("2026-12-01T09:59:59Z").millis(),
            t("2026-12-01T10:00:00Z").millis(),
            t("2026-12-01T18:00:00Z").millis(),
        ];
        let ask = fake(|path: &str| Ok(runs_list(path, &created)));
        let list = runs(
            &ask,
            "acme/shop",
            t("2026-12-01T10:00:00Z"),
            t("2026-12-01T18:00:00Z"),
        )
        .unwrap();
        assert_eq!(list.runs.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
        // The same run in two answers counts once.
        let mut found = BTreeMap::new();
        let mut capped = Vec::new();
        let start = t("2026-12-01T00:00:00Z").millis();
        window(
            &ask,
            "acme/shop",
            start,
            start + DAY_MS,
            &mut found,
            &mut capped,
        )
        .unwrap();
        window(
            &ask,
            "acme/shop",
            start,
            start + DAY_MS,
            &mut found,
            &mut capped,
        )
        .unwrap();
        assert_eq!(found.len(), 3);
    }

    // covers: C-211
    #[test]
    fn a_window_that_cant_be_split_further_is_reported() {
        // 1,500 runs in the same second.
        let at = t("2026-12-01T03:00:00Z").millis();
        let created = vec![at; 1500];
        let ask = fake(|path: &str| Ok(runs_list(path, &created)));
        let list = runs(
            &ask,
            "acme/shop",
            t("2026-12-01T00:00:00Z"),
            t("2026-12-02T00:00:00Z"),
        )
        .unwrap();
        assert_eq!(list.runs.len(), 1000);
        assert_eq!(list.capped.len(), 1);
        let (from, to) = list.capped[0];
        assert!(from.millis() <= at && at < to.millis());
        assert!(to.millis() - from.millis() <= MIN_WINDOW_MS);
    }

    #[test]
    fn answers_are_kept_by_how_settled_they_are() {
        let now = t("2026-12-16T12:00:00Z").millis();
        let kept = std::sync::Mutex::new(Vec::new());
        struct Keeper<'a> {
            kept: &'a Mutex<Vec<Keep>>,
            now: Time,
            body: String,
        }
        impl Ask for Keeper<'_> {
            fn get(
                &self,
                _: &str,
                _: &str,
                keep: &dyn Fn(&str) -> Keep,
            ) -> Result<String, GhError> {
                self.kept.lock().unwrap().push(keep(&self.body));
                Ok(self.body.clone())
            }
            fn now(&self) -> Time {
                self.now
            }
        }
        let body = r#"{"total_count":1,"workflow_runs":[{"id":1,"workflow_id":1,"head_sha":"s","status":"completed"}]}"#;
        let ask = Keeper {
            kept: &kept,
            now: time(now),
            body: body.into(),
        };
        let mut found = BTreeMap::new();
        let mut capped = Vec::new();
        let day = |d: i64| now.div_euclid(DAY_MS) * DAY_MS - d * DAY_MS;
        // Older than re-runs can reach: forever. A week old: an hour. Today: five minutes.
        for d in [40, 7, 0] {
            window(
                &ask,
                "a/b",
                day(d),
                day(d) + DAY_MS,
                &mut found,
                &mut capped,
            )
            .unwrap();
        }
        let in_progress = Keeper {
            kept: &kept,
            now: time(now),
            body: body.replace("completed", "in_progress"),
        };
        window(
            &in_progress,
            "a/b",
            day(40),
            day(39),
            &mut found,
            &mut capped,
        )
        .unwrap();
        assert_eq!(
            *kept.lock().unwrap(),
            [
                Keep::Forever,
                Keep::Until(time(now + HOUR_MS)),
                Keep::Until(time(now + 5 * MINUTE_MS)),
                Keep::Until(time(now + HOUR_MS)),
            ]
        );
    }

    // covers: C-211
    #[test]
    fn real_runs_deserialize() {
        let page: RunsPage =
            serde_json::from_str(include_str!("testdata/runs-hushrun.json")).unwrap();
        assert_eq!(page.workflow_runs.len(), 4);
        let rerun = &page.workflow_runs[0];
        assert_eq!(rerun.id, 45661173388);
        assert_eq!(rerun.path, ".github/workflows/ci.yml");
        assert_eq!(rerun.event, "pull_request");
        assert_eq!(rerun.run_attempt, 2);
        assert!(rerun.completed());
        assert_eq!(rerun.conclusion.as_deref(), Some("success"));
        assert_eq!(rerun.tree().map(str::len), Some(40));
        assert!(rerun.pull_requests.is_empty());
        assert!(rerun.run_started_at.is_some() && rerun.created_at.is_some());
        let events: Vec<&str> = page
            .workflow_runs
            .iter()
            .map(|r| r.event.as_str())
            .collect();
        assert_eq!(events, ["pull_request", "push", "schedule", "workflow_run"]);
    }

    // covers: C-211
    #[test]
    fn jobs_of_every_attempt_without_the_copies() {
        let fixture = include_str!("testdata/jobs-hushrun.json");
        let ask = fake(|_: &str| Ok(fixture.to_string()));
        let page: RunsPage =
            serde_json::from_str(include_str!("testdata/runs-hushrun.json")).unwrap();
        let run = &page.workflow_runs[0];
        let jobs = jobs(&ask, "hushrun/hushrun", run).unwrap();
        // rustfmt passed in attempt 1 and was listed again under attempt 2 with attempt 1's
        // times: a copy. test (ubuntu-latest) failed, then ran again.
        let names: Vec<(&str, u32)> = jobs
            .iter()
            .map(|j| (j.name.as_str(), j.run_attempt))
            .collect();
        assert_eq!(
            names,
            [
                ("rustfmt", 1),
                ("test (ubuntu-latest)", 1),
                ("test (ubuntu-latest)", 2)
            ]
        );
        assert_eq!(jobs[0].labels, ["ubuntu-latest"]);
        assert_eq!(jobs[0].steps[0].name, "Set up job");
        assert_eq!(
            jobs[0].steps[3].name,
            "Run hushrun run fmt -- cargo fmt --all --check"
        );
        assert!(jobs[0].steps[3].ms().is_some());
        assert_eq!(
            *ask.asked.lock().unwrap(),
            [
                "repos/hushrun/hushrun/actions/runs/45661173388/jobs?filter=all&per_page=100&page=1#attempt=2"
            ]
        );
    }

    // covers: C-211
    #[test]
    fn jobs_are_read_page_by_page_and_kept_only_once_done() {
        let job = |id: u64, status: &str| {
            format!(r#"{{"id":{id},"run_id":7,"name":"j{id}","status":"{status}"}}"#)
        };
        let page = |n: u64| -> String {
            let jobs: Vec<String> = (1..=150)
                .skip(((n - 1) * 100) as usize)
                .take(100)
                .map(|id| job(id, "completed"))
                .collect();
            format!(r#"{{"total_count":150,"jobs":[{}]}}"#, jobs.join(","))
        };
        let ask = fake(|path: &str| Ok(page(query(path, "page").parse().unwrap())));
        let run: RunRecord = serde_json::from_str(
            r#"{"id":7,"workflow_id":1,"head_sha":"s","status":"completed","run_attempt":1}"#,
        )
        .unwrap();
        assert_eq!(jobs(&ask, "a/b", &run).unwrap().len(), 150);
        assert_eq!(ask.asked.lock().unwrap().len(), 2);

        let completed = |run: &RunRecord, body: &str| {
            let kept = Mutex::new(None);
            struct One<'a>(&'a Mutex<Option<Keep>>, String);
            impl Ask for One<'_> {
                fn get(
                    &self,
                    _: &str,
                    _: &str,
                    keep: &dyn Fn(&str) -> Keep,
                ) -> Result<String, GhError> {
                    *self.0.lock().unwrap() = Some(keep(&self.1));
                    Ok(self.1.clone())
                }
                fn now(&self) -> Time {
                    Time::from_millis(0).unwrap()
                }
            }
            jobs(&One(&kept, body.into()), "a/b", run).unwrap();
            kept.into_inner().unwrap().unwrap()
        };
        let done = format!(r#"{{"total_count":1,"jobs":[{}]}}"#, job(1, "completed"));
        let going = format!(r#"{{"total_count":1,"jobs":[{}]}}"#, job(1, "in_progress"));
        assert_eq!(completed(&run, &done), Keep::Forever);
        assert_eq!(completed(&run, &going), Keep::Never);
        let mut running = run.clone();
        running.status = "in_progress".into();
        assert_eq!(completed(&running, &done), Keep::Never);
    }

    // covers: C-211
    #[cfg(unix)]
    #[test]
    fn a_rerun_reads_a_completed_runs_jobs_from_the_cache_even_offline() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("jobs.json");
        std::fs::write(&fixture, include_str!("testdata/jobs-hushrun.json")).unwrap();
        let program = dir.path().join("gh");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho x >> \"$(dirname \"$0\")/calls\"\nprintf 'HTTP/2.0 200 OK\\r\\nX-Ratelimit-Remaining: 4000\\r\\n\\r\\n'\ncat '{}'\n",
                fixture.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let page: RunsPage =
            serde_json::from_str(include_str!("testdata/runs-hushrun.json")).unwrap();
        let run = &page.workflow_runs[0];
        let cache = dir.path().join("cache");
        let now = Time::parse("2026-12-16T12:00:00Z").unwrap();
        let online = Gh::new(program, super::super::cache::Cache::new(&cache), false, now);
        let first = jobs(&online, "hushrun/hushrun", run).unwrap();
        assert_eq!(first.len(), 3);
        assert_eq!(online.cache().counts(), (0, 1));
        let offline = Gh::new(
            "/nonexistent/gh".into(),
            super::super::cache::Cache::new(&cache),
            true,
            now,
        );
        assert_eq!(jobs(&offline, "hushrun/hushrun", run).unwrap(), first);
        assert_eq!(offline.cache().counts(), (1, 0));
        // Another attempt of the same run is a question the cache can't answer.
        let mut again = run.clone();
        again.run_attempt = 3;
        assert!(matches!(
            jobs(&offline, "hushrun/hushrun", &again),
            Err(GhError::NotCached { .. })
        ));
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 1);
    }

    #[test]
    fn a_deleted_run_is_not_found() {
        let ask = fake(|path: &str| Err(GhError::NotFound { path: path.into() }));
        let run: RunRecord =
            serde_json::from_str(r#"{"id":7,"workflow_id":1,"head_sha":"s"}"#).unwrap();
        assert!(matches!(
            jobs(&ask, "a/b", &run),
            Err(GhError::NotFound { .. })
        ));
    }

    #[test]
    fn the_repository_says_its_visibility_and_default_branch() {
        // Trimmed from `gh api repos/hushrun/hushrun`.
        let ask = fake(|_: &str| {
            Ok(r#"{"id":1,"name":"hushrun","private":false,"visibility":"public","default_branch":"main"}"#.into())
        });
        assert_eq!(
            repository(&ask, "hushrun/hushrun").unwrap(),
            Repository {
                private: false,
                default_branch: "main".into()
            }
        );
    }

    #[test]
    fn repositories_are_named_owner_slash_name() {
        for (text, want) in [
            ("acme/shop", Some("acme/shop")),
            ("acme/shop.js", Some("acme/shop.js")),
            ("https://github.com/acme/shop.git", Some("acme/shop")),
            ("git@github.com:acme/shop.git", Some("acme/shop")),
            ("https://gitlab.com/acme/shop", None),
            ("acme", None),
            ("acme/shop/extra", None),
            ("../shop", None),
        ] {
            assert_eq!(parse_repo(text).as_deref(), want, "{text}");
        }
    }

    #[test]
    fn the_origin_remote_names_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "{args:?}");
        };
        git(&["init", "-q"]);
        assert_eq!(origin_repo(dir.path()), None);
        git(&["remote", "add", "origin", "git@github.com:acme/shop.git"]);
        assert_eq!(origin_repo(dir.path()).as_deref(), Some("acme/shop"));
        git(&[
            "remote",
            "set-url",
            "origin",
            "https://gitlab.com/acme/shop",
        ]);
        assert_eq!(origin_repo(dir.path()), None);
    }
}
