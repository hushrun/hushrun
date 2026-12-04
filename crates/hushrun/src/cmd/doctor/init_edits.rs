//! `hushrun doctor`'s `scripts` and `scopes` lines: what `hushrun init` would change that makes a
//! skip cost less, or happen at all. \[ADR 0179\] A wrapped script's `pre` or `post` script, which
//! the package manager runs even when hushrun skips the check. \[ADR 0181\] A repository of one
//! scope whose documentation nothing names, where a change to only the README runs every check.
//! Each asks the function init decides with, so the two can't disagree.

use std::path::Path;

use super::{Level, Report};
use crate::cmd::setup;

/// A `scripts` warning for each wrapped script whose `pre` or `post` script the repository's
/// package manager runs.
pub(super) fn scripts(report: &mut Report, root: &Path) {
    for line in setup::pre_scripts::waiting(root) {
        report.add("scripts", Level::Warning, line);
    }
}

/// The `scopes` line, where init would leave the documentation out of the one scope.
pub(super) fn scopes(report: &mut Report, root: &Path) {
    let Some(left_out) = setup::docs_left_out(root) else {
        return;
    };
    let file = match left_out.iter().find(|file| *file == "README.md") {
        Some(readme) => readme.clone(),
        None => left_out[0]
            .strip_suffix("**")
            .unwrap_or(&left_out[0])
            .to_string(),
    };
    report.add(
        "scopes",
        Level::Ok,
        format!(
            "one scope, every file: a change to only {file} runs every check; hushrun init leaves documentation out"
        ),
    );
}
