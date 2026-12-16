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

use crate::cli::{GlobalOpts, RepeatsArgs};
use crate::exit::{CmdResult, Failure};

/// `hushrun repeats`.
pub fn run(_global: &GlobalOpts, _args: &RepeatsArgs) -> CmdResult {
    Err(Failure::usage(anyhow::anyhow!(
        "hushrun repeats isn't finished yet"
    )))
}
