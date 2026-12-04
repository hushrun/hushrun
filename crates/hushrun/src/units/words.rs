//! How a run's lines say numbers and times, in the words people read: what the code every adapter
//! shares and the CLI both say. Apart from `cmd/`, so that the shared code reaches none of the
//! CLI's files (CONTRIBUTING.md, "Which tests CI runs again").

/// `1,234,567`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A run's length, rounded for people: `0.4s`, `41s`, `3m 12s`, `1h 4m`.
pub fn took(ms: u64) -> String {
    let s = ms / 1000;
    match ms {
        0..1_000 => format!("{:.1}s", ms as f64 / 1000.0),
        1_000..60_000 => format!("{s}s"),
        60_000..3_600_000 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3_600, s / 60 % 60),
    }
}

/// \[C-180\] A time for the last line's cost of reuse: `0s`, one decimal under 10 s (`1.4s`), else
/// as [`took`] says it.
fn about(ms: u64) -> String {
    match ms {
        0 => "0s".to_string(),
        1..10_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => took(ms),
    }
}

/// \[C-180, ADR 0180\] What a run's last line adds when its reuse cost more than it saved, by a
/// tenth of a second or more: `; reuse saved about 0s and cost about 1.4s`. `saved_ms` is what the
/// test files and tests it reused took when they last ran (the line's own saving), and `cost` what
/// its plan cost beyond the build it made for COMMAND.
pub fn cost_more_than_saved(saved_ms: u64, cost: hushrun_core::units::PlanCost) -> Option<String> {
    let cost_ms = cost.total_ms();
    (cost_ms >= saved_ms.saturating_add(100)).then(|| {
        format!(
            "; reuse saved about {} and cost about {}",
            about(saved_ms),
            about(cost_ms)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushrun_core::units::PlanCost;

    // covers: C-180
    #[test]
    fn the_last_line_says_what_reuse_cost_when_it_cost_more_than_it_saved() {
        let cost = |plan_ms, read_ms| PlanCost { plan_ms, read_ms };
        assert_eq!(
            cost_more_than_saved(0, cost(1_100, 300)).as_deref(),
            Some("; reuse saved about 0s and cost about 1.4s")
        );
        assert_eq!(
            cost_more_than_saved(250, cost(42_000, 0)).as_deref(),
            Some("; reuse saved about 0.2s and cost about 42s")
        );
        // It saved more, or about as much: nothing.
        assert_eq!(cost_more_than_saved(5_000, cost(1_400, 0)), None);
        assert_eq!(cost_more_than_saved(1_350, cost(1_400, 0)), None);
        assert_eq!(cost_more_than_saved(0, cost(60, 30)), None);
    }
}
