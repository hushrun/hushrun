//! `hushrun repeats` (C-211): from a GitHub repository's own CI history, per check, how much of
//! CI's work ran again on files that had already passed it, which hushrun would have skipped
//! (measured), apart from an estimate of the same checks run while the code was written, on a
//! laptop or in an agent's sandbox. Two halves, always shown apart, and their total.
//!
//! It asks GitHub through `gh`, signed in as the person: hushrun never handles a token. It keeps
//! GitHub's answers and a blobless clone of the repository in a cache folder, so a rerun asks
//! again only for what changed, and `--offline` asks nothing. It writes nothing to the
//! repository and talks to no hushrun server.
//!
//! The parts, in the order a run goes through them:
//!
//! - [`gh`]: finding `gh`, asking it, and the disk cache of its answers ([`cache`]);
//! - [`fetch`]: the runs of the window, split so no query reaches GitHub's 1,000, and their jobs;
//! - [`clone`]: the blobless clone: a workflow file at a commit, a tree's entries, commits;
//! - [`mapping`]: an API job and its steps to a YAML job and steps, and a step to a check;
//!   [`deploys`]: what deploys or publishes, never counted;
//! - [`scopes`]: a check's scope, and its key at a tree, from blob ids, without a checkout;
//! - [`decide`]: which step executions are repeats;
//! - [`money`]: runner classes, minutes, list prices, time to green;
//! - [`agents`]: evidence that a coding agent wrote a pushed version, and the estimate;
//! - [`output`]: the text, and the JSON ([`model::Report`], `hushrun-repeats/v1`).

pub mod agents;
pub mod cache;
pub mod clone;
pub mod decide;
pub mod deploys;
pub mod fetch;
pub mod gh;
pub mod mapping;
pub mod model;
pub mod money;
pub mod output;
pub mod scopes;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use hushrun_core::time::Time;

use crate::cli::{GlobalOpts, RepeatsArgs};
use crate::exit::{CmdResult, Exit, Failure};
use crate::output::Format;

use cache::Cache;
use clone::{Blobless, CloneError};
use fetch::THREADS;
use gh::{Gh, GhError};
use model::{
    CommitInfo, Execution, Identity, JobMap, JobRecord, JobStatus, MappingRow, NotCounted,
    ReadCounts, Report, RunRecord, SCHEMA, StepIs, TreeEntry,
};
use scopes::{CheckScope, Scoper};

/// The most commits read between two pushed versions of a branch, for the agent evidence.
const COMMITS: usize = 100;
/// The longest window, in days (C-211).
const MOST_DAYS: u32 = 90;
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: f64 = 3_600_000.0;

/// `hushrun repeats`.
pub fn run(global: &GlobalOpts, args: &RepeatsArgs) -> CmdResult {
    let inputs = Inputs::of(global, args)?;
    let quiet = global.quiet > 0;
    let progress = |line: &str| {
        if !quiet {
            eprintln!("hushrun: {line}");
        }
    };
    let report = report(&inputs, &progress)?;
    match global.format {
        Format::Json => {
            let json = serde_json::to_string_pretty(&output::json(&report))
                .map_err(|e| Failure::from(anyhow!(e)))?;
            println!("{json}");
        }
        _ => print!("{}", output::text(&report)),
    }
    Ok(Exit::Ok)
}

/// What one answer is asked for.
#[derive(Debug, Clone)]
pub struct Inputs {
    /// `OWNER/NAME`.
    pub repository: String,
    pub days: u32,
    /// The window ends here.
    pub now: Time,
    /// `--cache DIR`; else hushrun's cache folder.
    pub cache: Option<PathBuf>,
    pub offline: bool,
    pub min_hours: f64,
    /// What starts gh.
    pub gh: PathBuf,
    /// Stop reading jobs past this, and answer nothing: init's budget (C-16).
    pub deadline: Option<Instant>,
    /// Look for evidence of coding agents in the commits; init, which shows the measured half
    /// only, doesn't.
    pub estimate: bool,
    /// A checkout of the repository to take init's proposal from, instead of the clone's head:
    /// init's own.
    pub checkout: Option<PathBuf>,
}

impl Inputs {
    /// From the command line: the repository named, else `origin`'s; the flags checked.
    fn of(global: &GlobalOpts, args: &RepeatsArgs) -> Result<Inputs, Failure> {
        if args.days == 0 || args.days > MOST_DAYS {
            return Err(Failure::usage(anyhow!(
                "--days is 1 to {MOST_DAYS}, not {}",
                args.days
            )));
        }
        if !(args.min_hours >= 0.0 && args.min_hours.is_finite()) {
            return Err(Failure::usage(anyhow!(
                "--min-hours is a number of hours, 0 or more"
            )));
        }
        let repository = match &args.repository {
            Some(text) => fetch::parse_repo(text).ok_or_else(|| {
                Failure::usage(anyhow!(
                    "{text} isn't a GitHub repository: name it as OWNER/NAME"
                ))
            })?,
            None => {
                let start = match &global.repo {
                    Some(dir) => dir.clone(),
                    None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                };
                fetch::origin_repo(&start).ok_or_else(|| {
                    Failure::usage(anyhow!(
                        "this isn't a checkout of a GitHub repository: name it: hushrun repeats OWNER/NAME"
                    ))
                })?
            }
        };
        let now = match &global.now {
            Some(text) => Time::parse(text).map_err(Failure::usage)?,
            None => Time::from_timestamp(jiff::Timestamp::now()),
        };
        Ok(Inputs {
            repository,
            days: args.days,
            now,
            cache: args.cache.clone(),
            offline: args.offline,
            min_hours: args.min_hours,
            gh: gh::program(),
            deadline: None,
            estimate: true,
            checkout: None,
        })
    }
}

/// The answer for `inputs`: everything read from GitHub and the clone, then [`assemble`]d.
/// `progress` gets a line now and then while it works.
pub fn report(inputs: &Inputs, progress: &(dyn Fn(&str) + Sync)) -> Result<Report, Failure> {
    let repo = inputs.repository.as_str();
    let folder = cache::folder(repo, inputs.cache.as_deref()).ok_or_else(|| {
        Failure::usage(anyhow!(
            "hushrun has no cache folder here (HUSHRUN_CACHE_DIR is empty): name one with --cache DIR"
        ))
    })?;
    let gh = Gh::new(
        inputs.gh.clone(),
        Cache::new(&folder),
        inputs.offline,
        inputs.now,
    );
    gh.check().map_err(|e| failure(repo, e))?;
    let until = inputs.now;
    let from = Time::from_millis(until.millis() - i64::from(inputs.days) * DAY_MS)
        .map_err(|e| Failure::usage(anyhow!(e)))?;
    let repository = match fetch::repository(&gh, repo) {
        Ok(found) => Some(found),
        // Offline, and never asked: its visibility is unknown, and its default branch is the
        // clone's.
        Err(GhError::NotCached { .. }) => None,
        Err(e) => return Err(failure(repo, e)),
    };
    progress(&format!("reading the runs of {repo} since {}…", day(from)));
    let list = fetch::runs(&gh, repo, from, until).map_err(|e| match e {
        GhError::NotCached { .. } => Failure::usage(anyhow!(
            "--offline, and the cache has no runs of {repo} for these {} days: run it once without --offline",
            inputs.days
        )),
        e => failure(repo, e),
    })?;

    // The jobs, while the clone is made or brought up to date beside them, in a thread of its
    // own: with a deadline, the answer doesn't wait for a clone that takes longer.
    let pending_clone = match &inputs.checkout {
        Some(_) => None,
        None => {
            let (sender, receiver) = mpsc::channel();
            let (folder, url, offline) = (folder.clone(), clone::url(repo), inputs.offline);
            std::thread::spawn(move || {
                let _ = sender.send(Blobless::open(&folder, &url, offline));
            });
            Some(receiver)
        }
    };
    let jobs = read_jobs(&gh, repo, &list.runs, inputs.deadline, progress);
    if jobs.out_of_time {
        return Err(out_of_time(repo));
    }
    let clone = match (pending_clone, &inputs.checkout) {
        (None, Some(dir)) => Blobless::local(dir),
        (Some(receiver), _) => {
            let opened = match inputs.deadline {
                Some(deadline) => receiver
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| out_of_time(repo))?,
                None => receiver
                    .recv()
                    .map_err(|_| Failure::from(anyhow!("cloning {repo} stopped unexpectedly")))?,
            };
            match opened {
                Ok(clone) => clone,
                Err(CloneError::NotCached) => {
                    return Err(Failure::usage(anyhow!(
                        "--offline, and the cache has no clone of {repo} yet: run it once without --offline"
                    )));
                }
                Err(CloneError::Git(why)) => return Err(Failure::from(anyhow!("{why}"))),
            }
        }
        (None, None) => unreachable!("a clone is opened unless a checkout is given"),
    };
    if let Some(branch) = repository.as_ref().map(|r| r.default_branch.as_str())
        && inputs.checkout.is_none()
    {
        clone.set_default_branch(branch);
    }

    let scoper = match &inputs.checkout {
        Some(dir) => Scoper::from_init(dir).unwrap_or_else(|_| Scoper::whole_tree()),
        None => {
            let head = clone.head();
            let policy = head
                .as_ref()
                .and_then(|head| clone.show(&head.sha, hushrun_core::policy::POLICY_FILE));
            Scoper::at_head(repo, policy.as_deref().map(str::as_bytes), || {
                progress("reading init's proposal at the head of the default branch…");
                clone.checkout_head().ok()
            })
        }
    };
    let (cached, asked) = gh.cache().counts();
    let read = Read {
        counts: ReadCounts {
            runs_unreadable: jobs.unreadable,
            runs_not_read_rate_limit: jobs.rate_limited,
            rate_limit_resets: jobs.resets.map(rfc3339),
            runs_in_progress: jobs.in_progress,
            runs_not_repository_workflows: jobs.not_repository,
            cached,
            asked,
            ..ReadCounts::default()
        },
        runs: list.runs,
        jobs: jobs.by_run,
        capped: list.capped,
        private: repository.map(|r| r.private),
    };
    let window = Window {
        repository: repo.to_string(),
        days: inputs.days,
        from,
        until,
        min_hours: inputs.min_hours,
    };
    Ok(assemble(
        &window,
        read,
        &clone,
        &scoper,
        inputs.estimate,
        progress,
    ))
}

/// The deadline passed before the answer was whole: init's budget ran out (C-16).
fn out_of_time(repo: &str) -> Failure {
    Failure::from(anyhow!("out of time reading {repo}'s CI"))
}

/// gh's error as the command's failure: what the person must do is a usage error (C-211).
fn failure(repo: &str, e: GhError) -> Failure {
    match e {
        GhError::NotInstalled | GhError::NotSignedIn => Failure::usage(anyhow!(e)),
        GhError::NotFound { .. } => Failure::usage(anyhow!(
            "GitHub has no repository {repo} that gh can see: check the name, or sign gh in as someone who can see it (gh auth login)"
        )),
        GhError::RateLimited { .. } => Failure::from(anyhow!(
            "{e}: run it again then; what was read is in the cache"
        )),
        e => Failure::from(anyhow!(e)),
    }
}

/// The jobs read, and what couldn't be.
#[derive(Debug, Default)]
struct Jobs {
    by_run: HashMap<u64, Vec<JobRecord>>,
    unreadable: u64,
    rate_limited: u64,
    resets: Option<Time>,
    in_progress: u64,
    not_repository: u64,
    out_of_time: bool,
}

/// The jobs of `runs`, [`THREADS`] at a time; runs still in progress and runs of GitHub's own
/// workflows aren't read. Once the rate limit runs low, or `deadline` passes, no more are asked.
fn read_jobs(
    gh: &Gh,
    repo: &str,
    runs: &[RunRecord],
    deadline: Option<Instant>,
    progress: &(dyn Fn(&str) + Sync),
) -> Jobs {
    let mut jobs = Jobs::default();
    let mut todo = Vec::new();
    for run in runs {
        if !is_repository_workflow(&run.path) {
            jobs.not_repository += 1;
        } else if !run.completed() {
            jobs.in_progress += 1;
        } else {
            todo.push(run);
        }
    }
    if todo.is_empty() {
        return jobs;
    }
    progress(&format!(
        "reading the jobs of {} runs…",
        thousands(todo.len())
    ));
    // The count left, again, before the batch: so a low one stops it at once.
    if let Err(GhError::RateLimited { resets }) = gh.check() {
        jobs.rate_limited = todo.len() as u64;
        jobs.resets = resets;
        return jobs;
    }
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let found = Mutex::new(Vec::new());
    let step = (todo.len() / 10).max(100);
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(run) = todo.get(i) else { break };
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        stop.store(true, Ordering::Relaxed);
                        break;
                    }
                    let answer = fetch::jobs(gh, repo, run);
                    if matches!(answer, Err(GhError::RateLimited { .. })) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    found.lock().expect("not poisoned").push((run.id, answer));
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(deadline) = deadline {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if hopeless(n, todo.len(), started.elapsed(), left) {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                    if n.is_multiple_of(step) && n < todo.len() {
                        progress(&format!(
                            "read the jobs of {} of {} runs",
                            thousands(n),
                            thousands(todo.len())
                        ));
                    }
                }
            });
        }
    });
    let found = found.into_inner().expect("not poisoned");
    let (mut answered, mut limited) = (0, false);
    for (id, answer) in found {
        match answer {
            Ok(list) => {
                answered += 1;
                jobs.by_run.insert(id, list);
            }
            Err(GhError::RateLimited { resets }) => {
                limited = true;
                jobs.resets = resets.or(jobs.resets);
            }
            Err(_) => {
                answered += 1;
                jobs.unreadable += 1;
            }
        }
    }
    let unread = (todo.len() - answered) as u64;
    // Not read for the rate limit, or, with a deadline, for the time.
    if deadline.is_some() && unread > 0 && !limited {
        jobs.out_of_time = true;
    } else {
        jobs.rate_limited = unread;
    }
    jobs
}

/// Whether, at the pace of the first `done` of `total` runs read in `elapsed`, the rest can't be
/// read in the time `left`: then a deadline's caller gets its fallback now, not at the deadline.
fn hopeless(done: usize, total: usize, elapsed: Duration, left: Duration) -> bool {
    // Too few to judge the pace by; the cache answers some at once, GitHub others in a second.
    if done < 2 * THREADS || done >= total {
        return false;
    }
    let rest = (total - done) as f64;
    elapsed.as_secs_f64() / done as f64 * rest > left.as_secs_f64()
}

/// A run's workflow is a file of the repository; GitHub's own (`dynamic/…`) aren't.
fn is_repository_workflow(path: &str) -> bool {
    path.starts_with(".github/workflows/")
}

// ---------------------------------------------------------------------------------------------
// From what was read to the answer: no GitHub, no git, only what `Files` gives.
// ---------------------------------------------------------------------------------------------

/// The window asked about.
#[derive(Debug, Clone)]
pub struct Window {
    pub repository: String,
    pub days: u32,
    pub from: Time,
    pub until: Time,
    pub min_hours: f64,
}

/// What was read of GitHub.
#[derive(Debug, Clone, Default)]
pub struct Read {
    /// Every run created in the window.
    pub runs: Vec<RunRecord>,
    /// The jobs of the runs whose jobs were read, by run id.
    pub jobs: HashMap<u64, Vec<JobRecord>>,
    /// What couldn't be read; [`assemble`] adds the runs, jobs and steps.
    pub counts: ReadCounts,
    /// Windows GitHub gave only their newest 1,000 runs of.
    pub capped: Vec<(Time, Time)>,
    pub private: Option<bool>,
}

/// What the clone gives: a file at a commit, a tree's entries, the commits between two.
pub trait Files {
    /// Brings the commits of `shas` it hasn't, at once, before they are asked about one by one.
    fn prefetch(&self, _shas: &[&str]) {}
    fn show(&self, sha: &str, path: &str) -> Option<String>;
    fn tree(&self, tree: &str, commit: &str) -> Option<Vec<TreeEntry>>;
    fn commits(&self, from: Option<&str>, to: &str, limit: usize) -> Option<Vec<CommitInfo>>;
}

impl Files for Blobless {
    fn prefetch(&self, shas: &[&str]) {
        Blobless::prefetch(self, shas);
    }
    fn show(&self, sha: &str, path: &str) -> Option<String> {
        Blobless::show(self, sha, path)
    }
    fn tree(&self, tree: &str, commit: &str) -> Option<Vec<TreeEntry>> {
        Blobless::tree(self, tree, commit)
    }
    fn commits(&self, from: Option<&str>, to: &str, limit: usize) -> Option<Vec<CommitInfo>> {
        Blobless::commits(self, from, to, limit)
    }
}

/// An execution before its scope's key is known.
struct Pending {
    execution: Execution,
    scope: CheckScope,
}

/// The answer from what was read: each run's jobs mapped to its workflow file at its commit,
/// each check step an execution with its scope's key at the run's tree, then the decision, the
/// minutes, time to green, and, when `estimate`, the evidence of coding agents.
pub fn assemble(
    window: &Window,
    read: Read,
    files: &dyn Files,
    scoper: &Scoper,
    estimate: bool,
    progress: &dyn Fn(&str),
) -> Report {
    let mut counts = read.counts;
    counts.runs = read.runs.len() as u64;
    let mut rows = Rows::default();
    let mut not_counted = NotCountedBy::default();
    let mut pending = Vec::new();
    let mut workflows = Workflows::default();
    let mut runs: Vec<&RunRecord> = read
        .runs
        .iter()
        .filter(|run| read.jobs.contains_key(&run.id))
        .collect();
    runs.sort_by_key(|run| run.id);
    let job_count: usize = runs.iter().map(|run| read.jobs[&run.id].len()).sum();
    if !runs.is_empty() {
        progress(&format!(
            "reading the commits of {} runs…",
            thousands(runs.len())
        ));
        let shas: Vec<&str> = runs.iter().map(|run| run.head_sha.as_str()).collect();
        files.prefetch(&shas);
    }
    if job_count > 0 {
        progress(&format!(
            "mapping {} jobs to their workflow files…",
            thousands(job_count)
        ));
    }
    for run in &runs {
        let jobs = &read.jobs[&run.id];
        let parsed = workflows.at(files, run);
        for (job, map) in jobs.iter().zip(mapping::map_jobs(&parsed, run, jobs)) {
            counts.jobs += 1;
            counts.steps += job.steps.len() as u64;
            add_job(
                run,
                job,
                &map,
                scoper,
                &mut rows,
                &mut not_counted,
                &mut pending,
            );
        }
    }
    for (path, runs) in not_repository_workflows(&read.runs) {
        rows.add(
            MappingRow {
                workflow: path,
                job: String::new(),
                step: None,
                check: None,
                scope: None,
                counted: false,
                why: Some("not a repository workflow".into()),
                executions: 0,
            },
            runs,
        );
    }

    let executions = keyed(pending, files, scoper, progress);
    let verdicts = decide::decide(&executions);
    let mut measured = money::measure(&executions, &verdicts, read.private);
    measured.not_counted = not_counted.into_list();
    let all_jobs: Vec<JobRecord> = runs
        .iter()
        .flat_map(|run| read.jobs[&run.id].iter().cloned())
        .collect();
    measured.time_to_green = money::time_to_green(&read.runs, &all_jobs, &executions, &verdicts);

    let mut versions = agents::pushed_versions(&executions);
    if estimate && !versions.is_empty() {
        progress(&format!(
            "reading the commits of {} pushed versions…",
            thousands(versions.len())
        ));
        for v in &mut versions {
            // Without the version before it, only its own commit: the branch's older history
            // isn't this version's.
            let limit = if v.previous_sha.is_some() { COMMITS } else { 1 };
            let commits = files
                .commits(v.previous_sha.as_deref(), &v.head_sha, limit)
                .unwrap_or_default();
            v.agents = agents::evidence(&commits, v.branch.as_deref());
        }
    }
    let estimated = agents::estimate(&versions);

    let scopes_from = scoper.source().to_string();
    let mut assumptions = output::assumptions(&scopes_from, &measured.prices);
    assumptions.extend(scoper.notes().iter().cloned());
    if !read.capped.is_empty() {
        let windows: Vec<String> = read
            .capped
            .iter()
            .map(|(from, to)| format!("{} to {}", rfc3339(*from), rfc3339(*to)))
            .collect();
        assumptions.push(format!(
            "GitHub lists at most 1,000 runs for a query: {} had more, and only the newest \
             1,000 of each were read ({}).",
            plural(windows.len(), "window", "windows"),
            windows.join(", ")
        ));
    }
    let total = output::total(&measured, &estimated);
    let rarely_repeats = (measured.repeats.ms as f64) < window.min_hours * HOUR_MS;
    Report {
        schema: SCHEMA.to_string(),
        repository: window.repository.clone(),
        days: window.days,
        from: rfc3339(window.from),
        until: rfc3339(window.until),
        private: read.private,
        hushrun: env!("CARGO_PKG_VERSION").to_string(),
        read: counts,
        scopes_from,
        mappings: rows.rows,
        measured,
        estimated,
        total,
        assumptions,
        rarely_repeats,
    }
}

/// One mapped job: its rows, its steps that aren't counted, and its check steps as executions.
fn add_job(
    run: &RunRecord,
    job: &JobRecord,
    map: &JobMap,
    scoper: &Scoper,
    rows: &mut Rows,
    not_counted: &mut NotCountedBy,
    pending: &mut Vec<Pending>,
) {
    let records: HashMap<u32, &model::StepRecord> =
        job.steps.iter().map(|step| (step.number, step)).collect();
    let ms_of = |number: u32| records.get(&number).and_then(|step| step.ms()).unwrap_or(0);
    let row = |step: Option<&str>, why: String| MappingRow {
        workflow: run.path.clone(),
        job: job.name.clone(),
        step: step.map(str::to_string),
        check: None,
        scope: None,
        counted: false,
        why: Some(why),
        executions: 0,
    };
    let whole = match &map.status {
        JobStatus::Counted => None,
        JobStatus::NotMatched => Some(("not matched", None)),
        JobStatus::Deploys { why } => Some(("deploys", Some(why))),
        JobStatus::NotARepositoryWorkflow => Some(("not a repository workflow", None)),
        JobStatus::Unreadable { why } => Some(("unreadable", Some(why))),
    };
    if let Some((reason, detail)) = whole {
        for step in &map.steps {
            not_counted.add(reason, ms_of(step.number));
        }
        let why = match detail {
            Some(detail) => because(reason, detail),
            None => reason.to_string(),
        };
        rows.add(row(None, why), 1);
        return;
    }
    for step in &map.steps {
        let (check, command) = match &step.is {
            StepIs::Check { check, command } => (check, command),
            StepIs::Deploys { why } => {
                not_counted.add("deploys", ms_of(step.number));
                rows.add(row(Some(&step.name), because("deploys", why)), 1);
                continue;
            }
            StepIs::NotRecognized { why } => {
                not_counted.add("not recognized", ms_of(step.number));
                rows.add(row(Some(&step.name), because("not recognized", why)), 1);
                continue;
            }
            StepIs::Setup => {
                not_counted.add("setup", ms_of(step.number));
                rows.add(row(Some(&step.name), "setup".into()), 1);
                continue;
            }
        };
        let scope = scoper.scope_of(check, command);
        rows.add(
            MappingRow {
                workflow: run.path.clone(),
                job: job.name.clone(),
                step: Some(step.name.clone()),
                check: Some(check.clone()),
                scope: Some(scope.name().to_string()),
                counted: true,
                why: None,
                executions: 0,
            },
            1,
        );
        let Some(record) = records.get(&step.number) else {
            continue;
        };
        // A step with no start or end didn't run (C-211).
        let (Some(started), Some(completed)) = (
            model::at(record.started_at.as_deref()),
            model::at(record.completed_at.as_deref()),
        ) else {
            continue;
        };
        pending.push(Pending {
            execution: Execution {
                identity: Identity {
                    workflow: run.path.clone(),
                    job_key: map.job_key.clone().unwrap_or_else(|| job.name.clone()),
                    matrix: map.matrix.clone(),
                    check: check.clone(),
                    command: command.clone(),
                    scope_key: String::new(),
                },
                run_id: run.id,
                run_attempt: job.run_attempt,
                job_id: job.id,
                job_name: job.name.clone(),
                event: run.event.clone(),
                head_sha: run.head_sha.clone(),
                tree: run.tree().unwrap_or_default().to_string(),
                branch: run.head_branch.clone(),
                started,
                completed,
                conclusion: record.conclusion.clone().unwrap_or_default(),
                runner: money::runner_class(&job.labels),
                ms: record.ms().unwrap_or(0),
            },
            scope,
        });
    }
}

/// A reason with its detail, as a mapping row says it: `not recognized: ./ci/e2e.sh`; the reason
/// said once when the detail already starts with it.
fn because(reason: &str, detail: &str) -> String {
    match detail.strip_prefix(reason) {
        Some(rest) if rest.starts_with(": ") => detail.to_string(),
        _ => format!("{reason}: {detail}"),
    }
}

/// The executions with their scope's key: each tree's entries read once, for all the scopes
/// asked of it, then dropped. A tree that can't be read keys by its id, which only the same
/// files share: such an execution can only repeat one on the very same tree.
fn keyed(
    pending: Vec<Pending>,
    files: &dyn Files,
    scoper: &Scoper,
    progress: &dyn Fn(&str),
) -> Vec<Execution> {
    let mut by_tree: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, p) in pending.iter().enumerate() {
        let e = &p.execution;
        by_tree
            .entry((e.tree.clone(), e.head_sha.clone()))
            .or_default()
            .push(i);
    }
    let mut trees: Vec<(&String, &String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (tree, sha) in by_tree.keys() {
        if seen.insert(tree) {
            trees.push((tree, sha));
        }
    }
    if !trees.is_empty() {
        progress(&format!(
            "reading the files of {} trees…",
            thousands(trees.len())
        ));
    }
    let mut keys: Vec<String> = vec![String::new(); pending.len()];
    for (tree, sha) in trees {
        let entries = if tree.is_empty() {
            None
        } else {
            files.tree(tree, sha)
        };
        for ((t, s), members) in by_tree.range((tree.clone(), String::new())..) {
            if t != tree {
                break;
            }
            for &i in members {
                keys[i] = match &entries {
                    Some(entries) => scoper.key_at(&pending[i].scope, tree, entries),
                    None if !tree.is_empty() => format!("tree {tree}"),
                    None => format!("commit {s}"),
                };
            }
        }
    }
    pending
        .into_iter()
        .zip(keys)
        .map(|(p, key)| {
            let mut e = p.execution;
            e.identity.scope_key = key;
            e
        })
        .collect()
}

/// The runs of GitHub's own workflows, by path: how many.
fn not_repository_workflows(runs: &[RunRecord]) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for run in runs.iter().filter(|r| !is_repository_workflow(&r.path)) {
        *found.entry(run.path.clone()).or_default() += 1;
    }
    found
}

/// Each workflow file parsed once per text and per text of the files it read.
#[derive(Default)]
struct Workflows {
    /// By path and text: the texts of the other files it read, and the parse.
    parsed: HashMap<(String, Option<String>), Vec<Known>>,
}

/// The texts of the other files a parse read, and the parse.
type Known = (Vec<Option<String>>, Rc<mapping::Parsed>);

impl Workflows {
    /// `run`'s workflow at its commit.
    fn at(&mut self, files: &dyn Files, run: &RunRecord) -> Rc<mapping::Parsed> {
        let read = |path: &str| files.show(&run.head_sha, path);
        let text = if is_repository_workflow(&run.path) {
            read(&run.path)
        } else {
            None
        };
        let key = (run.path.clone(), text.clone());
        let known = self.parsed.entry(key).or_default();
        for (others, parsed) in known.iter() {
            let same = parsed
                .reads()
                .iter()
                .zip(others)
                .all(|(path, text)| read(path) == *text);
            if same {
                return parsed.clone();
            }
        }
        let parsed = Rc::new(match &text {
            Some(text) => mapping::parse(&run.path, text, &read),
            None => mapping::Parsed::missing(&run.path),
        });
        let others = parsed.reads().iter().map(|path| read(path)).collect();
        known.push((others, parsed.clone()));
        parsed
    }
}

/// The mapping table: one row per workflow, job, step and what it is, in the order first seen.
#[derive(Default)]
struct Rows {
    rows: Vec<MappingRow>,
    at: HashMap<RowKey, usize>,
}

type RowKey = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl Rows {
    fn add(&mut self, row: MappingRow, executions: u64) {
        let key = (
            row.workflow.clone(),
            row.job.clone(),
            row.step.clone(),
            row.check.clone(),
            row.scope.clone(),
            row.why.clone(),
        );
        let at = *self.at.entry(key).or_insert_with(|| {
            self.rows.push(row);
            self.rows.len() - 1
        });
        self.rows[at].executions += executions;
    }
}

/// Steps not counted, by reason.
#[derive(Default)]
struct NotCountedBy(BTreeMap<&'static str, (u64, u64)>);

impl NotCountedBy {
    fn add(&mut self, why: &'static str, ms: u64) {
        let (steps, total) = self.0.entry(why).or_default();
        *steps += 1;
        *total += ms;
    }

    /// The most time first.
    fn into_list(self) -> Vec<NotCounted> {
        let mut list: Vec<NotCounted> = self
            .0
            .into_iter()
            .map(|(why, (steps, ms))| NotCounted {
                why: why.to_string(),
                steps,
                ms,
            })
            .collect();
        list.sort_by(|a, b| b.ms.cmp(&a.ms).then(a.why.cmp(&b.why)));
        list
    }
}

/// RFC 3339, to the second.
fn rfc3339(time: Time) -> String {
    time.timestamp().strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// `2026-11-16`.
fn day(time: Time) -> String {
    time.timestamp().strftime("%Y-%m-%d").to_string()
}

fn thousands(n: usize) -> String {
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

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hushrun/hushrun`'s CI, cut to the fixtures' jobs and steps.
    const CI: &str = r#"name: CI
on: [push, pull_request]
jobs:
  rustfmt:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
      - uses: hushrun/hushrun/action/setup@0d6c719855fbae11fbf7495fa2d16b29ab0d8e31
      - run: hushrun run fmt -- cargo fmt --all --check
  test:
    strategy:
      matrix:
        os: [ubuntu-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - run: git config --global core.autocrlf false
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6
"#;

    /// The clone, faked: the workflow above at every commit, one tree, one commit by an agent.
    struct Fake;

    impl Files for Fake {
        fn show(&self, _sha: &str, path: &str) -> Option<String> {
            (path == ".github/workflows/ci.yml").then(|| CI.to_string())
        }
        fn tree(&self, _tree: &str, _commit: &str) -> Option<Vec<TreeEntry>> {
            let entry = |path: &str, oid: &str| TreeEntry {
                path: path.into(),
                kind: 'f',
                oid: oid.repeat(40),
            };
            Some(vec![entry("src/main.rs", "a"), entry("README.md", "b")])
        }
        fn commits(&self, _from: Option<&str>, to: &str, _limit: usize) -> Option<Vec<CommitInfo>> {
            Some(vec![CommitInfo {
                sha: to.into(),
                author_name: "Someone".into(),
                author_email: "someone@example.com".into(),
                committer_name: "Someone".into(),
                committer_email: "someone@example.com".into(),
                message: "fix: a thing\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n".into(),
            }])
        }
    }

    fn time(text: &str) -> Time {
        Time::parse(text).unwrap()
    }

    /// The recorded runs and jobs (`testdata/`), and the pull request's run again three hours
    /// later as a push of the same tree.
    fn read() -> Read {
        #[derive(serde::Deserialize)]
        struct Runs {
            workflow_runs: Vec<RunRecord>,
        }
        #[derive(serde::Deserialize)]
        struct Jobs {
            jobs: Vec<JobRecord>,
        }
        let runs: Runs = serde_json::from_str(include_str!("testdata/runs-hushrun.json")).unwrap();
        let mut runs = runs.workflow_runs;
        let jobs_text = include_str!("testdata/jobs-hushrun.json");
        let jobs: Jobs = serde_json::from_str(jobs_text).unwrap();
        let pr = runs.iter().find(|r| r.id == 45661173388).unwrap().clone();
        let later_text = jobs_text
            .replace("45661173388", "45661179999")
            .replace("2026-11-25T17:", "2026-11-25T20:")
            .replace("2026-11-25T18:", "2026-11-25T21:")
            .replace("2026-11-25T19:", "2026-11-25T22:");
        let later_jobs: Jobs = serde_json::from_str(&later_text).unwrap();
        let mut later = pr.clone();
        later.id = 45661179999;
        later.event = "push".into();
        later.head_branch = Some("main".into());
        later.run_started_at = Some("2026-11-25T20:06:30Z".into());
        later.created_at = Some("2026-11-25T20:06:30Z".into());
        later.updated_at = Some("2026-11-25T22:01:13Z".into());
        runs.push(later);
        let mut by_run = HashMap::new();
        by_run.insert(pr.id, fetch::drop_carried_over(jobs.jobs));
        by_run.insert(45661179999, fetch::drop_carried_over(later_jobs.jobs));
        Read {
            runs,
            jobs: by_run,
            counts: ReadCounts::default(),
            capped: Vec::new(),
            private: Some(false),
        }
    }

    fn window() -> Window {
        Window {
            repository: "hushrun/hushrun".into(),
            days: 30,
            from: time("2026-11-16T00:00:00Z"),
            until: time("2026-12-16T00:00:00Z"),
            min_hours: 2.0,
        }
    }

    // covers: C-211
    #[test]
    fn recorded_runs_make_a_believable_report() {
        let report = assemble(
            &window(),
            read(),
            &Fake,
            &Scoper::whole_tree(),
            true,
            &|_| {},
        );
        assert_eq!(report.schema, SCHEMA);
        assert_eq!(report.repository, "hushrun/hushrun");
        assert_eq!(report.from, "2026-11-16T00:00:00Z");
        // Five runs listed; two of them with jobs, three jobs each once the copy GitHub lists
        // under the second attempt is dropped.
        assert_eq!(report.read.runs, 5);
        assert_eq!(report.read.jobs, 6);
        assert_eq!(report.scopes_from, scopes::FROM_FALLBACK);

        // `fmt` passed in the pull request's run; the push of the same tree ran it again.
        let m = &report.measured;
        assert_eq!(m.repeats.steps, 1);
        assert_eq!(m.repeats.ms, 14_000);
        assert_eq!(m.by_check.len(), 1);
        assert_eq!(m.by_check[0].check, "fmt");
        assert_eq!(m.counted_ms, 28_000);
        assert!(m.repeats.dollars.is_none() && m.repeats.dollars_if_private.is_some());
        assert_eq!(m.flaky_reruns.steps, 0);
        let ttg = m
            .time_to_green
            .as_ref()
            .expect("the pull request's run passed");
        assert_eq!(ttg.runs, 1);
        assert!(
            m.not_counted
                .iter()
                .any(|n| n.why == "setup" && n.steps > 0)
        );

        let fmt = report
            .mappings
            .iter()
            .find(|r| r.check.as_deref() == Some("fmt"))
            .expect("a row for fmt");
        assert_eq!(fmt.workflow, ".github/workflows/ci.yml");
        assert_eq!(fmt.job, "rustfmt");
        assert_eq!(
            fmt.step.as_deref(),
            Some("Run hushrun run fmt -- cargo fmt --all --check")
        );
        assert_eq!(fmt.scope.as_deref(), Some(scopes::FALLBACK_SCOPE));
        assert!(fmt.counted);
        assert_eq!(fmt.executions, 2);

        // One tree, pushed twice: one version, and the agent's co-author line found.
        assert_eq!(report.estimated.pushed_versions, 1);
        assert_eq!(report.estimated.agent_versions, 1);
        assert_eq!(report.estimated.by_agent, vec![("claude".to_string(), 1)]);
        assert_eq!(report.estimated.agent_ms, 14_000);
        assert_eq!(report.total.low_ms, 28_000);
        assert!(report.rarely_repeats);

        let text = output::text(&report);
        assert!(
            text.starts_with("hushrun repeats: hushrun/hushrun, last 30 days (5 runs, 6 jobs read")
        );
        assert!(text.contains("rustfmt"), "{text}");
    }

    // covers: C-211
    #[test]
    fn a_tree_it_cannot_read_keys_by_its_id() {
        struct NoTrees;
        impl Files for NoTrees {
            fn show(&self, sha: &str, path: &str) -> Option<String> {
                Fake.show(sha, path)
            }
            fn tree(&self, _: &str, _: &str) -> Option<Vec<TreeEntry>> {
                None
            }
            fn commits(&self, _: Option<&str>, _: &str, _: usize) -> Option<Vec<CommitInfo>> {
                None
            }
        }
        // The same tree still repeats: the same tree id is the same files.
        let report = assemble(
            &window(),
            read(),
            &NoTrees,
            &Scoper::whole_tree(),
            true,
            &|_| {},
        );
        assert_eq!(report.measured.repeats.steps, 1);
        // No commits: the branch's name (`claude/…`) is the only evidence left.
        assert_eq!(report.estimated.pushed_versions, 1);
        assert_eq!(report.estimated.by_agent, vec![("claude".to_string(), 1)]);
    }

    // covers: C-211
    #[test]
    fn a_changed_command_is_not_a_repeat() {
        // The push ran the same tree from another commit, whose workflow gives `fmt` another
        // command: hushrun's run key holds the command (C-9), so it would have run again.
        const OTHER: &str = "cccccccccccccccccccccccccccccccccccccccc";
        let mut read = read();
        read.runs.last_mut().unwrap().head_sha = OTHER.into();
        for job in read.jobs.get_mut(&45661179999).unwrap() {
            for step in &mut job.steps {
                if step.name == "Run hushrun run fmt -- cargo fmt --all --check" {
                    step.name.push_str(" --verbose");
                }
            }
        }
        struct Changed;
        impl Files for Changed {
            fn show(&self, sha: &str, path: &str) -> Option<String> {
                let text = Fake.show(sha, path)?;
                Some(match sha {
                    OTHER => text.replace("--all --check", "--all --check --verbose"),
                    _ => text,
                })
            }
            fn tree(&self, tree: &str, commit: &str) -> Option<Vec<TreeEntry>> {
                Fake.tree(tree, commit)
            }
            fn commits(&self, _: Option<&str>, _: &str, _: usize) -> Option<Vec<CommitInfo>> {
                None
            }
        }
        let report = assemble(
            &window(),
            read,
            &Changed,
            &Scoper::whole_tree(),
            true,
            &|_| {},
        );
        assert_eq!(report.measured.repeats.steps, 0);
        assert_eq!(report.measured.counted_ms, 28_000);
    }

    #[test]
    fn a_reason_is_said_once() {
        let once = "not recognized: ./ci/e2e.sh";
        assert_eq!(because("not recognized", "./ci/e2e.sh"), once);
        assert_eq!(because("not recognized", once), once);
        // As mapping and deploys give them.
        assert_eq!(
            because("deploys", "deploys: cargo publish"),
            "deploys: cargo publish"
        );
        assert_eq!(
            because("deploys", "environment: release"),
            "deploys: environment: release"
        );
    }

    // covers: C-16
    #[test]
    fn jobs_that_cannot_be_read_in_time_stop_at_once() {
        let s = Duration::from_secs;
        // Ten runs in 2 s: 990 more would take 198 s, past 8 s left.
        assert!(hopeless(10, 1000, s(2), s(8)));
        // 30 more would take 6 s: in time.
        assert!(!hopeless(10, 40, s(2), s(8)));
        // Too few read to judge by, or none left.
        assert!(!hopeless(3, 1000, s(2), s(8)));
        assert!(!hopeless(40, 40, s(20), s(0)));
    }

    // covers: C-211
    #[test]
    fn runs_of_github_s_own_workflows_are_listed_not_counted() {
        let mut read = read();
        let mut dependabot = read.runs[0].clone();
        dependabot.id = 1;
        dependabot.path = "dynamic/dependabot/dependabot-updates".into();
        read.runs.push(dependabot);
        let report = assemble(&window(), read, &Fake, &Scoper::whole_tree(), true, &|_| {});
        let row = report
            .mappings
            .iter()
            .find(|r| r.workflow == "dynamic/dependabot/dependabot-updates")
            .expect("a row for it");
        assert!(!row.counted);
        assert_eq!(row.why.as_deref(), Some("not a repository workflow"));
        assert_eq!(row.executions, 1);
    }
}
