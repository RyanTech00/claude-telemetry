//! Records the agent sends besides the collector's (see `report.rs` for
//! daily usage, sessions and blocks). Field names are the Supabase columns.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One row of `rate_limits` (plan limits).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RateLimit {
    pub timestamp: String,
    pub window_5h_percent: Option<f64>,
    pub window_1w_percent: Option<f64>,
    pub session_cost_usd: Option<f64>,
    pub session_duration_seconds: Option<i64>,
    /// "claude" from Claude's usage source; None from the status line log.
    pub source: Option<String>,
    pub five_hour_resets_at: Option<String>,
    pub seven_day_resets_at: Option<String>,
    pub details: Option<Value>,
}

/// One row of `effort_usage`: a day's tokens per (project, model, effort).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EffortUsage {
    pub date: String,
    pub project: String,
    pub model: String,
    pub effort: String,
    pub messages: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
}

/// `stats_extra`, from `~/.claude/stats-cache.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsExtra {
    pub total_sessions: Option<Value>,
    pub total_messages: Option<Value>,
    pub longest_session_messages: Option<Value>,
    pub longest_session_duration_ms: Option<Value>,
    pub first_session_date: Option<Value>,
    pub hour_counts: Option<Value>,
    pub daily_activity: Option<Value>,
    pub model_usage: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncResult {
    pub source: String,
    pub records_upserted: usize,
    pub errors: Vec<String>,
    pub duration_ms: u64,
}
