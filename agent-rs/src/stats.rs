//! `~/.claude/stats-cache.json` (port of `read_stats_cache` in `extras.py`).
//!
//! Claude Code keeps totals there that the transcripts do not give back
//! (sessions, messages, the longest session, activity by hour and by day,
//! tokens per model and day). Values are passed on as they are.

use crate::models::StatsExtra;
use serde_json::{Map, Value};
use std::path::Path;

/// The stats cache in `claude_dir` (read as UTF-8), or None when there is
/// none. A file the Python agent could not read (not UTF-8 JSON, not an
/// object, a truthy `longestSession` that is not an object) is also None:
/// Python raised there and the sync skipped the step.
///
/// The longest session is `longestSession.{messageCount,duration}` in current
/// Claude Code files and the flat `longestSessionMessages` /
/// `longestSessionDurationMs` in older ones (Python 0.4.1:
/// `longest.get("messageCount", data.get("longestSessionMessages"))`).
pub fn read_stats_cache(claude_dir: &Path) -> Option<StatsExtra> {
    let bytes = std::fs::read(claude_dir.join("stats-cache.json")).ok()?;
    let data = match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) => map,
        _ => return None,
    };
    // `data.get(key)`: absent and null both read as None.
    let get = |k: &str| data.get(k).filter(|v| !v.is_null()).cloned();
    // `data.get("longestSession") or {}`.
    let empty = Map::new();
    let longest = match data.get("longestSession") {
        Some(Value::Object(m)) => m,
        Some(v) if truthy(v) => return None,
        _ => &empty,
    };
    // `longest.get(key, fallback)`: a member that is there wins, even null.
    let nested = |k: &str, flat: &str| match longest.get(k) {
        Some(v) => (!v.is_null()).then(|| v.clone()),
        None => get(flat),
    };
    Some(StatsExtra {
        total_sessions: get("totalSessions"),
        total_messages: get("totalMessages"),
        longest_session_messages: nested("messageCount", "longestSessionMessages"),
        longest_session_duration_ms: nested("duration", "longestSessionDurationMs"),
        first_session_date: get("firstSessionDate"),
        hour_counts: get("hourCounts"),
        daily_activity: get("dailyActivity"),
        model_usage: get("dailyModelTokens"),
    })
}

/// Python truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    //! The cases of `TestReadStatsCache` in `agent/tests/test_extras.py`.
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    #[test]
    fn reads_stats_cache() {
        let r = read_stats_cache(&fixtures()).unwrap();
        assert_eq!(r.total_sessions, Some(json!(42)));
        assert_eq!(r.total_messages, Some(json!(1500)));
        assert_eq!(r.longest_session_messages, Some(json!(350)));
        assert_eq!(r.longest_session_duration_ms, Some(json!(7_200_000)));
        assert_eq!(r.first_session_date, Some(json!("2026-01-01T00:00:00Z")));
    }

    #[test]
    fn reads_hour_counts() {
        let r = read_stats_cache(&fixtures()).unwrap();
        assert_eq!(r.hour_counts.unwrap()["14"], json!(80));
    }

    #[test]
    fn reads_daily_activity() {
        let r = read_stats_cache(&fixtures()).unwrap();
        let days = r.daily_activity.unwrap();
        assert_eq!(days.as_array().unwrap().len(), 2);
        assert_eq!(days[0]["messageCount"], json!(200));
    }

    #[test]
    fn reads_model_usage() {
        let r = read_stats_cache(&fixtures()).unwrap();
        assert_eq!(r.model_usage.unwrap().as_array().unwrap().len(), 1);
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("cc-telemetry-stats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn returns_none_for_missing_dir() {
        let d = tmp("nodir");
        assert_eq!(read_stats_cache(&d.join("nonexistent")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn returns_none_for_missing_file() {
        let d = tmp("nofile");
        assert_eq!(read_stats_cache(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_and_null_fields_are_none() {
        let d = tmp("partial");
        std::fs::write(
            d.join("stats-cache.json"),
            r#"{"totalSessions": null, "hourCounts": {"1": 2}}"#,
        )
        .unwrap();
        let r = read_stats_cache(&d).unwrap();
        assert_eq!(r.total_sessions, None);
        assert_eq!(r.total_messages, None);
        assert_eq!(r.hour_counts, Some(json!({"1": 2})));
        std::fs::write(d.join("stats-cache.json"), "[1, 2]").unwrap();
        assert_eq!(read_stats_cache(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn longest(name: &str, text: &str) -> Option<(Option<Value>, Option<Value>)> {
        let d = tmp(name);
        std::fs::write(d.join("stats-cache.json"), text).unwrap();
        let r = read_stats_cache(&d);
        let _ = std::fs::remove_dir_all(&d);
        r.map(|r| (r.longest_session_messages, r.longest_session_duration_ms))
    }

    #[test]
    fn longest_session_object_shape() {
        let r = longest(
            "nested",
            r#"{"longestSession": {"sessionId": "s", "messageCount": 812, "duration": 9000000}}"#,
        );
        assert_eq!(r, Some((Some(json!(812)), Some(json!(9_000_000)))));
    }

    #[test]
    fn longest_session_flat_shape() {
        let r = longest(
            "flat",
            r#"{"longestSessionMessages": 350, "longestSessionDurationMs": 7200000}"#,
        );
        assert_eq!(r, Some((Some(json!(350)), Some(json!(7_200_000)))));
    }

    #[test]
    fn longest_session_object_wins_member_by_member() {
        // Both shapes: a member of the object wins, a missing one falls back.
        let r = longest(
            "both",
            r#"{"longestSession": {"messageCount": 812},
                "longestSessionMessages": 350, "longestSessionDurationMs": 7200000}"#,
        );
        assert_eq!(r, Some((Some(json!(812)), Some(json!(7_200_000)))));
        // A member that is there wins even when null (`dict.get(k, default)`).
        let r = longest(
            "nullmember",
            r#"{"longestSession": {"duration": null}, "longestSessionDurationMs": 5}"#,
        );
        assert_eq!(r, Some((None, None)));
        // A null or empty longestSession means the flat fields.
        let r = longest(
            "nullobject",
            r#"{"longestSession": null, "longestSessionMessages": 3}"#,
        );
        assert_eq!(r, Some((Some(json!(3)), None)));
        // Python raised on a longestSession that is not an object.
        assert_eq!(longest("list", r#"{"longestSession": [1]}"#), None);
    }

    #[test]
    fn reads_utf8_text() {
        let r = longest(
            "utf8",
            "{\"note\": \"caf\u{e9} \u{1f600}\", \"longestSessionMessages\": 1}",
        );
        assert_eq!(r, Some((Some(json!(1)), None)));
    }
}
