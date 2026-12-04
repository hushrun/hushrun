//! `hushrun why NAME UNIT [-- COMMAND]` (C-37, \[ADR 0073\]): what a run of the check would do with
//! one test file, for the files on disk now, and why, from what this machine knows (RFC 0003
//! §1.3). The check's COMMAND is the one its newest run here had, as this machine's store keeps
//! it (ADR 0072), unless one is given after `--`. It reads `hushrun.yaml`, the store and one
//! batch lookup of results, read-only (the outbox isn't sent), and writes nothing (ADR 0061):
//! agents may run it. Nothing of what it reads or says goes anywhere but the lookup's keys (ADR
//! 0048).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use serde_json::json;

use hushrun_ci::Env;
use hushrun_core::counts_from::Rule;
use hushrun_core::names::ScopeName;
use hushrun_core::units::KeyBase;

use crate::cli::{GlobalOpts, WhyArgs};
use crate::cmd::wrap::{relative, repository_of, scope_tree};
use crate::context::{Content, Source};
use crate::exit::{CmdResult, Exit, Failure};
use crate::output::{self, Format};
use crate::results::{self, Backend, Place, RunResult, Selection};
use crate::units::{self, db, store, why};
use hushrun_vcs::Snapshot;

/// The schema of `--format json`'s answer.
const SCHEMA: &str = "hushrun.why/v1";

pub fn run(global: &GlobalOpts, args: &WhyArgs) -> CmdResult {
    let check = &args.check;
    let content = Content::open(global, Source::Repo(Snapshot::Worktree)).map_err(|_| {
        Failure::new(
            Exit::Usage,
            anyhow!("this isn't a git repository: run it in the repository whose check it is"),
        )
    })?;
    let root = content.vcs.root().to_path_buf();
    let repository = hushrun_ci::context(&Env::from_process())
        .repository
        .or_else(|| repository_of(&content));
    // \[ADR 0176\] With the check's name alone, the whole check (C-176).
    let Some(unit) = args.unit.as_deref() else {
        return whole(global, check, &content, repository.as_deref());
    };
    let here = std::env::current_dir().unwrap_or_else(|_| root.clone());
    // \[C-39\] `UNIT::TEST`: the test file's path from the root, and the test's id as given.
    let unit = match unit.split_once("::") {
        Some((file, id)) => format!("{}::{id}", from_root(&root, &here, file)),
        None => from_root(&root, &here, unit),
    };
    let tests = content
        .policy
        .as_ref()
        .and_then(|policy| policy.tests.get(check))
        .cloned();
    let cache = crate::context::cache_dir();
    let store_path = cache
        .as_deref()
        .map(|cache| db::path(cache, repository.as_deref()));

    // Which command, cwd and scope: COMMAND here, or the check's newest run here.
    let mut notes = Vec::new();
    let (command, cwd, scope) = if args.command.is_empty() {
        let rows = match &store_path {
            Some(path) => db::checks_named(path, check.as_str()).map_err(|unread| unread.why()),
            None => Err("there is no cache directory".to_string()),
        };
        match rows {
            Ok(rows) if !rows.is_empty() => {
                let newest = &rows[0];
                if rows.len() > 1 {
                    notes.push(format!(
                        "{check} ran here with {} commands: this is its newest, `{}`; name another after --",
                        rows.len(),
                        newest.command.join(" ")
                    ));
                }
                let scope = ScopeName::new(newest.scope.clone()).map_err(|e| {
                    Failure::new(Exit::Unexpected, anyhow!("the store names a scope: {e}"))
                })?;
                (newest.command.clone(), newest.cwd.clone(), scope)
            }
            found => {
                let why = match found {
                    Err(why) => format!(
                        "this machine's record of what test files read can't be read here ({why})"
                    ),
                    Ok(_) if tests.as_ref().is_none_or(|t| !t.is_on()) => format!(
                        "{check}'s `tests` is off in hushrun.yaml: its test files run with it, whole, whenever it runs"
                    ),
                    Ok(_) => format!(
                        "this machine has never seen {check} run with its test files observed, so it doesn't know its command: run it with `hushrun run {check} -- COMMAND`, or name COMMAND after --"
                    ),
                };
                return answer(global, check.as_str(), &[], &unit, None, &why, &notes);
            }
        }
    } else {
        let cwd = relative(&root, &here).map_err(|e| Failure::new(Exit::Usage, e))?;
        let subject = content
            .subject(&args.scopes, None)
            .map_err(|f| Failure::new(Exit::Usage, f.error))?;
        (args.command.clone(), cwd, subject.scope)
    };

    let (digest, tree) = scope_tree(global, &scope).map_err(|e| Failure::new(Exit::Usage, e))?;
    let external = content
        .external(&scope)
        .map_err(|e| Failure::new(Exit::Usage, e))?;
    let (_, rule) = results::run_key(
        content.policy.as_ref(),
        check,
        &command,
        &cwd,
        &scope,
        &digest,
        &external,
    )
    .map_err(|e| Failure::new(Exit::Usage, e))?;
    let base = KeyBase {
        check: check.clone(),
        command: command.clone(),
        cwd: cwd.clone(),
        scope,
        external: (!external.is_empty()).then(|| json!(external)),
        counts_from: rule.as_ref().map(Rule::normal),
    };

    // Where results are found, read-only: a server's batch lookup that sends nothing waiting in
    // the outbox, or this machine's directory.
    let backend = Backend::select(Some(&root));
    let job = hushrun_ci::result_job(&Env::from_process());
    let counts = |run: &RunResult| run.counts_in(job.as_deref(), None);
    let local;
    let server;
    let held: Result<&dyn store::UnitResults, String> = match (&backend, &cache) {
        (Ok(Selection::On(backend)), Some(cache)) => match backend.place() {
            Place::Server { base: url, .. } => {
                server = store::Server {
                    backend,
                    base: url,
                    check: check.to_string(),
                    repository: repository.clone(),
                    job: job.clone(),
                    variant: None,
                    cache: cache.clone(),
                    read_only: true,
                };
                Ok(&server)
            }
            Place::Directory { .. } => {
                match units::local_store(repository.as_deref(), check.as_str()) {
                    Some(found) => {
                        local = found;
                        Ok(&local)
                    }
                    None => Err("there is no results directory here".to_string()),
                }
            }
        },
        (Ok(Selection::On(_)), None) => Err("there is no cache directory".to_string()),
        (Ok(Selection::Off(off)), _) => Err(format!("results are off: {}", off.reason())),
        (Err(err), _) => Err(format!("{err:#}")),
    };
    let store_path = store_path.unwrap_or_else(|| PathBuf::from("-"));
    let explained = why::explain(&why::WhyInput {
        base,
        repository: repository.as_deref(),
        tests: tests.as_ref(),
        unit: &unit,
        tree: &tree,
        root: &root,
        cwd: &root.join(&cwd),
        store: &store_path,
        results: held,
        counts: &counts,
    });
    // \[C-167\] What the server holds of it: one more line when it failed and passed on the same
    // files, under a key it would record under now.
    let mut explained = explained;
    if let Ok(Selection::On(backend)) = &backend
        && !explained.keys.is_empty()
        && let Some(flaky) = backend.flaky_units(check.as_str(), repository.as_deref())
        && let Some(told) = explained
            .keys
            .iter()
            .filter_map(|key| flaky.get(key))
            .max_by_key(|told| told.events)
    {
        explained.detail.push(format!(
            "it has failed and passed on the same files {} in the last 30 days, last on {}",
            if told.events == 1 {
                "1 time".to_string()
            } else {
                format!("{} times", units::words::thousands(told.events))
            },
            told.last_at.get(..10).unwrap_or(&told.last_at)
        ));
    }
    let says = explained.says.clone();
    answer(
        global,
        check.as_str(),
        &command,
        &unit,
        Some(&explained),
        &says,
        &notes,
    )
}

/// \[ADR 0176\] `hushrun why NAME`: why the check ran, or would run, on the files on disk now,
/// from what this machine remembers of it (C-175) and one `git diff-tree` between the tree its
/// last pass here was on and the worktree's (C-176). It reads, and writes nothing.
fn whole(
    global: &GlobalOpts,
    check: &hushrun_core::names::CheckName,
    content: &Content,
    repository: Option<&str>,
) -> CmdResult {
    use crate::check_here::{self, Tense};
    let now = crate::cmd::wrap::now(global).millis();
    let mut notes = Vec::new();
    let in_ci = hushrun_ci::in_ci(&Env::from_process());
    let records: Vec<check_here::Record> = check_here::directory()
        .filter(|_| !in_ci)
        .map(|dir| check_here::all(&dir, repository))
        .unwrap_or_default()
        .into_iter()
        .filter(|record| record.check == check.as_str() && record.newest(now).is_some())
        .collect();
    let newest = records
        .iter()
        .max_by_key(|record| record.newest(now).map(|run| run.at));
    let Some(record) = newest else {
        let says = if in_ci {
            format!("{check}: hushrun keeps nothing of a check's runs in CI")
        } else {
            format!(
                "{check}: this machine has no run of it in the last 30 days to say why it runs: `hushrun run {check} -- COMMAND` keeps one"
            )
        };
        return whole_answer(global, check.as_str(), &[], "unknown", &says, &[], None);
    };
    if records.len() > 1 {
        notes.push(format!(
            "{check} ran here with {} commands: this is its newest, `{}`",
            records.len(),
            record.command.join(" ")
        ));
    }
    let key = ScopeName::new(record.scope.clone())
        .ok()
        .and_then(|scope| key_now(content, check, record, &scope));
    let Some((key, scope)) = key else {
        let says = format!(
            "{check} runs: hushrun can't read its code now, in scope {}",
            record.scope
        );
        return whole_answer(
            global,
            check.as_str(),
            &record.command,
            "run",
            &says,
            &notes,
            None,
        );
    };
    let runs: Vec<&check_here::Run> = record.kept(now).collect();
    let newest = runs.last().copied();
    let ran_now = newest.is_some_and(|run| run.key == key);
    // The run to explain: the newest when it was on this code, else the one that would come.
    let before: &[&check_here::Run] = if ran_now {
        &runs[..runs.len() - 1]
    } else {
        &runs
    };
    let tense = if ran_now { Tense::Ran } else { Tense::Runs };
    let ago = |at: i64| crate::cmd::wrap::ago(now - at);
    // \[ADR 0181\] A check that reads documentation its scope leaves out never skips there, as
    // the run decides it (C-14).
    if let Some(unread) = crate::cmd::setup::docs::unread(
        &record.command.join(" "),
        &content.scopes,
        scope.as_str(),
        content
            .listing
            .entries
            .iter()
            .map(|entry| entry.path.as_str()),
        content.vcs.root(),
    ) {
        let verb = match tense {
            Tense::Ran => "ran",
            Tense::Runs => "runs",
        };
        let says = format!("{check} {verb}: {}", unread.says());
        return whole_answer(
            global,
            check.as_str(),
            &record.command,
            "run",
            &says,
            &notes,
            None,
        );
    }
    if let Some(pass) = before
        .iter()
        .rev()
        .find(|run| run.key == key && run.verdict == results::Verdict::Pass)
    {
        let says = if ran_now {
            format!(
                "{check} ran though this exact code passed here {}: a lookup that didn't answer in time, --force, or a job that runs it every time runs it all the same",
                ago(pass.at)
            )
        } else {
            format!(
                "{check} skips: this exact code passed here {}",
                ago(pass.at)
            )
        };
        let decision = if ran_now { "run" } else { "skip" };
        return whole_answer(
            global,
            check.as_str(),
            &record.command,
            decision,
            &says,
            &notes,
            None,
        );
    }
    if let Some(run) = newest.filter(|_| ran_now) {
        notes.push(match run.verdict {
            results::Verdict::Pass => {
                format!("it passed here {}, so a run now skips it", ago(run.at))
            }
            _ => format!("it failed here on this code {}", ago(run.at)),
        });
    }
    let standing = check_here::standing(Some(record), None, now);
    if let check_here::Here::NeverPassed { fails, keys, .. } = standing {
        notes.push(format!(
            "it has failed here {fails} times on {keys} versions of the code and never passed here"
        ));
    }
    let Some(last) = before
        .iter()
        .rev()
        .find(|run| run.verdict == results::Verdict::Pass)
    else {
        let says = if ran_now {
            format!("{check} ran: it hadn't passed on this machine in the 30 days before")
        } else {
            format!("{check} runs: it hasn't passed on this machine in the last 30 days")
        };
        return whole_answer(
            global,
            check.as_str(),
            &record.command,
            "run",
            &says,
            &notes,
            None,
        );
    };
    // One `git diff-tree`, of the files in the scope: none when git can't tell, as when the old
    // tree was pruned, and the answer says less.
    let changed = last
        .tree
        .as_deref()
        .zip(content.listing.revision.tree.as_deref())
        .and_then(|(old, new)| check_here::changed(content.vcs.root(), old, new))
        .zip(content.scopes.get(scope.as_str()))
        .map(|(changed, selected)| {
            changed
                .into_iter()
                .filter(|path| content.scopes.contains(selected, path))
                .collect::<Vec<String>>()
        });
    let says = check_here::why_line(
        check.as_str(),
        tense,
        &record.command,
        changed.as_deref(),
        &ago(last.at),
        content.vcs.root(),
    );
    whole_answer(
        global,
        check.as_str(),
        &record.command,
        "run",
        &says,
        &notes,
        changed.as_deref(),
    )
}

/// The key a run of `record`'s check would have on the files on disk now, in `scope`, hex, and
/// the scope.
fn key_now(
    content: &Content,
    check: &hushrun_core::names::CheckName,
    record: &crate::check_here::Record,
    scope: &ScopeName,
) -> Option<(String, ScopeName)> {
    let selected = content.scopes.get(scope.as_str())?;
    let digests = hushrun_vcs::digest_scopes(
        content.vcs.as_ref(),
        &content.listing,
        &content.scopes,
        &[selected],
        false,
    )
    .ok()?;
    let digest = digests.scopes.first()?.digest;
    let external = content.external(scope).ok()?;
    let (key, _) = results::run_key(
        content.policy.as_ref(),
        check,
        &record.command,
        &record.cwd,
        scope,
        &digest,
        &external,
    )
    .ok()?;
    Some((key.hex(), scope.clone()))
}

/// Prints `hushrun why NAME`'s answer, as text or as `hushrun.why/v1` with no unit.
fn whole_answer(
    global: &GlobalOpts,
    check: &str,
    command: &[String],
    decision: &str,
    says: &str,
    notes: &[String],
    changed: Option<&[String]>,
) -> CmdResult {
    match global.format {
        Format::Json => output::print_json(&json!({
            "schema": SCHEMA,
            "check": check,
            "command": command,
            "unit": null,
            "decision": decision,
            "says": says,
            "detail": notes,
            "asFarAsThisMachineKnows": true,
            "changed": changed,
        }))
        .map_err(|e| Failure::new(Exit::Unexpected, e))?,
        _ => {
            let mut text = format!("{says}\n");
            for line in notes {
                let _ = writeln!(text, "  {line}");
            }
            output::print(&text).map_err(|e| Failure::new(Exit::Unexpected, e))?;
        }
    }
    Ok(Exit::Ok)
}

/// `unit`, as given, from the repository's `root`, `/`-separated (C-37).
///
/// A path is read from `here`, as a shell reads it. When nothing is at that path from here and
/// something is at it from the root, it is read from the root: the path `hushrun why` and a run's
/// lines print works from any folder of the repository. A path that names something both ways is
/// the one from here, and so is one that names nothing either way (a test file that is gone). An
/// absolute path, and one that starts with `./` or `../`, is never read from the root.
fn from_root(root: &Path, here: &Path, unit: &str) -> String {
    let given = Path::new(unit);
    let from_here = if given.is_absolute() {
        given.to_path_buf()
    } else {
        here.join(given)
    };
    let says_here = matches!(
        given.components().next(),
        Some(std::path::Component::CurDir | std::path::Component::ParentDir)
    );
    let joined = if given.is_absolute() || says_here || from_here.exists() {
        from_here
    } else {
        let from_the_root = root.join(given);
        if from_the_root.exists() {
            from_the_root
        } else {
            from_here
        }
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let joined = match (std::fs::canonicalize(&joined), joined.parent()) {
        (Ok(real), _) => real,
        // A file that is gone: its directory, as it is, and its name.
        (Err(_), Some(parent)) => std::fs::canonicalize(parent)
            .map(|p| p.join(joined.file_name().unwrap_or_default()))
            .unwrap_or(joined.clone()),
        (Err(_), None) => joined.clone(),
    };
    match joined.strip_prefix(&root) {
        Ok(inside) => {
            let parts: Vec<String> = inside
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            parts.join("/")
        }
        Err(_) => unit.replace('\\', "/"),
    }
}

/// Prints the answer, as text or as `hushrun.why/v1`.
fn answer(
    global: &GlobalOpts,
    check: &str,
    command: &[String],
    unit: &str,
    explained: Option<&why::Explanation>,
    says: &str,
    notes: &[String],
) -> CmdResult {
    let detail: Vec<String> = explained
        .map(|e| e.detail.clone())
        .unwrap_or_default()
        .into_iter()
        .chain(notes.iter().cloned())
        .collect();
    match global.format {
        Format::Json => {
            let path: Vec<serde_json::Value> = explained
                .map(|e| {
                    e.path
                        .iter()
                        .map(|hop| json!({"file": hop.file, "then": hop.then.map(|k| k.word())}))
                        .collect()
                })
                .unwrap_or_default();
            output::print_json(&json!({
                "schema": SCHEMA,
                "check": check,
                "command": command,
                "unit": explained.map_or(unit, |e| e.unit.as_str()),
                "test": explained.and_then(|e| e.test.clone()),
                "decision": explained.map_or("unknown", |e| e.decision.word()),
                "reason": explained.map_or("unknown", |e| e.reason),
                "says": says,
                "detail": detail,
                "asFarAsThisMachineKnows": explained.is_none_or(|e| e.here_only),
                "file": explained.and_then(|e| e.file.clone()),
                "path": path,
            }))
            .map_err(|e| Failure::new(Exit::Unexpected, e))?;
        }
        _ => {
            let mut text = format!("{says}\n");
            for line in &detail {
                let _ = writeln!(text, "  {line}");
            }
            output::print(&text).map_err(|e| Failure::new(Exit::Unexpected, e))?;
        }
    }
    Ok(Exit::Ok)
}
