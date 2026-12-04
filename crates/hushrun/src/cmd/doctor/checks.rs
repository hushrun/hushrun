//! \[ADR 0175\] `hushrun doctor`'s `checks` lines (C-175): one warning for each of the
//! repository's checks that, as this machine remembers it, has never passed here. How a check
//! stands is `check_here::standing`'s, decided now. Never in CI, where nothing is kept.

use super::{Level, Report};
use crate::check_here;

pub(super) fn check(report: &mut Report, repository: Option<&str>, now: i64) {
    if hushrun_ci::in_ci(&hushrun_ci::Env::from_process()) {
        return;
    }
    let Some(dir) = check_here::directory() else {
        return;
    };
    for record in check_here::all(&dir, repository) {
        let standing = check_here::standing(Some(&record), None, now);
        if let Some(line) = check_here::doctor_line(&record.check, &standing) {
            report.add("checks", Level::Warning, line);
        }
    }
}
