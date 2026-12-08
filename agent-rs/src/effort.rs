//! Daily usage per reasoning effort (port of `effort.py`). STUB.

use crate::models::EffortUsage;
use std::path::Path;

pub fn collect(_claude_dir: &Path, _since: Option<&str>) -> Vec<EffortUsage> {
    Vec::new()
}

/// `since_from_last_sync`: the local date of the last sync minus one day.
pub fn since_from_last_sync(_last_sync: Option<&str>) -> Option<String> {
    None
}
