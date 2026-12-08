//! `~/.claude/stats-cache.json` (port of `extras.py`). STUB.

use crate::models::StatsExtra;
use std::path::Path;

pub fn read_stats_cache(_claude_dir: &Path) -> Option<StatsExtra> {
    None
}
