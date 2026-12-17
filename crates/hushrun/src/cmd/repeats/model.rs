//! The data `hushrun repeats` passes between its parts, and its answer, [`Report`], which is also
//! the JSON it prints (`hushrun-repeats/v1`, `docs/schemas/hushrun-repeats.v1.schema.json`).
//!
//! GitHub's records keep GitHub's field names, so a cached answer deserializes as it is. Times
//! stay text as GitHub wrote them; [`at`] reads one.

use serde::{Deserialize, Serialize};

use hushrun_core::time::Time;

/// The JSON's version.
pub const SCHEMA: &str = "hushrun-repeats/v1";

/// A time as GitHub writes it, `2026-10-01T10:00:00Z`; nothing when absent or unreadable, or
/// when it's Go's zero time, `0001-01-01T00:00:00Z`, which GitHub writes for a time it hasn't
/// got (a skipped step's start).
pub fn at(text: Option<&str>) -> Option<Time> {
    let text = text?;
    if text.starts_with("0001-01-01") {
        return None;
    }
    Time::parse(text).ok()
}

// ---------------------------------------------------------------------------------------------
// What GitHub says: `GET /repos/{o}/{r}/actions/runs` and `.../runs/{id}/jobs?filter=all`.
// ---------------------------------------------------------------------------------------------

/// A workflow run, as the runs list gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: u64,
    pub workflow_id: u64,
    /// The workflow file, such as `.github/workflows/ci.yml`; GitHub's own workflows (Dependabot,
    /// CodeQL's default setup) name a path that isn't a file of the repository, such as
    /// `dynamic/dependabot/dependabot-updates`.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
    /// `push`, `pull_request`, `schedule`, `workflow_dispatch`, …
    #[serde(default)]
    pub event: String,
    pub head_sha: String,
    #[serde(default)]
    pub head_branch: Option<String>,
    #[serde(default)]
    pub head_commit: Option<HeadCommit>,
    #[serde(default = "one")]
    pub run_attempt: u32,
    /// `completed`, `in_progress`, `queued`, …
    #[serde(default)]
    pub status: String,
    /// `success`, `failure`, `cancelled`, `skipped`, …; none until completed.
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub run_started_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    /// The run's pull requests in the same repository, when GitHub lists them.
    #[serde(default)]
    pub pull_requests: Vec<PullRequestRef>,
}

fn one() -> u32 {
    1
}

impl RunRecord {
    /// The tree of the commit it ran on: the same files, whatever the commit.
    pub fn tree(&self) -> Option<&str> {
        self.head_commit
            .as_ref()
            .map(|c| c.tree_id.as_str())
            .filter(|t| !t.is_empty())
    }

    pub fn completed(&self) -> bool {
        self.status == "completed"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadCommit {
    #[serde(default)]
    pub id: String,
    pub tree_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestRef {
    pub number: u64,
}

/// A job of a run, any attempt, as the jobs list with `filter=all` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: u64,
    pub run_id: u64,
    /// The job's name as GitHub shows it: its `name:` or key, matrix values filled in or after
    /// it in parentheses, `caller / callee` for a reusable workflow's jobs.
    pub name: String,
    #[serde(default = "one")]
    pub run_attempt: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub runner_name: Option<String>,
    #[serde(default)]
    pub steps: Vec<StepRecord>,
}

/// A step of a job, as GitHub lists it: the job's own steps, and the runner's ("Set up job",
/// "Post …", "Complete job").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    pub name: String,
    pub number: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
}

impl StepRecord {
    /// How long it took, when it ran.
    pub fn ms(&self) -> Option<u64> {
        let (from, to) = (
            at(self.started_at.as_deref())?,
            at(self.completed_at.as_deref())?,
        );
        u64::try_from(to.millis_since(from)).ok()
    }
}

// ---------------------------------------------------------------------------------------------
// What the clone says.
// ---------------------------------------------------------------------------------------------

/// An entry of a git tree, recursively listed: what a scope's key is made of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeEntry {
    /// From the root, `/`-separated.
    pub path: String,
    /// D-3's kind: `f`, `x`, `l` or `g`.
    pub kind: char,
    /// The blob's (or gitlink's commit's) id, hex.
    pub oid: String,
}

/// A commit, for the evidence that a coding agent wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub author_name: String,
    pub author_email: String,
    pub committer_name: String,
    pub committer_email: String,
    /// The whole message, trailers included.
    pub message: String,
}

// ---------------------------------------------------------------------------------------------
// How CI's jobs map to checks.
// ---------------------------------------------------------------------------------------------

/// What a step of a job is, for this count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum StepIs {
    /// A check: `hushrun run NAME -- …` names it, else the table of checks knows its command.
    Check { check: String, command: String },
    /// It deploys or publishes: never counted.
    Deploys { why: String },
    /// A command or action the table doesn't know, or can't skip safely, a script, a remote
    /// action: not counted.
    NotRecognized { why: String },
    /// The runner's own, or a step that only sets up (checkout, toolchains, caches).
    Setup,
}

/// A step of a job, mapped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepMap {
    /// GitHub's name for it.
    pub name: String,
    /// GitHub's number for it in its job (`StepRecord::number`): which step's times it has.
    pub number: u32,
    /// Its index among the YAML job's `steps:`, from 0, when matched.
    pub yaml_index: Option<usize>,
    pub is: StepIs,
}

/// Whether a job's steps count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum JobStatus {
    /// Matched to a YAML job; its check steps count.
    Counted,
    /// No YAML job matches its name: listed, not counted.
    NotMatched,
    /// It has an `environment:`, or deploys or publishes.
    Deploys { why: String },
    /// Its run's workflow isn't a file of the repository (Dependabot, CodeQL's default setup).
    NotARepositoryWorkflow,
    /// Its workflow file couldn't be read or parsed at the run's commit.
    Unreadable { why: String },
}

/// One API job, mapped to its YAML job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobMap {
    /// The workflow file.
    pub workflow: String,
    /// GitHub's name for the job.
    pub name: String,
    /// The YAML job's key, when matched; for a reusable workflow's job, `caller/callee`.
    pub job_key: Option<String>,
    /// The matrix values of this variant, `key=value` sorted by key, joined with `, `; empty
    /// without a matrix.
    pub matrix: String,
    pub status: JobStatus,
    /// Its steps, in GitHub's order, runner steps left out.
    pub steps: Vec<StepMap>,
}

// ---------------------------------------------------------------------------------------------
// Executions and the decision.
// ---------------------------------------------------------------------------------------------

/// What makes two executions of a check give the same result (C-211).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub workflow: String,
    pub job_key: String,
    pub matrix: String,
    pub check: String,
    /// The step's command, as filled in: a step whose command changed runs another check, even
    /// on the same files, as a run key holds the command (C-9).
    pub command: String,
    /// The check's scope's key at the run's tree ([`super::scopes`]).
    pub scope_key: String,
}

/// The runner a job ran on, as its labels say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunnerClass {
    Linux,
    Windows,
    Macos,
    /// A GitHub-hosted larger runner: a label that names none of the standard images.
    Larger,
    SelfHosted,
    Unknown,
}

/// One step that ran one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    pub identity: Identity,
    pub run_id: u64,
    pub run_attempt: u32,
    pub job_id: u64,
    pub job_name: String,
    /// The run's event: `schedule` and `workflow_dispatch` are counted apart.
    pub event: String,
    pub head_sha: String,
    pub tree: String,
    pub branch: Option<String>,
    pub started: Time,
    pub completed: Time,
    /// The step's conclusion: `success`, `failure`, `cancelled`, `skipped`.
    pub conclusion: String,
    pub runner: RunnerClass,
    /// The step's own time, `completed - started`.
    pub ms: u64,
}

/// What [`super::decide`] says of one execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// The first of its identity to pass, or it ran before any had passed.
    Needed,
    /// It started after an execution with the same identity had passed: hushrun skips it.
    Repeat,
    /// A repeat that failed: hushrun would have skipped it too; counted apart.
    FlakyRerun,
    /// A repeat in a `schedule` or `workflow_dispatch` run: counted apart.
    ScheduledOrManual,
    /// It started before an earlier execution with the same identity finished passing.
    Parallel,
    /// Skipped or cancelled before it ran: no time.
    DidNotRun,
}

// ---------------------------------------------------------------------------------------------
// The answer: what the text shows and `--format json` prints.
// ---------------------------------------------------------------------------------------------

/// `hushrun repeats`' answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// [`SCHEMA`].
    pub schema: String,
    /// `OWNER/NAME`.
    pub repository: String,
    pub days: u32,
    /// The window, RFC 3339.
    pub from: String,
    pub until: String,
    /// When the repository is private, `Some(true)`; public, `Some(false)`; unknown, none.
    pub private: Option<bool>,
    /// The hushrun that answered.
    pub hushrun: String,
    pub read: ReadCounts,
    /// Where the scopes came from: `hushrun.yaml at HEAD`, `init's proposal at HEAD`, or
    /// `whole tree minus documentation`.
    pub scopes_from: String,
    pub mappings: Vec<MappingRow>,
    pub measured: Measured,
    pub estimated: Estimated,
    pub total: Total,
    /// Every assumption the numbers rest on, in words.
    pub assumptions: Vec<String>,
    /// Below `--min-hours` of repeats: CI rarely repeats work here.
    pub rarely_repeats: bool,
}

/// What was read, and what couldn't be.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCounts {
    pub runs: u64,
    pub jobs: u64,
    pub steps: u64,
    /// Runs whose jobs couldn't be read (deleted, 404, …).
    pub runs_unreadable: u64,
    /// Runs not read because GitHub's rate limit ran out; with when it resets, RFC 3339.
    pub runs_not_read_rate_limit: u64,
    pub rate_limit_resets: Option<String>,
    /// Runs still in progress: not counted, not cached.
    pub runs_in_progress: u64,
    /// Runs of workflows that aren't files of the repository.
    pub runs_not_repository_workflows: u64,
    /// Answers taken from the cache, and asked of GitHub.
    pub cached: u64,
    pub asked: u64,
}

/// One row of the mapping table: a workflow's job (all its runs), and one of its steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingRow {
    pub workflow: String,
    /// GitHub's name for the job.
    pub job: String,
    /// The step's name; none for a row about the whole job.
    pub step: Option<String>,
    /// The check it runs, when it is one.
    pub check: Option<String>,
    /// The check's scope, when it is one.
    pub scope: Option<String>,
    pub counted: bool,
    /// Why not, when not counted: `not recognized: ./ci/e2e.sh`, `deploys`, `not matched`, …
    pub why: Option<String>,
    /// How many executions it covers.
    pub executions: u64,
}

/// Minutes and money, for one set of steps.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
    pub steps: u64,
    /// Runner time, the steps' own.
    pub ms: u64,
    /// Runner minutes times each runner's multiplier; self-hosted minutes left out, counted in
    /// `selfHostedMs`.
    pub billed_equivalent_minutes: f64,
    pub self_hosted_ms: u64,
    /// At list price: for a private repository, what it costs; for a public one, what it would
    /// if it were private (`dollarsIfPrivate`). None when unknown.
    pub dollars: Option<f64>,
    pub dollars_if_private: Option<f64>,
    /// Runner time by class.
    pub by_runner: Vec<(RunnerClass, u64)>,
}

/// The measured half: CI repeats.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    pub repeats: Cost,
    pub by_check: Vec<CheckCost>,
    pub flaky_reruns: Cost,
    pub scheduled_and_manual: Cost,
    /// Every counted step, repeat or not: the share is `repeats.ms / countedMs`.
    pub counted_ms: u64,
    /// Steps not counted, by reason, with their time: so a reader sees the coverage.
    pub not_counted: Vec<NotCounted>,
    pub time_to_green: Option<TimeToGreen>,
    /// Where the prices came from, and when they were read.
    pub prices: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckCost {
    pub check: String,
    pub cost: Cost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotCounted {
    /// `not recognized`, `deploys`, `not matched`, `not a repository workflow`, `unreadable`,
    /// `setup`.
    pub why: String,
    pub steps: u64,
    pub ms: u64,
}

/// Pull requests' wait for CI, the median, with and without the repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeToGreen {
    /// The pushes to pull requests counted: those whose `pull_request` runs all passed.
    pub runs: u64,
    pub median_ms: u64,
    /// A lower bound: each repeat step's time taken off its job, then the run's longest job.
    pub median_without_repeats_ms: u64,
}

/// The estimated half: the same checks run while the code was written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimated {
    /// Distinct trees that reached CI through `push` or `pull_request`.
    pub pushed_versions: u64,
    /// Of them, those with evidence that a coding agent wrote them.
    pub agent_versions: u64,
    /// Evidence found, by agent: `claude` 41, `copilot` 3, …
    pub by_agent: Vec<(String, u64)>,
    /// The counted checks' CI step times over agent-written versions: the default figure.
    pub agent_ms: u64,
    /// The same over every pushed version: the upper figure.
    pub every_version_ms: u64,
}

/// Measured plus estimated, a range when the estimate is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Total {
    pub low_ms: u64,
    pub high_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(started: &str, completed: &str) -> StepRecord {
        StepRecord {
            name: "Run miri".into(),
            number: 3,
            status: "completed".into(),
            conclusion: Some("skipped".into()),
            started_at: Some(started.into()),
            completed_at: Some(completed.into()),
        }
    }

    /// GitHub writes Go's zero time for a skipped step's start (aya-rs/aya, run 47615939413):
    /// no start, not 2,025 years of step.
    #[test]
    fn githubs_zero_time_is_no_time() {
        assert_eq!(at(Some("0001-01-01T00:00:00Z")), None);
        assert_eq!(
            step("0001-01-01T00:00:00Z", "2026-12-11T16:29:17Z").ms(),
            None
        );
        assert_eq!(
            step("2026-12-11T16:29:00Z", "2026-12-11T16:29:17Z").ms(),
            Some(17_000)
        );
    }
}
