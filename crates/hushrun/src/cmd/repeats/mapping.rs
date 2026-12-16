//! Part of `hushrun repeats` (C-211): which job and step of its workflow file each job and step
//! GitHub lists is, and which check a step runs. Only a step mapped to a check, in a job mapped to
//! its YAML job, can count: anything this can't tell is listed, with why, and not counted.
//!
//! GitHub names a job, a step, and the variants of a matrix from the workflow file, so the names
//! are made here the way GitHub makes them, and matched:
//!
//! - **A job** is its `name:`, else its key. A `name:` with an expression is filled in for each
//!   variant, and that is all; otherwise each variant's matrix values follow in parentheses,
//!   `test (ubuntu-latest, 1.8)`: the values of the keys the matrix lists, in their order, each
//!   value a string, a number (`1.80` is `1.8`) or `true`/`false`, an object's or a list's values
//!   in turn, empty ones left out. What `include` adds to a combination isn't in its name; an
//!   `include` entry no combination takes is a variant of its own, all its values in the name. A
//!   name past 100 characters is cut to 97 and `...`. A job that calls a reusable workflow
//!   doesn't run: each job of the called file does, as `caller / callee`.
//! - **A step** is its `name:`, else `Run ` and its command, else `Run ` and the action as `uses:`
//!   writes it, filled in, from the first character that isn't a space to the end of that line.
//!   The runner's own steps (`Set up job`, `Complete job`, `Pre …`, `Post …`, `Build …` and
//!   `Pull …` for a Docker action, `Initialize containers`, `Stop containers`) are left out.
//!
//! Verified on GitHub's own parser, `actions/runner`'s
//! `src/Sdk/WorkflowParser/Conversion/MatrixBuilder.cs` and `JobNameBuilder.cs`
//! (<https://github.com/actions/runner/tree/main/src/Sdk/WorkflowParser/Conversion>), its step
//! names in `src/Runner.Worker/ActionRunner.cs` (`GenerateDisplayName`), the runner's steps in
//! `JobExtension.cs`, `ContainerOperationProvider.cs` and `ActionManager.cs`; and on real jobs of
//! `hushrun/hushrun` (run 45661173388), the tests' fixtures. What only CI knows (`fromJSON(…)`,
//! `github.*`, secrets) matches anything in a name, and a job is then matched only when one
//! variant fits.
//!
//! Then each step: `hushrun run NAME -- …` runs check NAME; otherwise its commands, filled in as
//! CI fills them in (`${{ matrix.* }}`, `${{ env.* }}`, `${{ inputs.* }}`), go through the table
//! of checks (`setup/checks.rs`), and a check takes the name init gives it (C-15), so that names
//! agree with `hushrun.yaml`. A step counts as a check only when everything else it runs only sets
//! up or shows (`cd`, `echo`, installs); one that also runs a command the table doesn't know, or
//! leaves, is "not recognized", since its time isn't the check's alone. A step of several checks
//! is named after its first. A step or job that deploys ([`super::deploys`]) never counts.
//!
//! A [`Parsed`] workflow holds everything read for it (the files it calls, its composite actions,
//! the task runner files its checks name), so the same file at the same commit is parsed once:
//! [`Parsed::reads`] says which other files it read.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Number, Value};

use super::deploys;
use super::model::{JobMap, JobRecord, JobStatus, RunRecord, StepIs, StepMap, StepRecord};
use crate::cmd::setup::checks::{self, Verdict};
use crate::cmd::setup::scripts;
use crate::cmd::wrap::made_name;

/// The most variants a matrix has, as GitHub allows
/// (<https://docs.github.com/en/actions/reference/limits>, "256 jobs / workflow run").
const MOST_VARIANTS: usize = 256;
/// How deep reusable workflows are followed, one call at a time.
const CALL_DEPTH: usize = 4;
/// How deep composite actions are followed, as init follows them.
const ACTION_DEPTH: usize = crate::cmd::setup::workflows::ACTION_DEPTH;
/// The longest job name GitHub makes from a name and its matrix values (`JobNameBuilder.cs`).
const LONGEST_JOB_NAME: usize = 100;
/// The longest a reason quotes of a command.
const LONGEST_QUOTE: usize = 80;

/// The runner's own steps, by their whole name (`JobExtension.cs`, `ContainerOperationProvider.cs`).
const RUNNER_STEPS: &[&str] = &[
    "Set up job",
    "Complete job",
    "Initialize containers",
    "Stop containers",
];
/// The runner's own steps, by how their name starts: an action's `pre` and `post` steps, and a
/// Docker action's image (`ActionRunner.cs`, `ActionManager.cs`). A step of the workflow with
/// such a name is still the workflow's: those are matched first.
const RUNNER_PREFIXES: &[&str] = &["Pre ", "Post ", "Build ", "Pull "];

// ---------------------------------------------------------------------------------------------
// What callers use.
// ---------------------------------------------------------------------------------------------

/// A workflow file, read and made ready to match a run's jobs against.
#[derive(Debug, Clone)]
pub struct Parsed {
    path: String,
    state: State,
    jobs: Vec<Job>,
    reads: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Read,
    /// Not a file of the repository: GitHub's own workflows, such as Dependabot's.
    NotARepositoryWorkflow,
    Unreadable(String),
}

impl Parsed {
    /// The workflow file.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The other files of the repository read to parse it, found or not: what a cache of it
    /// depends on beside the file itself.
    pub fn reads(&self) -> &[String] {
        &self.reads
    }

    /// A run's workflow that isn't at its commit: GitHub's own (`dynamic/…`), or, under
    /// `.github/workflows/`, one that can't be read.
    pub fn missing(path: &str) -> Parsed {
        let state = match path.starts_with(".github/workflows/") {
            true => State::Unreadable("it isn't in the repository at the run's commit".into()),
            false => State::NotARepositoryWorkflow,
        };
        Parsed {
            path: path.to_string(),
            state,
            jobs: Vec::new(),
            reads: Vec::new(),
        }
    }
}

/// The workflow file at `path`, whose text is `text`. `read` gives any other file of the
/// repository at the same commit, by its path from the root: the reusable workflows it calls,
/// its composite actions' `action.yml`, and the task runner files its commands name.
pub fn parse(path: &str, text: &str, read: &dyn Fn(&str) -> Option<String>) -> Parsed {
    let reader = Reader::new(read);
    let mut parsed = Parsed {
        path: path.to_string(),
        state: State::Read,
        jobs: Vec::new(),
        reads: Vec::new(),
    };
    match Yaml::parse(path, text) {
        Ok(file) => {
            add_jobs(&file, None, 0, &reader, &mut parsed.jobs);
            if parsed.jobs.is_empty() {
                parsed.state = State::Unreadable("it has no jobs".into());
            }
        }
        Err(why) => parsed.state = State::Unreadable(format!("it doesn't read as YAML: {why}")),
    }
    settle_names(&mut parsed.jobs);
    parsed.reads = reader.paths();
    parsed
}

/// The run's jobs mapped to its workflow's jobs and steps, and each step to a check: one
/// [`JobMap`] per job, in the order given.
pub fn map_jobs(parsed: &Parsed, run: &RunRecord, jobs: &[JobRecord]) -> Vec<JobMap> {
    jobs.iter().map(|job| map_job(parsed, run, job)).collect()
}

/// [`map_jobs`] for a run whose workflow file and its other files `read` gives, at the run's
/// commit. A caller that sees the same file at the same commit often keeps the [`Parsed`] instead.
pub fn map_run(
    run: &RunRecord,
    jobs: &[JobRecord],
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<JobMap> {
    let parsed = match read(&run.path) {
        Some(text) => parse(&run.path, &text, read),
        None => Parsed::missing(&run.path),
    };
    map_jobs(&parsed, run, jobs)
}

/// `text` as a reason quotes it: its first line, at most 80 characters, `…` when cut.
pub(super) fn short(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= LONGEST_QUOTE {
        return line.to_string();
    }
    let mut cut: String = line.chars().take(LONGEST_QUOTE - 1).collect();
    cut.push('…');
    cut
}

// ---------------------------------------------------------------------------------------------
// A parsed workflow.
// ---------------------------------------------------------------------------------------------

/// A YAML job as GitHub runs it: one of the file's, or one of a workflow it calls.
#[derive(Debug, Clone)]
struct Job {
    /// Its key; `caller/callee` for a called workflow's.
    key: String,
    /// Its name without matrix values, when that has no expression: the last way a name is
    /// matched.
    base: Option<String>,
    variants: Vec<Variant>,
    /// Its steps with no matrix values filled in, for a job matched by its base name.
    fallback: Variant,
    /// It has an `environment:`.
    environment: Option<String>,
    /// Why its steps aren't read: it calls another repository's workflow, or one not followed.
    not_read: Option<String>,
}

/// One variant of a job's matrix, or the job, without one.
#[derive(Debug, Clone)]
struct Variant {
    /// What GitHub calls it.
    name: Pattern,
    /// Its matrix values, `key=value` sorted by key, joined with `, `; `None` when only CI knows
    /// them: then what its name's expressions matched stands for them.
    matrix: Option<String>,
    steps: Vec<Step>,
    /// Why one of its steps deploys.
    deploys: Option<String>,
}

#[derive(Debug, Clone)]
struct Step {
    /// Its place among the YAML job's `steps:`.
    index: usize,
    /// What GitHub calls it: as filled in, then with every expression unknown, as GitHub shows
    /// a step it didn't run.
    names: Vec<Pattern>,
    is: StepIs,
    /// For a check the table names, what init names it from: the directory, the command as
    /// CI's file writes it, and the table's name.
    written: Option<(String, String, String)>,
}

/// What [`add_jobs`] takes from the job that calls a workflow.
struct Caller {
    key: String,
    name: Pattern,
    base: Option<String>,
    matrix: Option<String>,
    inputs: Map<String, Value>,
}

fn add_jobs(
    file: &Yaml,
    caller: Option<&Caller>,
    depth: usize,
    reader: &Reader<'_>,
    out: &mut Vec<Job>,
) {
    let Some(jobs) = file.get("jobs").and_then(Yaml::entries) else {
        return;
    };
    let file = file.json();
    for (key, ordered) in jobs {
        let job = &ordered.json();
        let full_key = caller.map_or_else(|| key.clone(), |c| format!("{}/{key}", c.key));
        let cx = Context {
            inputs: caller.map(|c| c.inputs.clone()),
            ..Context::default()
        };
        let shapes = shapes_of(ordered, job, key, &cx);
        let prefixed = |name: &Pattern| {
            let mut full = Pattern::default();
            if let Some(caller) = caller {
                full.append(&caller.name);
                full.push(" / ");
            }
            full.append(name);
            full
        };
        let matrix = |own: &Option<String>| match (caller.map(|c| &c.matrix), own) {
            (None, own) => own.clone(),
            (Some(Some(theirs)), Some(own)) => Some(joined_labels(theirs, own)),
            _ => None,
        };
        let base = |own: Option<&String>| match caller {
            None => own.cloned(),
            Some(caller) => Some(format!("{} / {}", caller.base.as_ref()?, own?)),
        };
        if let Some(uses) = job.get("uses").and_then(Value::as_str) {
            let uses = uses.trim();
            let local = uses.strip_prefix("./").map(normalized);
            let called = local
                .as_ref()
                .filter(|_| depth < CALL_DEPTH)
                .and_then(|path| reader.get(path))
                .and_then(|text| Yaml::parse(uses, &text).ok());
            if let Some(called) = called {
                let defaults = input_defaults(&called.json()["on"]["workflow_call"]["inputs"]);
                for shape in &shapes {
                    let cx = shape.context(&Context::default(), caller.map(|c| &c.inputs));
                    let mut inputs = defaults.clone();
                    if let Some(with) = job.get("with").and_then(Value::as_object) {
                        for (name, value) in with {
                            inputs.insert(name.clone(), filled_value(value, &cx));
                        }
                    }
                    let next = Caller {
                        key: full_key.clone(),
                        name: prefixed(&shape.name),
                        base: base(shape.literal.as_ref()),
                        matrix: matrix(&shape.label),
                        inputs,
                    };
                    add_jobs(&called, Some(&next), depth + 1, reader, out);
                }
                continue;
            }
            let why = match local {
                Some(_) if depth >= CALL_DEPTH => {
                    format!("not recognized: {uses} calls workflows deeper than {CALL_DEPTH}")
                }
                Some(_) => format!("not recognized: {uses} can't be read at the run's commit"),
                None => format!(
                    "not recognized: {}, another repository's workflow",
                    short(uses)
                ),
            };
            let variants = shapes
                .iter()
                .map(|shape| {
                    let mut name = prefixed(&shape.name);
                    name.push(" / ");
                    name.any();
                    Variant {
                        name,
                        matrix: None,
                        steps: Vec::new(),
                        deploys: None,
                    }
                })
                .collect();
            out.push(Job {
                key: full_key,
                base: None,
                variants,
                fallback: Variant {
                    name: Pattern::default(),
                    matrix: None,
                    steps: Vec::new(),
                    deploys: None,
                },
                environment: None,
                not_read: Some(why),
            });
            continue;
        }
        let file_dir = working_directory(file.get("defaults"));
        let dir = working_directory(job.get("defaults")).or(file_dir);
        let shell = default_shell(job).or_else(|| default_shell(&file));
        let inputs = caller.map(|c| &c.inputs);
        let variant_of = |shape: &Shape| {
            let mut cx = shape.context(&Context::default(), inputs);
            cx.env = layered(file.get("env"), &cx);
            cx.env = layered(job.get("env"), &cx);
            let steps = steps_of(job, &cx, dir.as_deref(), shell.as_deref(), reader);
            let deploys = steps.iter().find_map(|step| match &step.is {
                StepIs::Deploys { why } => Some(why.clone()),
                _ => None,
            });
            Variant {
                name: prefixed(&shape.name),
                matrix: matrix(&shape.label),
                steps,
                deploys,
            }
        };
        let variants: Vec<Variant> = shapes.iter().map(variant_of).collect();
        let fallback = variant_of(&Shape {
            name: Pattern::default(),
            literal: None,
            values: None,
            label: None,
        });
        let environment = job.get("environment").map(|value| {
            let name = match value {
                Value::Object(map) => map.get("name").and_then(text_of),
                other => text_of(other),
            };
            format!("environment: {}", short(&name.unwrap_or_default()))
        });
        out.push(Job {
            key: full_key,
            base: base(name_literal(job, key).as_ref()),
            variants,
            fallback,
            environment,
            not_read: None,
        });
    }
}

/// `inputs:` of `on.workflow_call` or of an action, as their defaults.
fn input_defaults(inputs: &Value) -> Map<String, Value> {
    inputs
        .as_object()
        .map(|inputs| {
            inputs
                .iter()
                .filter_map(|(name, input)| Some((name.clone(), input.get("default")?.clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// `value` with its strings filled in from `cx`, as CI passes it to a workflow or an action.
fn filled_value(value: &Value, cx: &Context) -> Value {
    match value {
        Value::String(text) => Value::String(fill_text(text, cx)),
        other => other.clone(),
    }
}

fn joined_labels(caller: &str, own: &str) -> String {
    match (caller.is_empty(), own.is_empty()) {
        (true, _) => own.to_string(),
        (_, true) => caller.to_string(),
        _ => format!("{caller}, {own}"),
    }
}

/// `defaults.run.working-directory`, from the root, when it says one plainly.
fn working_directory(defaults: Option<&Value>) -> Option<String> {
    let dir = defaults?
        .get("run")?
        .get("working-directory")
        .and_then(text_of)?;
    relative_dir(&dir)
}

/// `defaults.run.shell`.
fn default_shell(holder: &Value) -> Option<String> {
    holder
        .get("defaults")?
        .get("run")?
        .get("shell")
        .and_then(text_of)
}

/// A directory a step names, from the root, `""` the root; `None` when it isn't plainly one in
/// the checkout.
fn relative_dir(dir: &str) -> Option<String> {
    let dir = dir.trim();
    if dir.contains("${{") || dir.contains('$') || dir.starts_with('/') || dir.starts_with('~') {
        return None;
    }
    Some(normalized(dir))
}

/// A path from the root without `.`, `..` and empty parts.
fn normalized(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// `dir` and a `cd` below it, from the root.
fn joined(dir: &str, moved: &str) -> String {
    normalized(&format!("{dir}/{moved}"))
}

// ---------------------------------------------------------------------------------------------
// Names, with what only CI knows in them.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    /// An expression only CI knows: any text.
    Any,
}

/// A name, some of which may be anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Pattern(Vec<Piece>);

impl Pattern {
    fn text(text: &str) -> Pattern {
        let mut pattern = Pattern::default();
        pattern.push(text);
        pattern
    }

    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => self.0.push(Piece::Text(text.to_string())),
        }
    }

    fn any(&mut self) {
        if self.0.last() != Some(&Piece::Any) {
            self.0.push(Piece::Any);
        }
    }

    fn append(&mut self, other: &Pattern) {
        for piece in &other.0 {
            match piece {
                Piece::Text(text) => self.push(text),
                Piece::Any => self.any(),
            }
        }
    }

    /// The name, when nothing in it is unknown.
    fn literal(&self) -> Option<&str> {
        match self.0.as_slice() {
            [] => Some(""),
            [Piece::Text(text)] => Some(text),
            _ => None,
        }
    }

    /// What each unknown part is, when `name` fits.
    fn captures(&self, name: &str) -> Option<Vec<String>> {
        capture(&self.0, name, false)
    }

    /// The same, when `start` is how a name it fits starts.
    fn starts(&self, start: &str) -> Option<Vec<String>> {
        capture(&self.0, start, true)
    }

    /// As GitHub shows a step's name: from its first character that isn't a space or a line
    /// break, to the end of that line (`ActionRunner.cs`, `FormatStepName`).
    fn first_line(&self) -> Pattern {
        let mut out = Pattern::default();
        let mut started = false;
        for piece in &self.0 {
            match piece {
                Piece::Text(text) => {
                    let text = match started {
                        true => text.as_str(),
                        false => text.trim_start_matches([' ', '\t', '\r', '\n']),
                    };
                    if text.is_empty() {
                        continue;
                    }
                    started = true;
                    if let Some(end) = text.find(['\r', '\n']) {
                        out.push(&text[..end]);
                        return out;
                    }
                    out.push(text);
                }
                Piece::Any => {
                    started = true;
                    out.any();
                }
            }
        }
        out
    }
}

fn capture(pieces: &[Piece], name: &str, prefix: bool) -> Option<Vec<String>> {
    match pieces.split_first() {
        None => name.is_empty().then(Vec::new),
        Some((Piece::Text(text), rest)) => {
            if prefix && name.len() <= text.len() {
                return text.starts_with(name).then(Vec::new);
            }
            capture(rest, name.strip_prefix(text.as_str())?, prefix)
        }
        Some((Piece::Any, rest)) => {
            let ends = name
                .char_indices()
                .map(|(at, _)| at)
                .chain(std::iter::once(name.len()));
            for end in ends {
                if let Some(mut found) = capture(rest, &name[end..], prefix) {
                    found.insert(0, name[..end].to_string());
                    return Some(found);
                }
            }
            None
        }
    }
}

/// `name` as GitHub cuts a job's name made from a name and matrix values: 97 characters and
/// `...` past 100 (`JobNameBuilder.cs`).
fn shortened_job_name(name: String) -> String {
    if name.chars().count() <= LONGEST_JOB_NAME {
        return name;
    }
    let mut cut: String = name.chars().take(LONGEST_JOB_NAME - 3).collect();
    cut.push_str("...");
    cut
}

// ---------------------------------------------------------------------------------------------
// What CI fills in.
// ---------------------------------------------------------------------------------------------

/// The values a job's text is filled in from.
#[derive(Debug, Clone, Default)]
struct Context {
    /// The variant's matrix values: a key it lacks is empty. `None`: only CI knows them.
    matrix: Option<Map<String, Value>>,
    env: BTreeMap<String, String>,
    /// A called workflow's or an action's inputs: one not given is empty. `None`: only CI knows
    /// them (a `workflow_dispatch`'s).
    inputs: Option<Map<String, Value>>,
}

/// The value of the expression `inner`, when known: a matrix value, an input, or a variable
/// CI's file sets.
fn value_of(inner: &str, cx: &Context) -> Option<String> {
    let (head, path) = inner.trim().split_once('.')?;
    let plain = path.split('.').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    });
    if !plain {
        return None;
    }
    let lookup = |map: &Map<String, Value>| -> Option<String> {
        let mut parts = path.split('.');
        let mut value = map.get(parts.next()?);
        for part in parts {
            value = value.and_then(|v| v.get(part));
        }
        match value {
            None => Some(String::new()),
            Some(value) => text_of(value),
        }
    };
    match head {
        "matrix" => lookup(cx.matrix.as_ref()?),
        "inputs" => lookup(cx.inputs.as_ref()?),
        // A variable an earlier step sets through `GITHUB_ENV` is CI's to know.
        "env" => cx.env.get(path).cloned(),
        _ => None,
    }
}

/// The parts of `text`: plain text, and `${{ … }}`s whole.
fn expressions(text: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${{") {
        let Some(end) = rest[start..].find("}}").map(|end| start + end + 2) else {
            break;
        };
        if start > 0 {
            parts.push((false, &rest[..start]));
        }
        parts.push((true, &rest[start..end]));
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        parts.push((false, rest));
    }
    parts
}

fn inner_of(expression: &str) -> &str {
    expression
        .strip_prefix("${{")
        .and_then(|e| e.strip_suffix("}}"))
        .unwrap_or(expression)
}

/// `text` with what `cx` knows filled in, and the rest unknown.
fn fill(text: &str, cx: &Context) -> Pattern {
    let mut out = Pattern::default();
    for (expression, part) in expressions(text) {
        match expression.then(|| value_of(inner_of(part), cx)) {
            None => out.push(part),
            Some(Some(value)) => out.push(&value),
            Some(None) => out.any(),
        }
    }
    out
}

/// `text` with what `cx` knows filled in, and the rest as written.
fn fill_text(text: &str, cx: &Context) -> String {
    expressions(text)
        .into_iter()
        .map(|(expression, part)| match expression {
            true => value_of(inner_of(part), cx).unwrap_or_else(|| part.to_string()),
            false => part.to_string(),
        })
        .collect()
}

/// `env:` of one level, filled in on `cx`'s, onto `cx`'s: a variable only CI knows is left out.
fn layered(env: Option<&Value>, cx: &Context) -> BTreeMap<String, String> {
    let mut out = cx.env.clone();
    let Some(env) = env.and_then(Value::as_object) else {
        return out;
    };
    for (name, value) in env {
        match text_of(value).map(|text| fill_text(&text, cx)) {
            Some(text) if !text.contains("${{") => {
                out.insert(name.clone(), text);
            }
            _ => {
                out.remove(name);
            }
        }
    }
    out
}

/// A YAML value as CI writes it into text: a string as it is, a number as GitHub prints it
/// (`1.80` is `1.8`, `2.0` is `2`), `true`/`false`, nothing for null; not a list or a mapping.
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number_text(number)),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

/// A number as GitHub prints it (.NET's `G15`), for the numbers a workflow writes.
fn number_text(number: &Number) -> String {
    if let Some(n) = number.as_i64() {
        return n.to_string();
    }
    if let Some(n) = number.as_u64() {
        return n.to_string();
    }
    let n = number.as_f64().unwrap_or_default();
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{n:.0}");
    }
    n.to_string()
}

// ---------------------------------------------------------------------------------------------
// Matrices.
// ---------------------------------------------------------------------------------------------

/// One combination of a matrix: its values, with what `include` adds, and its name's values.
#[derive(Debug, Clone, PartialEq)]
struct Combination {
    values: Map<String, Value>,
    segments: Vec<String>,
}

/// Every combination of `job`'s matrix, as GitHub makes them (`MatrixBuilder.cs`): the keys'
/// values crossed, the first key slowest; less those an `exclude` entry matches; each with the
/// values of every `include` entry whose keys of the matrix match it, a later entry's over an
/// earlier's; then each `include` entry that matched none, as one more. `Ok(None)`: no matrix,
/// or none left. `Err`: only CI knows it (an expression), or GitHub would refuse it.
fn combinations(job: &Yaml, cx: &Context) -> Result<Option<Vec<Combination>>, String> {
    let Some(strategy) = job.get("strategy") else {
        return Ok(None);
    };
    if strategy.entries().is_none() {
        return Err("its strategy is an expression".into());
    }
    let Some(matrix) = strategy.get("matrix") else {
        return Ok(None);
    };
    let matrix = filled_matrix(matrix, cx)?;
    let Some(entries) = matrix.entries() else {
        return Err("its matrix is an expression".into());
    };
    let mut vectors: Vec<(&String, &Vec<Yaml>)> = Vec::new();
    for (key, values) in entries {
        if key == "include" || key == "exclude" {
            continue;
        }
        match values {
            Yaml::List(values) if !values.is_empty() => vectors.push((key, values)),
            _ => return Err(format!("its matrix's {key} isn't a list of values")),
        }
    }
    let listed = |name: &str| -> Result<Vec<&Vec<(String, Yaml)>>, String> {
        match matrix.get(name) {
            None => Ok(Vec::new()),
            Some(Yaml::List(items)) => items
                .iter()
                .map(|item| {
                    item.entries()
                        .ok_or_else(|| format!("its matrix's {name} lists something not a mapping"))
                })
                .collect(),
            Some(_) => Err(format!("its matrix's {name} isn't a list")),
        }
    };
    let (include, exclude) = (listed("include")?, listed("exclude")?);
    let product = match vectors.is_empty() {
        true => 0,
        false => vectors
            .iter()
            .try_fold(1usize, |size, (_, values)| size.checked_mul(values.len()))
            .filter(|size| *size <= MOST_VARIANTS)
            .ok_or("its matrix has more than 256 combinations")?,
    };
    let in_vectors = |key: &str| vectors.iter().any(|(vector, _)| *vector == key);
    let json = |entries: &[(String, Yaml)], keep: &dyn Fn(&str) -> bool| {
        Value::Object(
            entries
                .iter()
                .filter(|(key, _)| keep(key))
                .map(|(key, value)| (key.clone(), value.json()))
                .collect(),
        )
    };
    let mut matched = vec![false; include.len()];
    let mut out = Vec::new();
    for index in 0..product {
        let mut ordered: Vec<(String, Yaml)> = Vec::new();
        let mut block = product;
        for (key, vector) in &vectors {
            block /= vector.len();
            ordered.push((
                (*key).clone(),
                vector[(index / block) % vector.len()].clone(),
            ));
        }
        let combination = json(&ordered, &|_| true);
        if exclude
            .iter()
            .any(|entry| leaves_match(&json(entry, &|_| true), Some(&combination)))
        {
            continue;
        }
        let Value::Object(mut values) = combination else {
            unreachable!("made as an object")
        };
        let mut extra = Map::new();
        for (at, entry) in include.iter().enumerate() {
            let filter = json(entry, &|key| in_vectors(key));
            if leaves_match(&filter, Some(&Value::Object(values.clone()))) {
                matched[at] = true;
                if let Value::Object(more) = json(entry, &|key| !in_vectors(key)) {
                    extra.extend(more);
                }
            }
        }
        values.extend(extra);
        out.push(Combination {
            values,
            segments: segments_of(&ordered),
        });
    }
    for (at, entry) in include.iter().enumerate() {
        if matched[at] {
            continue;
        }
        // The matrix's keys first, then the rest, each in the entry's order.
        let ordered: Vec<(String, Yaml)> = entry
            .iter()
            .filter(|(key, _)| in_vectors(key))
            .chain(entry.iter().filter(|(key, _)| !in_vectors(key)))
            .cloned()
            .collect();
        let Value::Object(values) = json(&ordered, &|_| true) else {
            unreachable!("made as an object")
        };
        out.push(Combination {
            values,
            segments: segments_of(&ordered),
        });
    }
    if out.len() > MOST_VARIANTS {
        return Err("its matrix has more than 256 combinations".into());
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The matrix with a called workflow's inputs filled in; `Err` when an expression is left.
fn filled_matrix(matrix: &Yaml, cx: &Context) -> Result<Yaml, String> {
    match matrix {
        Yaml::Scalar(Value::String(text)) if text.contains("${{") => {
            let filled = fill_text(text, cx);
            match filled.contains("${{") {
                true => Err("its matrix holds an expression only CI fills in".into()),
                false => Ok(Yaml::Scalar(Value::String(filled))),
            }
        }
        Yaml::List(items) => items
            .iter()
            .map(|item| filled_matrix(item, cx))
            .collect::<Result<_, _>>()
            .map(Yaml::List),
        Yaml::Mapping(entries) => entries
            .iter()
            .map(|(key, value)| Ok((key.clone(), filled_matrix(value, cx)?)))
            .collect::<Result<_, String>>()
            .map(Yaml::Mapping),
        other => Ok(other.clone()),
    }
}

/// The values a combination's name shows: every value, depth first, in order; empty ones and
/// nulls left out (`MatrixBuilder.cs`, `CreateConfiguration`).
fn segments_of(values: &[(String, Yaml)]) -> Vec<String> {
    fn walk(value: &Yaml, out: &mut Vec<String>) {
        match value {
            Yaml::List(items) => items.iter().for_each(|item| walk(item, out)),
            Yaml::Mapping(entries) => entries.iter().for_each(|(_, item)| walk(item, out)),
            Yaml::Scalar(Value::Null) => {}
            Yaml::Scalar(scalar) => {
                let text = text_of(scalar).unwrap_or_default();
                if !text.is_empty() {
                    out.push(text);
                }
            }
        }
    }
    let mut out = Vec::new();
    values.iter().for_each(|(_, value)| walk(value, &mut out));
    out
}

/// Whether each value `filter` holds, at its place, equals `actual`'s there, as GitHub's `==`
/// compares (an `include` or `exclude` entry's match, `MatrixBuilder.cs`, `MatrixFilter`).
fn leaves_match(filter: &Value, actual: Option<&Value>) -> bool {
    match filter {
        Value::Object(map) => map
            .iter()
            .all(|(key, value)| leaves_match(value, actual.and_then(|a| a.get(key)))),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .all(|(at, value)| leaves_match(value, actual.and_then(|a| a.get(at)))),
        literal => loosely_equal(actual.unwrap_or(&Value::Null), literal),
    }
}

/// GitHub's `==`: strings in any case; values of different kinds as numbers.
/// <https://docs.github.com/en/actions/reference/workflows-and-actions/expressions#operators>
fn loosely_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.eq_ignore_ascii_case(y),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Null, Value::Null) => true,
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(_) | Value::Object(_), _) | (_, Value::Array(_) | Value::Object(_)) => false,
        (a, b) => match (as_number(a), as_number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        Value::String(text) if text.trim().is_empty() => Some(0.0),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The matrix values as a variant's identity: `key=value`, sorted by key, joined with `, `.
fn label_of(values: &Map<String, Value>) -> String {
    let sorted: BTreeMap<&String, &Value> = values.iter().collect();
    sorted
        .into_iter()
        .map(|(key, value)| {
            let text = text_of(value).unwrap_or_else(|| value.to_string());
            format!("{key}={text}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// One way a job runs: a variant of its matrix, or it, without one.
struct Shape {
    name: Pattern,
    /// Its name without matrix values, when that has no expression.
    literal: Option<String>,
    /// `Some`: its matrix values (none for a job without a matrix). `None`: only CI knows them.
    values: Option<Map<String, Value>>,
    label: Option<String>,
}

impl Shape {
    fn context(&self, base: &Context, inputs: Option<&Map<String, Value>>) -> Context {
        Context {
            matrix: self.values.clone(),
            env: base.env.clone(),
            inputs: inputs.cloned(),
        }
    }
}

/// A job's `name:` when it has no expression, else its key when it has none; `None` for a name
/// with an expression.
fn name_literal(job: &Value, key: &str) -> Option<String> {
    match job.get("name").and_then(text_of) {
        Some(name) if name.contains("${{") => None,
        Some(name) if !name.is_empty() => Some(name),
        _ => Some(key.to_string()),
    }
}

/// The ways `job`, of key `key`, runs, each with what GitHub calls it.
fn shapes_of(ordered: &Yaml, job: &Value, key: &str, cx: &Context) -> Vec<Shape> {
    let written = job
        .get("name")
        .and_then(text_of)
        .filter(|n| n.contains("${{"));
    let literal = name_literal(job, key);
    let named = |values: Option<&Map<String, Value>>, segments: &[String]| match &written {
        // A name with an expression is filled in, and nothing follows it.
        Some(written) => {
            let cx = Context {
                matrix: values.cloned(),
                env: BTreeMap::new(),
                inputs: cx.inputs.clone(),
            };
            fill(written, &cx)
        }
        None => {
            let base = literal.clone().unwrap_or_default();
            let name = match segments.is_empty() {
                true => base,
                false => format!("{base} ({})", segments.join(", ")),
            };
            Pattern::text(&shortened_job_name(name))
        }
    };
    match combinations(ordered, cx) {
        Ok(None) => {
            let none = Map::new();
            vec![Shape {
                name: named(Some(&none), &[]),
                literal: literal.clone(),
                values: Some(none),
                label: Some(String::new()),
            }]
        }
        Ok(Some(combinations)) => combinations
            .into_iter()
            .map(|c| Shape {
                name: named(Some(&c.values), &c.segments),
                literal: literal.clone(),
                label: Some(label_of(&c.values)),
                values: Some(c.values),
            })
            .collect(),
        // Only CI knows the values: its name has them, in parentheses unless an expression of
        // its `name:` takes them.
        Err(_) => {
            let name = match &written {
                Some(_) => named(None, &[]),
                None => {
                    let mut name =
                        Pattern::text(&format!("{} (", literal.clone().unwrap_or_default()));
                    name.any();
                    name.push(")");
                    name
                }
            };
            vec![Shape {
                name,
                literal: literal.clone(),
                values: None,
                label: None,
            }]
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Steps.
// ---------------------------------------------------------------------------------------------

fn steps_of(
    job: &Value,
    cx: &Context,
    dir: Option<&str>,
    shell: Option<&str>,
    reader: &Reader<'_>,
) -> Vec<Step> {
    let Some(steps) = job.get("steps").and_then(Value::as_array) else {
        return Vec::new();
    };
    steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let cx = Context {
                env: layered(step.get("env"), cx),
                ..cx.clone()
            };
            let written = written_check(step, dir, reader);
            Step {
                index,
                names: step_names(step, &cx),
                is: classify(step, &cx, dir, shell, reader, 0),
                written,
            }
        })
        .collect()
}

/// What GitHub calls `step`: as filled in from `cx`, then with every expression unknown.
fn step_names(step: &Value, cx: &Context) -> Vec<Pattern> {
    let (prefix, text) = if let Some(name) = step.get("name").and_then(text_of) {
        ("", name)
    } else if let Some(run) = step.get("run").and_then(text_of) {
        ("Run ", run)
    } else if let Some(uses) = step.get("uses").and_then(text_of) {
        // `Name/Path@Ref` as written (`ActionRunner.cs`); a Docker image without `docker://`.
        let uses = uses.trim().to_string();
        let uses = uses
            .strip_prefix("docker://")
            .map_or(uses.clone(), str::to_string);
        ("Run ", uses)
    } else {
        return Vec::new();
    };
    let named = |pattern: Pattern| {
        let mut name = Pattern::text(prefix);
        name.append(&pattern.first_line());
        name
    };
    let unknown = Context {
        matrix: None,
        env: BTreeMap::new(),
        inputs: None,
    };
    let filled = named(fill(&text, cx));
    let shown = named(fill(&text, &unknown));
    match filled == shown {
        true => vec![filled],
        false => vec![filled, shown],
    }
}

/// One thing a step does, for [`combined`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Check {
        name: String,
        command: String,
        /// The table named it: init's name may take its job's.
        by_table: bool,
    },
    Deploys(String),
    /// A command the table knows and leaves, or one init can't wrap: why.
    Leave(String),
    /// A command nothing here knows: why.
    Unknown(String),
    Setup,
}

/// What `step` is, given the values `cx` fills in, the directory its job's commands start in,
/// its job's shell, and how deep in composite actions it is.
fn classify(
    step: &Value,
    cx: &Context,
    dir: Option<&str>,
    shell: Option<&str>,
    reader: &Reader<'_>,
    depth: usize,
) -> StepIs {
    if let Some(uses) = step.get("uses").and_then(Value::as_str) {
        let uses = uses.trim();
        let with = step.get("with").and_then(Value::as_object);
        if let Some(why) = deploys::action(uses, with) {
            return StepIs::Deploys { why };
        }
        if let Some(local) = uses.strip_prefix("./") {
            return composite(&normalized(local), with, cx, reader, depth);
        }
        if setup_action(uses) {
            return StepIs::Setup;
        }
        return StepIs::NotRecognized {
            why: format!("not recognized: {}", short(uses)),
        };
    }
    let Some(run) = step.get("run").and_then(text_of) else {
        return StepIs::NotRecognized {
            why: "not recognized: it neither runs nor uses anything".into(),
        };
    };
    let shell = step
        .get("shell")
        .and_then(text_of)
        .or(shell.map(str::to_string));
    if let Some(shell) = shell.filter(|shell| !a_shell_we_read(shell)) {
        return StepIs::NotRecognized {
            why: format!("not recognized: it runs under shell: {}", short(&shell)),
        };
    }
    let dir = match step.get("working-directory").and_then(text_of) {
        Some(own) => relative_dir(&fill_text(&own, cx)),
        None => dir.map(str::to_string).or(Some(String::new())),
    };
    combined(&parts_of(&fill_text(&run, cx), dir.as_deref(), reader))
}

/// Whether the commands of a step under `shell` read as a shell's commands: bash, sh, and
/// PowerShell's and cmd's, whose simple commands read alike. A program of its own (`python
/// {0}`) doesn't.
fn a_shell_we_read(shell: &str) -> bool {
    let program = shell.split_whitespace().next().unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program);
    matches!(
        program,
        "bash" | "sh" | "pwsh" | "powershell" | "cmd" | "zsh"
    )
}

/// What a step that does `parts` is: what deploys, deploys; a command that isn't a check or setup
/// makes it not recognized; else its checks, named after the first; else setup.
fn combined(parts: &[Part]) -> StepIs {
    if let Some(why) = parts.iter().find_map(|part| match part {
        Part::Deploys(why) => Some(why.clone()),
        _ => None,
    }) {
        return StepIs::Deploys { why };
    }
    let doubt = parts.iter().find_map(|part| match part {
        Part::Leave(why) | Part::Unknown(why) => Some(why.clone()),
        _ => None,
    });
    let checks: Vec<(&String, &String)> = parts
        .iter()
        .filter_map(|part| match part {
            Part::Check { name, command, .. } => Some((name, command)),
            _ => None,
        })
        .collect();
    match (checks.first(), doubt) {
        (_, Some(why)) => StepIs::NotRecognized { why },
        (Some((name, _)), None) => StepIs::Check {
            check: (*name).clone(),
            command: checks
                .iter()
                .map(|(_, command)| command.as_str())
                .collect::<Vec<_>>()
                .join(" && "),
        },
        (None, None) => StepIs::Setup,
    }
}

/// A local action, `./DIR` from the root: a composite one is what its steps are, when they run
/// one check and nothing else but setup; GitHub shows it as one step.
fn composite(
    dir: &str,
    with: Option<&Map<String, Value>>,
    cx: &Context,
    reader: &Reader<'_>,
    depth: usize,
) -> StepIs {
    let not = |why: &str| StepIs::NotRecognized {
        why: format!("not recognized: ./{dir}{why}"),
    };
    if depth >= ACTION_DEPTH {
        return not(&format!(", composite actions deeper than {ACTION_DEPTH}"));
    }
    let Some(text) = reader
        .get(&format!("{dir}/action.yml"))
        .or_else(|| reader.get(&format!("{dir}/action.yaml")))
    else {
        return not(", no action.yml at the run's commit");
    };
    let Ok(action) = Yaml::parse(dir, &text).map(|action| action.json()) else {
        return not(", its action.yml doesn't read as YAML");
    };
    let using = action["runs"]["using"].as_str().unwrap_or_default();
    if using != "composite" {
        return not(&format!(", a {} action", short(using)));
    }
    let mut inputs = input_defaults(&action["inputs"]);
    for (name, value) in with.into_iter().flatten() {
        inputs.insert(name.clone(), filled_value(value, cx));
    }
    let inner = Context {
        matrix: cx.matrix.clone(),
        env: cx.env.clone(),
        inputs: Some(inputs),
    };
    let parts: Vec<Part> = action["runs"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|step| {
            let cx = Context {
                env: layered(step.get("env"), &inner),
                ..inner.clone()
            };
            match classify(step, &cx, Some(""), None, reader, depth + 1) {
                StepIs::Check { check, command } => Part::Check {
                    name: check,
                    command,
                    by_table: false,
                },
                StepIs::Deploys { why } => Part::Deploys(why),
                StepIs::NotRecognized { why } => Part::Unknown(why),
                StepIs::Setup => Part::Setup,
            }
        })
        .collect();
    let checks = parts
        .iter()
        .filter(|part| matches!(part, Part::Check { .. }))
        .count();
    match combined(&parts) {
        StepIs::Check { .. } if checks > 1 => not(&format!(" runs {checks} checks")),
        StepIs::NotRecognized { why } => not(&format!(" ({why})")),
        is => is,
    }
}

/// The actions that only set up: by a word of their name, `-` or `/` between words.
const SETUP_WORDS: &[&str] = &[
    "checkout",
    "setup",
    "install",
    "cache",
    "toolchain",
    "artifact",
    "login",
    "credentials",
    "auth",
];

/// Whether the action `uses` only sets up: checks out, installs a toolchain, keeps a cache or
/// an artifact, signs in.
fn setup_action(uses: &str) -> bool {
    let name = uses
        .split('@')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    name.split(['/', '-', '_'])
        .skip(1)
        .any(|word| SETUP_WORDS.contains(&word))
}

/// The commands of `text`, a step's shell lines, starting in `dir` (`None`: not plainly one in
/// the checkout), each as a [`Part`].
fn parts_of(text: &str, dir: Option<&str>, reader: &Reader<'_>) -> Vec<Part> {
    let read = |path: &str| reader.get(path).map(String::into_bytes);
    let mut parts = Vec::new();
    let mut here = Some(String::new());
    for line in logical_lines(text) {
        // Inside a `[[ ... ]]` test, whose `&&`, `||` and `( )` split it into pieces.
        let mut testing = false;
        for found in scripts::init_commands(&line, &mut here) {
            let opens = found.words.iter().rposition(|word| word == "[[");
            let closes = found.words.iter().rposition(|word| word == "]]");
            if testing {
                testing = closes.is_none();
                continue;
            }
            testing = match (opens, closes) {
                (Some(open), Some(close)) => open > close,
                (opens, _) => opens.is_some(),
            };
            // What a redirection writes to, `> file`, `2>&1`, isn't a command.
            let before = line[..found.at].trim_end();
            if before.ends_with(['>', '<']) || before.ends_with(">&") || before.ends_with("<&") {
                continue;
            }
            // A `case` arm's pattern, `Linux-X64)`, is no command.
            if let [pattern] = found.words.as_slice()
                && line[found.at..]
                    .strip_prefix(pattern.as_str())
                    .is_some_and(|rest| rest.trim_start().starts_with(')'))
            {
                continue;
            }
            let all: Vec<&str> = found.words.iter().map(String::as_str).collect();
            let words = command_words(&all);
            let Some(first) = words.first() else {
                continue;
            };
            if ENDS.contains(first) {
                continue;
            }
            let command = words.join(" ");
            if let Some(run) = hushrun_run(&words) {
                parts.push(match run {
                    Ok((name, command)) => Part::Check {
                        name,
                        command,
                        by_table: false,
                    },
                    Err(why) => Part::Unknown(format!("{why}: {}", short(&command))),
                });
                continue;
            }
            if let Some(why) = deploys::command(&words) {
                parts.push(Part::Deploys(why));
                continue;
            }
            let at = match (dir, &found.moved) {
                (Some(dir), Some(moved)) => Some(joined(dir, moved)),
                _ => None,
            };
            match checks::recognize_in(&words, true, at.as_deref(), &read) {
                Some(Verdict::Check(name)) => parts.push(match &found.leave {
                    Some(why) => Part::Leave(format!("{}: {why}", short(&command))),
                    None => Part::Check {
                        name,
                        command,
                        by_table: true,
                    },
                }),
                Some(Verdict::Leave(why)) => {
                    parts.push(Part::Leave(format!("{}: {why}", short(&command))));
                }
                None if sets_up(&words) => parts.push(Part::Setup),
                None => parts.push(Part::Unknown(format!(
                    "not recognized: {}",
                    short(&command)
                ))),
            }
        }
    }
    parts
}

/// For a check the table names in a `run:` step, what init names it from: its directory, its
/// command as CI's file writes it, and the table's name.
fn written_check(
    step: &Value,
    dir: Option<&str>,
    reader: &Reader<'_>,
) -> Option<(String, String, String)> {
    let run = step.get("run").and_then(text_of)?;
    let dir = match step.get("working-directory").and_then(text_of) {
        Some(own) => relative_dir(&own),
        None => dir.map(str::to_string).or(Some(String::new())),
    };
    parts_of(&run, dir.as_deref(), reader)
        .into_iter()
        .find_map(|part| match part {
            Part::Check {
                name,
                command,
                by_table: true,
            } => Some((dir.clone().unwrap_or_default(), command, name)),
            _ => None,
        })
}

/// Words of the shell's own that start a command, which the command follows.
const STARTS: &[&str] = &[
    "then", "do", "else", "elif", "if", "while", "until", "!", "{", "time",
];
/// Words of the shell's own that end a block, with no command.
const ENDS: &[&str] = &["fi", "done", "esac", "}", ";;"];

/// A command's words, past the variables it sets first and the shell's words before it.
fn command_words<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut words: Vec<&'a str> = words.to_vec();
    loop {
        let before = words.len();
        while words.first().is_some_and(|word| STARTS.contains(word)) {
            words.remove(0);
        }
        while words.first().is_some_and(|word| scripts::assignment(word)) {
            words.remove(0);
        }
        if words.len() == before {
            return words;
        }
    }
}

/// `text`'s lines as the shell reads them: a line that ends in `\` goes on to the next, and a
/// here-document's lines are its text, not commands.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut heredoc: Option<String> = None;
    for line in text.lines() {
        if let Some(end) = &heredoc {
            if line.trim() == end {
                heredoc = None;
            }
            continue;
        }
        if let Some(head) = line.strip_suffix('\\') {
            current.push_str(head);
            current.push(' ');
            continue;
        }
        current.push_str(line);
        heredoc = heredoc_end(&current);
        lines.push(std::mem::take(&mut current));
    }
    if !current.trim().is_empty() {
        lines.push(current);
    }
    lines
}

/// The word that ends a here-document `line` starts, `<<EOF`, `<<-'EOF'`.
fn heredoc_end(line: &str) -> Option<String> {
    let at = line.find("<<")?;
    let rest = &line[at + 2..];
    if rest.starts_with('<') {
        return None;
    }
    let rest = rest.trim_start_matches('-').trim_start();
    let word: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && !";|&)".contains(*c))
        .filter(|c| *c != '\'' && *c != '"')
        .collect();
    (!word.is_empty()).then_some(word)
}

/// The check a `hushrun run` names, and the whole `hushrun run` line, as init writes it (`hushrun run NAME --
/// COMMAND`) or a person does: through `npx`, `pnpm exec`, a path to hushrun, options before
/// the name. `Err`: it is one, but names no check. `None`: it isn't one.
fn hushrun_run(words: &[&str]) -> Option<Result<(String, String), String>> {
    let mut rest = words;
    loop {
        match rest {
            ["npx" | "bunx", more @ ..] => {
                rest = more;
                while let Some((first, more)) = rest.split_first() {
                    match *first {
                        "-p" | "--package" => rest = more.get(1..).unwrap_or_default(),
                        word if word.starts_with('-') => rest = more,
                        _ => break,
                    }
                }
            }
            ["pnpm" | "yarn" | "npm", "exec" | "dlx", more @ ..] => rest = more,
            ["pnpm" | "yarn", more @ ..] => rest = more,
            _ => break,
        }
    }
    let (program, rest) = rest.split_first()?;
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    if file != "hushrun" && file != "hushrun.exe" {
        return None;
    }
    let ("run", rest) = rest.split_first().map(|(first, more)| (*first, more))? else {
        return None;
    };
    let Some(separator) = rest.iter().position(|word| *word == "--") else {
        return Some(Err("hushrun run without -- before its command".into()));
    };
    let mut name = None;
    let mut options = rest[..separator].iter();
    while let Some(word) = options.next() {
        match *word {
            "--scope" | "--rev" | "--digest" | "--timeout" | "--environment-image" => {
                options.next();
            }
            word if word == "--stage" || word.starts_with("--stage=") => {
                return Some(Err("a stage of a build, not a check".into()));
            }
            word if word.starts_with('-') => {}
            word => {
                name.get_or_insert(word.to_string());
            }
        }
    }
    // The whole `hushrun run …`, not only what follows `--`: its `--scope` says which scope
    // the check has (`hushrun run` takes it from there, C-10), and the scopes read it back.
    let command = words.join(" ");
    Some(
        name.map(|name| (name, command))
            .ok_or_else(|| "hushrun run names no check".into()),
    )
}

/// Programs that only show something, or change where or how the next commands run.
const SHOWS: &[&str] = &[
    "echo",
    "printf",
    "cd",
    "pushd",
    "popd",
    "export",
    "set",
    "unset",
    "source",
    ".",
    "true",
    "false",
    "exit",
    ":",
    "mkdir",
    "ls",
    "pwd",
    "env",
    "printenv",
    "cat",
    "which",
    "command",
    "type",
    "sleep",
    "date",
    "uname",
    "df",
    "du",
    "free",
    "nproc",
    "id",
    "whoami",
    "hostname",
    "tee",
    "chmod",
    "chown",
    "ln",
    "cp",
    "mv",
    "rm",
    "touch",
    "test",
    "[",
    "[[",
    "tar",
    "unzip",
    "gzip",
    "gunzip",
    "curl",
    "wget",
    "sha256sum",
    "shasum",
    "head",
    "tail",
    "grep",
    "sed",
    "awk",
    "jq",
    "yq",
    "sort",
    "wc",
    "find",
    "ulimit",
    "umask",
    "trap",
    "shopt",
    "alias",
    "eval",
    "read",
    "for",
    "case",
    "local",
    "declare",
    "readonly",
    "cut",
    "tr",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "base64",
    "ssh-keyscan",
    "ssh-agent",
    "ssh-add",
    "git",
    "sudo",
    "tree",
    "xargs",
    "ccache",
    "sccache",
    "nohup",
    "disown",
];

/// Programs that install or prepare, with the words that do it; none: any.
const INSTALLS: &[(&str, &[&str])] = &[
    (
        "apt|apt-get|yum|dnf|apk|pacman|zypper|brew|choco|winget|scoop|port|snap|pkg",
        &[],
    ),
    (
        "rustup|nvm|fnm|volta|asdf|mise|rtx|sdk|pyenv|goenv|rbenv|nodenv|conda|mamba|micromamba|corepack|nix-env|cargo-binstall",
        &[],
    ),
    ("pip|pip3|pipx", &["install", "download", "config", "cache"]),
    (
        "uv",
        &["sync", "pip", "venv", "tool", "python", "lock", "export"],
    ),
    (
        "poetry",
        &["install", "config", "lock", "self", "env", "check"],
    ),
    ("pdm|rye|hatch", &["install", "sync", "env", "lock"]),
    ("npm", &["ci", "install", "i", "config", "cache", "set"]),
    ("yarn", &["install", "config", "set", "plugin", "cache"]),
    (
        "pnpm",
        &["install", "i", "fetch", "config", "store", "setup", "env"],
    ),
    ("bun", &["install", "i"]),
    (
        "cargo",
        &[
            "install",
            "fetch",
            "binstall",
            "generate-lockfile",
            "vendor",
        ],
    ),
    ("go", &["mod", "install", "get", "env", "version", "work"]),
    ("gem", &["install", "update", "sources"]),
    ("bundle|bundler", &["install", "config", "lock"]),
    (
        "composer",
        &["install", "config", "require", "global", "self-update"],
    ),
    ("dotnet", &["restore", "tool", "workload", "--info"]),
    (
        "mix",
        &["deps.get", "deps.compile", "local.hex", "local.rebar"],
    ),
    (
        "opam",
        &["install", "init", "switch", "update", "pin", "env"],
    ),
    (
        "docker",
        &[
            "pull", "login", "logout", "network", "volume", "info", "version",
        ],
    ),
    ("playwright", &["install", "install-deps"]),
    ("gcloud", &["auth", "config", "components"]),
    ("aws", &["configure", "sts"]),
];

/// Whether `words` only set up: show, install, prepare, or ask a program its version.
fn sets_up(words: &[&str]) -> bool {
    let words = checks::without_launchers(words);
    let Some((program, rest)) = words.split_first() else {
        return true;
    };
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    if SHOWS.contains(&file) {
        return true;
    }
    if matches!(rest, [one] if matches!(*one, "--version" | "-V" | "version" | "-v" | "--help")) {
        return true;
    }
    // `yarn` alone installs.
    if file == "yarn" && rest.iter().all(|word| word.starts_with('-')) {
        return true;
    }
    let first = rest.iter().find(|word| !word.starts_with('-'));
    INSTALLS.iter().any(|(programs, wanted)| {
        programs.split('|').any(|name| name == file)
            && (wanted.is_empty() || first.is_some_and(|word| wanted.contains(word)))
    })
}

// ---------------------------------------------------------------------------------------------
// Check names, as init settles them.
// ---------------------------------------------------------------------------------------------

/// The names init gives the checks the table names (`setup/wrapping.rs`, `settle_names`): a
/// command two jobs run takes its job's name in front, `lint-test`; a name another command in
/// the same directory took first takes its job's, then a number. Init settles them over every
/// workflow of the repository at once; here, over one workflow and those it calls, so a check
/// run the same way in two workflow files keeps its own name in each.
fn settle_names(jobs: &mut [Job]) {
    let own_key = |key: &str| key.rsplit('/').next().unwrap_or(key).to_string();
    let mut runners: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for job in jobs.iter() {
        for variant in job.variants.iter().chain([&job.fallback]) {
            for step in &variant.steps {
                if let Some((dir, command, _)) = &step.written {
                    runners
                        .entry((dir.clone(), command.clone()))
                        .or_default()
                        .insert(own_key(&job.key));
                }
            }
        }
    }
    let mut taken: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut named: BTreeMap<(String, usize), String> = BTreeMap::new();
    for job in jobs.iter_mut() {
        let id = own_key(&job.key);
        for variant in job.variants.iter_mut().chain([&mut job.fallback]) {
            for step in &mut variant.steps {
                let Some((dir, command, base)) = &step.written else {
                    continue;
                };
                let StepIs::Check { check, .. } = &mut step.is else {
                    continue;
                };
                if *check != *base {
                    // Filled in, it ran something else: its own name stands.
                    continue;
                }
                let place = (job.key.clone(), step.index);
                if let Some(name) = named.get(&place) {
                    check.clone_from(name);
                    continue;
                }
                let mut name = base.clone();
                if runners[&(dir.clone(), command.clone())].len() > 1
                    && let Some(made) = made_name(&format!("{id}-{name}"))
                {
                    name = made.to_string();
                }
                let free = |name: &str, taken: &BTreeMap<(String, String), String>| {
                    taken
                        .get(&(dir.clone(), name.to_string()))
                        .is_none_or(|theirs| theirs == command)
                };
                if !free(&name, &taken) {
                    let with_job = made_name(&format!("{id}-{name}"))
                        .map_or_else(|| name.clone(), |made| made.to_string());
                    let mut n = 1;
                    name.clone_from(&with_job);
                    while !free(&name, &taken) {
                        n += 1;
                        name = format!("{with_job}-{n}");
                    }
                }
                taken.insert((dir.clone(), name.clone()), command.clone());
                named.insert(place, name.clone());
                *check = name;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Matching.
// ---------------------------------------------------------------------------------------------

fn map_job(parsed: &Parsed, run: &RunRecord, api: &JobRecord) -> JobMap {
    let mut map = JobMap {
        workflow: run.path.clone(),
        name: api.name.clone(),
        job_key: None,
        matrix: String::new(),
        status: JobStatus::NotMatched,
        steps: Vec::new(),
    };
    let unmatched = |why: &str| -> Vec<StepMap> {
        api.steps
            .iter()
            .filter(|step| !runner_step(&step.name))
            .map(|step| StepMap {
                name: step.name.clone(),
                number: step.number,
                yaml_index: None,
                is: StepIs::NotRecognized {
                    why: why.to_string(),
                },
            })
            .collect()
    };
    match &parsed.state {
        State::NotARepositoryWorkflow => {
            map.status = JobStatus::NotARepositoryWorkflow;
            map.steps = unmatched("not a repository workflow");
            return map;
        }
        State::Unreadable(why) => {
            map.status = JobStatus::Unreadable { why: why.clone() };
            map.steps = unmatched("its workflow can't be read");
            return map;
        }
        State::Read => {}
    }
    let Some((job, variant, matrix)) = find(parsed, &api.name) else {
        map.steps = unmatched("its job isn't matched");
        return map;
    };
    map.job_key = Some(job.key.clone());
    map.matrix = matrix;
    if let Some(why) = &job.not_read {
        map.status = JobStatus::Counted;
        map.steps = unmatched(why);
        return map;
    }
    map.steps = matched_steps(&variant.steps, &api.steps);
    map.status = match job.environment.as_ref().or(variant.deploys.as_ref()) {
        Some(why) => JobStatus::Deploys { why: why.clone() },
        None => JobStatus::Counted,
    };
    map
}

/// The YAML job and variant GitHub's job `name` is, and its matrix values: the one whose name is
/// `name`; else the one whose name with what only CI knows fits it; else the one job whose name
/// is `name` without its parenthesized values, those values standing for the variant's. `None`
/// when none or several fit: several variants of one name can't be told apart.
fn find<'p>(parsed: &'p Parsed, name: &str) -> Option<(&'p Job, &'p Variant, String)> {
    let all = || {
        parsed
            .jobs
            .iter()
            .flat_map(|job| job.variants.iter().map(move |variant| (job, variant)))
    };
    let exact: Vec<(&Job, &Variant)> = all()
        .filter(|(_, variant)| variant.name.literal() == Some(name))
        .collect();
    if let Some((job, variant)) = exact.first() {
        let alike = exact
            .iter()
            .all(|(j, v)| j.key == job.key && v.matrix == variant.matrix);
        return alike.then(|| (*job, *variant, variant.matrix.clone().unwrap_or_default()));
    }
    let cut = name.chars().count() == LONGEST_JOB_NAME && name.ends_with("...");
    let fits: Vec<(&Job, &Variant, Vec<String>)> = all()
        .filter(|(_, variant)| variant.name.literal().is_none())
        .filter_map(|(job, variant)| {
            let found = variant.name.captures(name).or_else(|| {
                cut.then(|| variant.name.starts(&name[..name.len() - 3]))
                    .flatten()
            })?;
            Some((job, variant, found))
        })
        .collect();
    match fits.as_slice() {
        [(job, variant, found)] => {
            let matrix = variant.matrix.clone().unwrap_or_else(|| found.join(", "));
            return Some((job, variant, matrix));
        }
        [_, _, ..] => return None,
        [] => {}
    }
    // Without its matrix values, `test (…)`: a job whose matrix this didn't make the same.
    let values = name.strip_suffix(')')?;
    for (at, _) in values
        .match_indices(" (")
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let (stem, values) = (&values[..at], &values[at + 2..]);
        let jobs: Vec<&Job> = parsed
            .jobs
            .iter()
            .filter(|job| job.base.as_deref() == Some(stem))
            .collect();
        let keys: BTreeSet<&str> = jobs.iter().map(|job| job.key.as_str()).collect();
        if keys.len() == 1 {
            let job = jobs[0];
            return Some((job, &job.fallback, values.to_string()));
        }
    }
    None
}

/// Whether a step GitHub lists by `name` may be the runner's own.
fn runner_step(name: &str) -> bool {
    RUNNER_STEPS.contains(&name) || RUNNER_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// GitHub's steps of a job, each matched to its YAML step: in order, first by a name with
/// nothing unknown, then, past the runner's steps, by one that fits; the runner's left out.
fn matched_steps(yaml: &[Step], api: &[StepRecord]) -> Vec<StepMap> {
    let mut next = 0;
    let mut out = Vec::new();
    for step in api {
        let literal = (next..yaml.len()).find(|&at| {
            yaml[at]
                .names
                .iter()
                .any(|name| name.literal() == Some(step.name.as_str()))
        });
        let at = match literal {
            Some(at) => Some(at),
            None if runner_step(&step.name) => continue,
            None => (next..yaml.len()).find(|&at| {
                yaml[at]
                    .names
                    .iter()
                    .any(|name| name.captures(&step.name).is_some())
            }),
        };
        match at {
            Some(at) => {
                out.push(StepMap {
                    name: step.name.clone(),
                    number: step.number,
                    yaml_index: Some(yaml[at].index),
                    is: yaml[at].is.clone(),
                });
                next = at + 1;
            }
            None => out.push(StepMap {
                name: step.name.clone(),
                number: step.number,
                yaml_index: None,
                is: StepIs::NotRecognized {
                    why: "not matched to a step of its job".into(),
                },
            }),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// YAML, in order.
// ---------------------------------------------------------------------------------------------

/// YAML as written, each mapping's keys in their order: GitHub names a matrix's variants by the
/// order of its keys, and runs a workflow's jobs in theirs, which `serde_json::Map` (sorted, as
/// this build has it) loses. [`Yaml::json`] gives the rest of the code its values.
#[derive(Debug, Clone, PartialEq)]
enum Yaml {
    Scalar(Value),
    List(Vec<Yaml>),
    Mapping(Vec<(String, Yaml)>),
}

impl Yaml {
    fn get(&self, key: &str) -> Option<&Yaml> {
        self.entries()?
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn entries(&self) -> Option<&Vec<(String, Yaml)>> {
        match self {
            Yaml::Mapping(entries) => Some(entries),
            _ => None,
        }
    }

    fn json(&self) -> Value {
        match self {
            Yaml::Scalar(value) => value.clone(),
            Yaml::List(items) => Value::Array(items.iter().map(Yaml::json).collect()),
            Yaml::Mapping(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(key, value)| (key.clone(), value.json()))
                    .collect(),
            ),
        }
    }

    /// `text`, a file at `path`, read as YAML with the limits hushrun reads its own with.
    fn parse(path: &str, text: &str) -> Result<Yaml, String> {
        hushrun_core::yaml::parse::<Yaml>(path, text.as_bytes()).map_err(|error| error.message)
    }
}

impl<'de> serde::Deserialize<'de> for Yaml {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Yaml, D::Error> {
        deserializer.deserialize_any(YamlVisitor)
    }
}

struct YamlVisitor;

impl<'de> serde::de::Visitor<'de> for YamlVisitor {
    type Value = Yaml;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YAML")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::Bool(v)))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::Number(v.into())))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::Number(v.into())))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(
            Number::from_f64(v).map_or(Value::Null, Value::Number),
        ))
    }

    fn visit_str<E>(self, v: &str) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::String(v.to_string())))
    }

    fn visit_string<E>(self, v: String) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::String(v)))
    }

    fn visit_unit<E>(self) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::Null))
    }

    fn visit_none<E>(self) -> Result<Yaml, E> {
        Ok(Yaml::Scalar(Value::Null))
    }

    fn visit_some<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Yaml, D::Error> {
        serde::Deserialize::deserialize(deserializer)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Yaml, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Yaml>()? {
            items.push(item);
        }
        Ok(Yaml::List(items))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Yaml, A::Error> {
        let mut entries = Vec::new();
        while let Some((key, value)) = map.next_entry::<Yaml, Yaml>()? {
            let key = match &key {
                Yaml::Scalar(scalar) => text_of(scalar).unwrap_or_default(),
                other => other.json().to_string(),
            };
            entries.push((key, value));
        }
        Ok(Yaml::Mapping(entries))
    }
}

// ---------------------------------------------------------------------------------------------
// Reading.
// ---------------------------------------------------------------------------------------------

/// The repository's files at a commit, each read once.
struct Reader<'r> {
    read: &'r dyn Fn(&str) -> Option<String>,
    cache: RefCell<BTreeMap<String, Option<String>>>,
}

impl<'r> Reader<'r> {
    fn new(read: &'r dyn Fn(&str) -> Option<String>) -> Reader<'r> {
        Reader {
            read,
            cache: RefCell::new(BTreeMap::new()),
        }
    }

    fn get(&self, path: &str) -> Option<String> {
        let path = normalized(path);
        if let Some(found) = self.cache.borrow().get(&path) {
            return found.clone();
        }
        let found = (self.read)(&path);
        self.cache.borrow_mut().insert(path, found.clone());
        found
    }

    fn paths(&self) -> Vec<String> {
        self.cache.borrow().keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn run(path: &str) -> RunRecord {
        serde_json::from_value(json!({
            "id": 1, "workflow_id": 2, "path": path, "event": "push", "head_sha": "abc",
            "status": "completed", "conclusion": "success",
        }))
        .expect("a run")
    }

    /// A job GitHub lists, with its steps' names in order.
    fn job(name: &str, steps: &[&str]) -> JobRecord {
        let steps: Vec<Value> = steps
            .iter()
            .enumerate()
            .map(|(at, step)| json!({ "name": step, "number": at + 1 }))
            .collect();
        serde_json::from_value(json!({ "id": 3, "run_id": 1, "name": name, "steps": steps }))
            .expect("a job")
    }

    /// `jobs` mapped against `yaml` at `.github/workflows/ci.yml`, with `files` the rest of the
    /// repository.
    fn mapped(yaml: &str, files: &[(&str, &str)], jobs: &[JobRecord]) -> Vec<JobMap> {
        let files: BTreeMap<String, String> = files
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect();
        let read = |path: &str| files.get(path).cloned();
        let parsed = parse(".github/workflows/ci.yml", yaml, &read);
        map_jobs(&parsed, &run(".github/workflows/ci.yml"), jobs)
    }

    fn one(yaml: &str, files: &[(&str, &str)], name: &str, steps: &[&str]) -> JobMap {
        mapped(yaml, files, &[job(name, steps)]).remove(0)
    }

    fn check(name: &str, command: &str) -> StepIs {
        StepIs::Check {
            check: name.into(),
            command: command.into(),
        }
    }

    fn not(why: &str) -> StepIs {
        StepIs::NotRecognized { why: why.into() }
    }

    /// Each step's YAML index and what it is.
    fn steps(map: &JobMap) -> Vec<(Option<usize>, StepIs)> {
        map.steps
            .iter()
            .map(|step| (step.yaml_index, step.is.clone()))
            .collect()
    }

    /// What the names of `job`'s variants are, in order.
    fn names(job: &str) -> Vec<String> {
        let job = Yaml::parse("x.yml", job).expect("yaml");
        shapes_of(&job, &job.json(), "test", &Context::default())
            .into_iter()
            .map(|shape| shape.name.literal().expect("known").to_string())
            .collect()
    }

    // Trimmed from hushrun/hushrun's .github/workflows/ci.yml, as run 45661173388 ran it.
    const HUSHRUN_CI: &str = r#"
name: CI
on:
  push:
jobs:
  fmt:
    name: rustfmt
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: hushrun/hushrun/action/setup@0d6c719855fbae11fbf7495fa2d16b29ab0d8e31 # v0.9.0
      - run: hushrun run fmt -- cargo fmt --all --check
  deny:
    name: cargo deny
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      - uses: EmbarkStudios/cargo-deny-action@3c6349835b2b7b196a839186cb8b78e02f7b5f25 # v2.1.1
        with:
          command: check
  build:
    name: build (${{ matrix.target }})
    strategy:
      fail-fast: false
      matrix:
        include:
          - { target: x86_64-unknown-linux-musl, os: ubuntu-latest, image: true }
          - { target: aarch64-unknown-linux-musl, os: ubuntu-22.04-arm }
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      - run: rustup target add ${{ matrix.target }}
      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2
        with:
          key: ${{ matrix.target }}
      - run: sudo apt-get update && sudo apt-get install -y musl-tools
      - run: cargo build --locked --release --package hushrun --target ${{ matrix.target }}
      - shell: bash
        run: |
          bin=target/${{ matrix.target }}/release/hushrun
          "$bin" --version
          ls -l "$bin"*
      - if: matrix.image
        run: |
          set -euo pipefail
          mkdir -p target/image/dist/amd64
          docker build --platform linux/amd64 -f deploy/image/Dockerfile -t hushrun:ci target/image
"#;

    const CHECKOUT: &str = "Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1";

    // covers: C-211
    #[test]
    fn hushrun_s_own_jobs_map_to_their_steps_and_checks() {
        // Job and step names as GitHub listed them for hushrun/hushrun, run 45661173388.
        let jobs = [
            job(
                "rustfmt",
                &[
                    "Set up job",
                    CHECKOUT,
                    "Run hushrun/hushrun/action/setup@0d6c719855fbae11fbf7495fa2d16b29ab0d8e31",
                    "Run hushrun run fmt -- cargo fmt --all --check",
                    &format!("Post {CHECKOUT}"),
                    "Complete job",
                ],
            ),
            job(
                "cargo deny",
                &[
                    "Set up job",
                    "Build EmbarkStudios/cargo-deny-action@3c6349835b2b7b196a839186cb8b78e02f7b5f25",
                    CHECKOUT,
                    "Run EmbarkStudios/cargo-deny-action@3c6349835b2b7b196a839186cb8b78e02f7b5f25",
                    &format!("Post {CHECKOUT}"),
                    "Complete job",
                ],
            ),
            job(
                "build (x86_64-unknown-linux-musl)",
                &[
                    "Set up job",
                    CHECKOUT,
                    "Run rustup target add x86_64-unknown-linux-musl",
                    "Run Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6",
                    "Run sudo apt-get update && sudo apt-get install -y musl-tools",
                    "Run cargo build --locked --release --package hushrun --target x86_64-unknown-linux-musl",
                    "Run bin=target/x86_64-unknown-linux-musl/release/hushrun",
                    "Run set -euo pipefail",
                    "Post Run Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6",
                    &format!("Post {CHECKOUT}"),
                    "Complete job",
                ],
            ),
            job(
                "build (aarch64-unknown-linux-musl)",
                &[
                    "Set up job",
                    CHECKOUT,
                    "Run rustup target add aarch64-unknown-linux-musl",
                    "Run Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6",
                    "Run sudo apt-get update && sudo apt-get install -y musl-tools",
                    "Run cargo build --locked --release --package hushrun --target aarch64-unknown-linux-musl",
                    "Run bin=target/aarch64-unknown-linux-musl/release/hushrun",
                    "Run set -euo pipefail",
                    "Complete job",
                ],
            ),
        ];
        let maps = mapped(HUSHRUN_CI, &[], &jobs);
        let fmt = &maps[0];
        assert_eq!(fmt.status, JobStatus::Counted);
        assert_eq!(fmt.job_key.as_deref(), Some("fmt"));
        assert_eq!(fmt.matrix, "");
        assert_eq!(
            steps(fmt),
            [
                (Some(0), StepIs::Setup),
                (Some(1), StepIs::Setup),
                (
                    Some(2),
                    check("fmt", "hushrun run fmt -- cargo fmt --all --check")
                ),
            ]
        );
        // A Docker action's image is built first, by the runner.
        let deny = &maps[1];
        assert_eq!(deny.job_key.as_deref(), Some("deny"));
        assert_eq!(
            steps(deny),
            [
                (Some(0), StepIs::Setup),
                (
                    Some(1),
                    not(
                        "not recognized: EmbarkStudios/cargo-deny-action@3c6349835b2b7b196a839186cb8b78e02f7b5f25"
                    )
                ),
            ]
        );
        // `include` alone makes each variant; its name fills in `matrix.target`.
        let x86 = &maps[2];
        assert_eq!(x86.job_key.as_deref(), Some("build"));
        assert_eq!(
            x86.matrix,
            "image=true, os=ubuntu-latest, target=x86_64-unknown-linux-musl"
        );
        assert_eq!(
            steps(x86),
            [
                (Some(0), StepIs::Setup),
                (Some(1), StepIs::Setup),
                (Some(2), StepIs::Setup),
                (Some(3), StepIs::Setup),
                (
                    Some(4),
                    not(
                        "not recognized: cargo build --locked --release --package hushrun --target x86_64-unknown-linux-…"
                    )
                ),
                // A variable set, a version asked, a listing: setup.
                (Some(5), StepIs::Setup),
                (
                    Some(6),
                    not(
                        "not recognized: docker build --platform linux/amd64 -f deploy/image/Dockerfile -t hushrun:ci ta…"
                    )
                ),
            ]
        );
        let arm = &maps[3];
        assert_eq!(
            arm.matrix,
            "os=ubuntu-22.04-arm, target=aarch64-unknown-linux-musl"
        );
        assert_eq!(arm.steps.len(), 7);
        assert!(arm.steps.iter().all(|step| step.yaml_index.is_some()));
    }

    // covers: C-211
    #[test]
    fn a_matrix_s_variants_are_named_as_github_names_them() {
        // The keys' values crossed, the first key slowest; `exclude` takes one out.
        assert_eq!(
            names(
                "strategy:\n  matrix:\n    os: [ubuntu-latest, windows-latest]\n    rust: [1.80, stable]\n    exclude:\n      - os: windows-latest\n        rust: 1.8\n"
            ),
            [
                "test (ubuntu-latest, 1.8)",
                "test (ubuntu-latest, stable)",
                "test (windows-latest, stable)",
            ]
        );
        // What `include` adds to a combination isn't in its name; an entry that matches none
        // is a variant of its own, the matrix's keys first.
        assert_eq!(
            names(
                "name: unit\nstrategy:\n  matrix:\n    os: [ubuntu, macos]\n    include:\n      - os: ubuntu\n        coverage: true\n      - experimental: yes\n        os: windows\n"
            ),
            ["unit (ubuntu)", "unit (macos)", "unit (windows, yes)"]
        );
        // An object's values in turn; empty values and nulls left out; numbers and booleans
        // as GitHub prints them.
        assert_eq!(
            names(
                "strategy:\n  matrix:\n    config:\n      - { os: ubuntu, flags: '', debug: false }\n      - { os: macos, flags: null, threads: 2.0 }\n"
            ),
            ["test (ubuntu, false)", "test (macos, 2)"]
        );
        // A name with an expression is filled in, and nothing follows it.
        assert_eq!(
            names(
                "name: Test on ${{ matrix.os }}\nstrategy:\n  matrix:\n    os: [a, b]\n    node: [20]\n"
            ),
            ["Test on a", "Test on b"]
        );
        // No matrix: the name, or the key.
        assert_eq!(names("runs-on: ubuntu-latest\n"), ["test"]);
        // Past 100 characters: 97 and `...`.
        let long = format!(
            "name: {}\nstrategy:\n  matrix:\n    os: [ubuntu-latest]\n",
            "n".repeat(95)
        );
        assert_eq!(names(&long), [format!("{} (...", "n".repeat(95))]);
    }

    // covers: C-211
    #[test]
    fn include_matches_values_as_github_s_equality_does() {
        let job = Yaml::parse(
            "x.yml",
            "strategy:\n  matrix:\n    node: [20, 22]\n    os: [Linux]\n    include:\n      - node: '22'\n        os: linux\n        lts: true\n      - lts: no\n",
        )
        .expect("yaml");
        let found = combinations(&job, &Context::default())
            .expect("known")
            .expect("some");
        let labels: Vec<String> = found.iter().map(|c| label_of(&c.values)).collect();
        // `'22'` is 22, `linux` is `Linux`; an entry of no matrix key goes to every one, later
        // entries over earlier.
        assert_eq!(
            labels,
            ["lts=no, node=20, os=Linux", "lts=no, node=22, os=Linux"]
        );
        assert_eq!(found[1].segments, ["22", "Linux"]);
    }

    const UNNAMED: &str = r#"
on: push
jobs:
  test:
    strategy:
      matrix:
        os: [ubuntu-latest, windows-latest]
        rust: ["1.80", stable]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - run: cargo test --workspace
  dynamic:
    needs: test
    strategy:
      matrix: ${{ fromJSON(needs.test.outputs.matrix) }}
    runs-on: ubuntu-latest
    steps:
      - run: cargo test -p ${{ matrix.crate }}
"#;

    // covers: C-211
    #[test]
    fn a_job_is_matched_by_its_name_then_by_its_name_without_its_values() {
        let test = one(
            UNNAMED,
            &[],
            "test (windows-latest, 1.80)",
            &[
                "Set up job",
                "Run actions/checkout@v4",
                "Run cargo test --workspace",
            ],
        );
        assert_eq!(test.status, JobStatus::Counted);
        assert_eq!(test.job_key.as_deref(), Some("test"));
        assert_eq!(test.matrix, "os=windows-latest, rust=1.80");
        assert_eq!(
            steps(&test),
            [
                (Some(0), StepIs::Setup),
                (Some(1), check("test", "cargo test --workspace")),
            ]
        );
        // A matrix only CI knows: the name without its values is the job's, and the values
        // stand for the variant. The step's unknown value fits GitHub's name.
        let dynamic = one(
            UNNAMED,
            &[],
            "dynamic (hushrun-core)",
            &["Run cargo test -p hushrun-core"],
        );
        assert_eq!(dynamic.job_key.as_deref(), Some("dynamic"));
        assert_eq!(dynamic.matrix, "hushrun-core");
        assert_eq!(
            steps(&dynamic),
            // `test` is the first job's other command: init names this one after its job.
            [(
                Some(0),
                check("dynamic-test", "cargo test -p ${{ matrix.crate }}")
            )]
        );
        // A variant this matrix doesn't make, of a job of a known matrix, still finds its job.
        let other = one(UNNAMED, &[], "test (macos-latest, beta)", &[]);
        assert_eq!(other.job_key.as_deref(), Some("test"));
        assert_eq!(other.matrix, "macos-latest, beta");
        // Nothing fits.
        let none = one(UNNAMED, &[], "lint", &["Set up job", "Run cargo clippy"]);
        assert_eq!(none.status, JobStatus::NotMatched);
        assert_eq!(none.job_key, None);
        assert_eq!(steps(&none), [(None, not("its job isn't matched"))]);
    }

    // covers: C-211
    #[test]
    fn a_name_several_variants_or_jobs_share_is_not_matched() {
        let yaml = r#"
on: push
jobs:
  a:
    name: test (${{ matrix.os }})
    strategy:
      matrix:
        os: [linux]
        rust: [stable, beta]
    steps:
      - run: cargo test
  b:
    name: lint
    strategy:
      matrix:
        shard: ${{ fromJSON('[1, 2]') }}
    steps:
      - run: cargo clippy
  c:
    name: lint
    strategy:
      matrix:
        part: ${{ fromJSON('[1, 2]') }}
    steps:
      - run: cargo clippy
"#;
        // `rust` isn't in the name: the two variants can't be told apart.
        assert_eq!(
            one(yaml, &[], "test (linux)", &[]).status,
            JobStatus::NotMatched
        );
        // Two jobs of the same name, and values only CI knows.
        assert_eq!(
            one(yaml, &[], "lint (1)", &[]).status,
            JobStatus::NotMatched
        );
    }

    // covers: C-211
    #[test]
    fn a_called_workflow_s_jobs_are_caller_slash_callee() {
        let caller = r#"
on: push
jobs:
  call:
    strategy:
      matrix:
        os: [linux, mac]
    uses: ./.github/workflows/test.yml
    with:
      target: ${{ matrix.os }}-gnu
  release:
    uses: acme/shared/.github/workflows/release.yml@v1
"#;
        let callee = r#"
on:
  workflow_call:
    inputs:
      target: { type: string }
      features: { type: string, default: all }
jobs:
  test:
    name: test ${{ inputs.target }}
    strategy:
      matrix:
        rust: [stable]
    steps:
      - run: cargo test --target ${{ inputs.target }} --features ${{ inputs.features }}
"#;
        let files = [(".github/workflows/test.yml", callee)];
        let map = one(
            caller,
            &files,
            "call (mac) / test mac-gnu",
            &["Run cargo test --target mac-gnu --features all"],
        );
        assert_eq!(map.status, JobStatus::Counted);
        assert_eq!(map.job_key.as_deref(), Some("call/test"));
        assert_eq!(map.matrix, "os=mac, rust=stable");
        assert_eq!(
            steps(&map),
            [(
                Some(0),
                check("test", "cargo test --target mac-gnu --features all")
            )]
        );
        // Another repository's workflow isn't read: its steps aren't counted.
        let remote = one(caller, &files, "release / publish", &["Run make publish"]);
        assert_eq!(remote.job_key.as_deref(), Some("release"));
        assert_eq!(
            steps(&remote),
            [(
                None,
                not(
                    "not recognized: acme/shared/.github/workflows/release.yml@v1, another repository's workflow"
                )
            )]
        );
        // What was read beside the file.
        let read = |path: &str| (path == files[0].0).then(|| callee.to_string());
        let parsed = parse(".github/workflows/ci.yml", caller, &read);
        assert_eq!(parsed.reads(), [".github/workflows/test.yml"]);
    }

    // covers: C-211
    #[test]
    fn a_step_is_named_as_github_names_it() {
        let yaml = r#"
on: push
jobs:
  test:
    strategy:
      matrix:
        os: [linux]
    steps:
      - run: |

          echo one
          echo two
      - name: "  Test on ${{ matrix.os }}"
        run: make test
      - uses: docker://alpine:3.20
        with:
          args: true
      - if: failure()
        run: echo ${{ steps.x.outputs.y }} ${{ matrix.os }}
      - name: Post results
        run: echo done
"#;
        let map = one(
            yaml,
            &[],
            "test (linux)",
            &[
                "Set up job",
                "Pull alpine:3.20",
                "Run echo one",
                "Test on linux",
                "Run alpine:3.20",
                // A step GitHub didn't run shows its expressions as written.
                "Run echo ${{ steps.x.outputs.y }} ${{ matrix.os }}",
                // The workflow's own step, though it starts as the runner's do.
                "Post results",
                "Complete job",
            ],
        );
        let indexes: Vec<Option<usize>> = map.steps.iter().map(|s| s.yaml_index).collect();
        assert_eq!(indexes, [Some(0), Some(1), Some(2), Some(3), Some(4)]);
        assert_eq!(map.steps[1].is, check("test", "make test"));
        // A step no name fits is listed, not counted.
        let odd = one(yaml, &[], "test (linux)", &["Run something else"]);
        assert_eq!(
            steps(&odd),
            [(None, not("not matched to a step of its job"))]
        );
    }

    fn step_is(run: &str, files: &[(&str, &str)]) -> StepIs {
        let yaml = format!(
            "on: push\nenv:\n  SUITE: unit\njobs:\n  test:\n    strategy:\n      matrix:\n        py: ['3.12']\n    steps:\n      - name: the step\n        run: |\n{}\n",
            run.lines()
                .map(|line| format!("          {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let map = one(&yaml, files, "test (3.12)", &["the step"]);
        map.steps[0].is.clone()
    }

    // covers: C-211
    #[test]
    fn a_step_is_a_check_when_hushrun_run_names_it() {
        assert_eq!(
            step_is("npx --yes hushrun run --scope api test -- cargo test", &[]),
            check(
                "test",
                "npx --yes hushrun run --scope api test -- cargo test"
            )
        );
        assert_eq!(
            step_is(
                "./target/release/hushrun run --force lint-${{ matrix.py }} -- ruff check .",
                &[]
            ),
            check(
                "lint-3.12",
                "./target/release/hushrun run --force lint-3.12 -- ruff check ."
            )
        );
        assert_eq!(
            step_is("pnpm exec hushrun run e2e -- pnpm test:e2e", &[]),
            check("e2e", "pnpm exec hushrun run e2e -- pnpm test:e2e")
        );
        assert_eq!(
            step_is("hushrun run --stage build -- make", &[]),
            not("a stage of a build, not a check: hushrun run --stage build -- make")
        );
    }

    // covers: C-211
    #[test]
    fn a_wrapped_steps_scope_reaches_the_scopes() {
        // The scopes read `--scope` from the step's command: the mapping keeps it there.
        let StepIs::Check { check, command } =
            step_is("hushrun run --scope back test -- cargo test", &[])
        else {
            panic!("a check");
        };
        let policy = "version: 1\nscopes:\n  back:\n    include: [\"back/**\"]\n  ui:\n    include: [\"ui/**\"]\n";
        let scoper =
            super::super::scopes::Scoper::from_policy("acme/shop", policy.as_bytes()).unwrap();
        let scope = scoper.scope_of(&check, &command);
        assert_eq!((scope.name(), scope.is_fallback()), ("back", false));
    }

    // covers: C-211
    #[test]
    fn a_step_is_a_check_when_the_table_knows_its_command() {
        // Filled in as CI fills it in, and named as init names it.
        assert_eq!(
            step_is("pytest -m ${{ env.SUITE }}", &[]),
            check("test", "pytest -m unit")
        );
        // What only sets up or shows doesn't stop it; a redirection's file isn't a command.
        assert_eq!(
            step_is(
                "set -euo pipefail\npip install -e .\necho \"x=1\" >> \"$GITHUB_ENV\"\ncd api && cargo clippy --all-targets\ncat <<EOF > notes.txt\nanything at all\nEOF",
                &[]
            ),
            check("clippy", "cargo clippy --all-targets")
        );
        // Several checks: named after the first.
        assert_eq!(
            step_is("cargo fmt --all --check\ncargo test", &[]),
            check("fmt", "cargo fmt --all --check && cargo test")
        );
        // A script, or anything the table doesn't know, isn't one, nor is a step that also
        // runs one.
        assert_eq!(
            step_is("./ci/test.sh", &[]),
            not("not recognized: ./ci/test.sh")
        );
        assert_eq!(
            step_is("cargo test\n./scripts/upload.sh", &[]),
            not("not recognized: ./scripts/upload.sh")
        );
        // One the table leaves can't skip.
        assert!(matches!(
            step_is("cargo audit", &[]),
            StepIs::NotRecognized { why } if why.starts_with("cargo audit: ")
        ));
        // What only installs is setup.
        assert_eq!(step_is("npm ci\nnode --version", &[]), StepIs::Setup);
        // A `case` arm's pattern isn't a command (hushrun's ci.yml installs Node so).
        assert_eq!(
            step_is(
                "case \"$RUNNER_OS-$RUNNER_ARCH\" in\n  Linux-X64) platform=linux-x64 ;;\n  *) platform=darwin-x64 ;;\nesac\ncurl -fsSL https://example.com/node.tar.xz | tar -xJ",
                &[]
            ),
            StepIs::Setup
        );
    }

    // covers: C-211
    #[test]
    fn a_test_in_double_brackets_is_one_command() {
        // Its `&&`, `||` and `( )` are the test's, not commands (hushrun's publish.yml and
        // cloud's deploy.yml test so); what the step really runs is what's quoted.
        assert_eq!(
            step_is(
                "if ! [[ \"$v\" =~ ^[0-9]+([-+][0-9a-z.-]+)?$ ]]; then\n  exit 1\nfi\n./scripts/release.sh",
                &[]
            ),
            not("not recognized: ./scripts/release.sh")
        );
        assert_eq!(
            step_is(
                "if [[ \"$a\" == x && \"$b\" == y || -z \"$c\" ]]; then exit 0; fi\n./deploy.sh",
                &[]
            ),
            not("not recognized: ./deploy.sh")
        );
        // A test alone only decides: setup, and what follows it on the line still counts.
        assert_eq!(
            step_is("[[ -n \"$CI\" && -d target ]] && cargo test", &[]),
            check("test", "cargo test")
        );
    }

    // covers: C-211
    #[test]
    fn a_task_runner_s_target_is_read_where_its_step_runs() {
        let yaml = "on: push\njobs:\n  api:\n    defaults:\n      run:\n        working-directory: ./backend\n    steps:\n      - run: make ci-test\n";
        let files = [("backend/Makefile", "ci-test:\n\tcargo test --workspace\n")];
        let map = one(yaml, &files, "api", &["Run make ci-test"]);
        assert_eq!(steps(&map), [(Some(0), check("ci-test", "make ci-test"))]);
    }

    // covers: C-211
    #[test]
    fn a_composite_action_is_a_check_when_it_runs_exactly_one() {
        let yaml = r#"
on: push
jobs:
  test:
    steps:
      - uses: ./.github/actions/test
        with:
          package: core
      - uses: ./.github/actions/both
      - uses: ./.github/actions/node
"#;
        let test = "inputs:\n  package: { required: true }\nruns:\n  using: composite\n  steps:\n    - uses: actions/setup-python@v5\n    - run: pip install -e .\n      shell: bash\n    - run: pytest packages/${{ inputs.package }}\n      shell: bash\n";
        let both = "runs:\n  using: composite\n  steps:\n    - run: cargo clippy\n      shell: bash\n    - run: cargo test\n      shell: bash\n";
        let node = "runs:\n  using: node20\n  main: index.js\n";
        let files = [
            (".github/actions/test/action.yml", test),
            (".github/actions/both/action.yaml", both),
            (".github/actions/node/action.yml", node),
        ];
        let map = one(
            yaml,
            &files,
            "test",
            &[
                "Run ./.github/actions/test",
                "Run ./.github/actions/both",
                "Run ./.github/actions/node",
            ],
        );
        assert_eq!(
            steps(&map),
            [
                (Some(0), check("test", "pytest packages/core")),
                (
                    Some(1),
                    not("not recognized: ./.github/actions/both runs 2 checks")
                ),
                (
                    Some(2),
                    not("not recognized: ./.github/actions/node, a node20 action")
                ),
            ]
        );
    }

    // covers: C-211
    #[test]
    fn a_job_that_deploys_is_never_counted() {
        let yaml = r#"
on: push
jobs:
  pages:
    environment:
      name: github-pages
    steps:
      - run: npm test
  publish:
    steps:
      - run: cargo test
      - run: cargo publish
  image:
    steps:
      - uses: docker/build-push-action@v6
        with:
          push: ${{ github.ref == 'refs/heads/main' }}
"#;
        let pages = one(yaml, &[], "pages", &["Run npm test"]);
        assert_eq!(
            pages.status,
            JobStatus::Deploys {
                why: "environment: github-pages".into()
            }
        );
        let publish = one(
            yaml,
            &[],
            "publish",
            &["Run cargo test", "Run cargo publish"],
        );
        assert_eq!(
            publish.status,
            JobStatus::Deploys {
                why: "deploys: cargo publish".into()
            }
        );
        assert_eq!(
            publish.steps[1].is,
            StepIs::Deploys {
                why: "deploys: cargo publish".into()
            }
        );
        let image = one(yaml, &[], "image", &["Run docker/build-push-action@v6"]);
        assert!(matches!(image.status, JobStatus::Deploys { .. }));
    }

    // covers: C-211
    #[test]
    fn a_run_s_workflow_that_isn_t_a_readable_file_is_said_so() {
        let jobs = [job("Dependabot", &["Set up job", "Run Dependabot"])];
        let nothing = |_: &str| None;
        let dynamic = map_run(
            &run("dynamic/dependabot/dependabot-updates"),
            &jobs,
            &nothing,
        );
        assert_eq!(dynamic[0].status, JobStatus::NotARepositoryWorkflow);
        assert_eq!(
            steps(&dynamic[0]),
            [(None, not("not a repository workflow"))]
        );
        let gone = map_run(&run(".github/workflows/old.yml"), &jobs, &nothing);
        assert!(matches!(gone[0].status, JobStatus::Unreadable { .. }));
        let broken = |_: &str| Some("jobs: [".to_string());
        let broken = map_run(&run(".github/workflows/ci.yml"), &jobs, &broken);
        assert!(matches!(
            &broken[0].status,
            JobStatus::Unreadable { why } if why.starts_with("it doesn't read as YAML")
        ));
    }

    // covers: C-211
    #[test]
    fn a_check_takes_the_name_init_gives_it() {
        let yaml = r#"
on: push
jobs:
  unit:
    steps:
      - run: cargo test
  docs:
    steps:
      - run: cargo test
  lint:
    steps:
      - run: cargo test --doc
"#;
        // The same command in two jobs takes each job's name; another command under a name
        // taken takes its job's.
        let maps = mapped(
            yaml,
            &[],
            &[
                job("unit", &["Run cargo test"]),
                job("docs", &["Run cargo test"]),
                job("lint", &["Run cargo test --doc"]),
            ],
        );
        let named: Vec<StepIs> = maps.iter().map(|map| map.steps[0].is.clone()).collect();
        assert_eq!(
            named,
            [
                check("unit-test", "cargo test"),
                check("docs-test", "cargo test"),
                check("test", "cargo test --doc"),
            ]
        );
    }

    // covers: C-211
    #[test]
    fn a_long_job_name_matches_where_github_cut_it() {
        let yaml = format!(
            "on: push\njobs:\n  long:\n    name: {} ${{{{ github.ref }}}} end\n    steps:\n      - run: cargo test\n",
            "n".repeat(96)
        );
        let name = format!("{} refs/heads/main end", "n".repeat(96));
        let cut = format!("{}...", &name[..97]);
        let map = one(&yaml, &[], &cut, &["Run cargo test"]);
        assert_eq!(map.job_key.as_deref(), Some("long"));
    }

    // covers: C-211
    #[test]
    fn patterns_fill_in_what_is_known_and_match_the_rest() {
        let cx = Context {
            matrix: Some(Map::from_iter([("os".to_string(), json!("linux"))])),
            env: BTreeMap::from([("A".to_string(), "1".to_string())]),
            inputs: None,
        };
        let pattern = fill(
            "x ${{ matrix.os }} ${{ env.A }} ${{ inputs.b }} ${{ matrix.none }}.",
            &cx,
        );
        assert_eq!(
            pattern.captures("x linux 1 anything ."),
            Some(vec!["anything".to_string()])
        );
        assert_eq!(pattern.captures("x mac 1 y ."), None);
        assert_eq!(
            fill_text("a ${{ inputs.b }} ${{ matrix.os }}", &cx),
            "a ${{ inputs.b }} linux"
        );
        assert_eq!(
            Pattern::text("\n  \tfirst\nsecond").first_line(),
            Pattern::text("first")
        );
        assert_eq!(logical_lines("a \\\n  b\nc"), ["a    b", "c"]);
        assert_eq!(heredoc_end("cat <<-'EOF' > x"), Some("EOF".to_string()));
        assert_eq!(heredoc_end("cat <<< word"), None);
    }
}
