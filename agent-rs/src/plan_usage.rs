//! Plan limits from Claude's usage source (port of `plan_usage.py`). STUB.

use crate::models::RateLimit;
use std::path::Path;

/// `collect_rate_limits`: Claude's usage source first (when `plan_usage`),
/// else the last reading the status line logged. None when there is no data.
pub fn collect_rate_limits(_claude_dir: &Path, _plan_usage: bool) -> Option<Vec<RateLimit>> {
    None
}

/// `read_plan_usage(max_age_s)`: the current reading, shared between
/// processes for `max_age_s` seconds.
pub fn read_plan_usage(_max_age_s: f64) -> Option<RateLimit> {
    None
}

/// A percent as Python prints a float (`12.0`, `12.5`).
pub fn fmt_percent(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}
