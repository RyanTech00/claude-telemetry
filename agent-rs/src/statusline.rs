//! The Claude Code status line command (port of `statusline.py`).
//!
//! Claude Code runs the statusLine command with a JSON object on stdin that
//! includes `rate_limits` (5-hour and 7-day usage). It is appended to
//! `~/.claude/statusline.jsonl` (the agent reads it on every sync) and a
//! one-line summary is printed for the status bar. The printed text and the
//! log lines are byte-identical to the Python agent's.

use crate::models::RateLimit;
use crate::plan_usage::py::{self, number, truthy};
use serde_json::{Map, Value};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Keep the log small: trimmed to the newest half when larger.
pub const MAX_BYTES: u64 = 2_000_000;
const TAIL_BYTES: u64 = 256_000;

pub fn log_path(claude_dir: Option<&Path>) -> PathBuf {
    claude_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| crate::config::home_dir().join(".claude"))
        .join("statusline.jsonl")
}

/// `rl.get(key) or {}` as a dict; None where Python raises AttributeError.
fn sub_dict(m: &Map<String, Value>, key: &str) -> Option<Map<String, Value>> {
    py::dict_or_empty(m.get(key))
}

/// `_pct`: `used_percentage` of one window as a float.
fn pct(rl: &Map<String, Value>, key: &str) -> Option<Option<f64>> {
    Some(sub_dict(rl, key)?.get("used_percentage").and_then(number))
}

/// `summary(data)`: "Opus 5.5 · 5h 12% · week 51% · $0.46". None where the
/// Python command would crash (and print nothing).
pub fn summary(data: &Map<String, Value>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(model) = sub_dict(data, "model")?.get("display_name") {
        if truthy(model) {
            parts.push(py::py_str(model));
        }
    }
    let rl = sub_dict(data, "rate_limits")?;
    let (five, week) = (pct(&rl, "five_hour")?, pct(&rl, "seven_day")?);
    if let Some(v) = five {
        parts.push(format!("5h {v:.0}%"));
    }
    if let Some(v) = week {
        parts.push(format!("week {v:.0}%"));
    }
    if let Some(cost) = sub_dict(data, "cost")?
        .get("total_cost_usd")
        .and_then(number)
    {
        parts.push(format!("${cost:.2}"));
    }
    Some(parts.join(" · "))
}

/// `bytes.splitlines(keepends=True)`.
fn split_lines_keep(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        let end = match b[i] {
            b'\n' => i + 1,
            b'\r' if b.get(i + 1) == Some(&b'\n') => i + 2,
            b'\r' => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        out.push(&b[start..end]);
        start = end;
        i = end;
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}

fn trim(path: &Path, max_bytes: u64) {
    let Ok(m) = std::fs::metadata(path) else {
        return;
    };
    if m.len() <= max_bytes {
        return;
    }
    if let Ok(b) = std::fs::read(path) {
        let lines = split_lines_keep(&b);
        let _ = std::fs::write(path, lines[lines.len() / 2..].concat());
    }
}

/// `record(data)`: append `{"ts":<int>,"data":{...}}` (Python's compact,
/// ASCII-only JSON; text mode, so CRLF on Windows).
pub fn record(data: &Value, claude_dir: Option<&Path>) -> std::io::Result<()> {
    record_with(data, claude_dir, MAX_BYTES)
}

fn record_with(data: &Value, claude_dir: Option<&Path>, max_bytes: u64) -> std::io::Result<()> {
    let path = log_path(claude_dir);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut m = Map::new();
    m.insert(
        "ts".into(),
        Value::from(crate::plan_usage::now_s().trunc() as i64),
    );
    m.insert("data".into(), data.clone());
    let mut line = py::dumps(&Value::Object(m), false, true);
    line.push_str(if cfg!(windows) { "\r\n" } else { "\n" });
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?
        .write_all(line.as_bytes())?;
    trim(&path, max_bytes);
    Ok(())
}

/// `_legacy_time`: when a pre-0.4.0 line (no "ts") was written, at the
/// latest: before its windows reset, and not after the file's mtime.
fn legacy_time(rl: &Map<String, Value>, mtime: f64) -> Option<f64> {
    let resets: Vec<f64> = ["five_hour", "seven_day"]
        .iter()
        .filter_map(|k| rl.get(*k)?.as_object()?.get("resets_at").and_then(number))
        .collect();
    let first = resets.into_iter().reduce(f64::min)?;
    Some(first.min(mtime))
}

/// `str.splitlines()`.
fn split_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let breaks = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !breaks {
            continue;
        }
        out.push(&s[start..i]);
        let mut end = i + c.len_utf8();
        if c == '\r' {
            if let Some((j, '\n')) = it.peek().copied() {
                it.next();
                end = j + 1;
            }
        }
        start = end;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `latest_rate_limits`: the newest logged reading with rate limits (empty if
/// none). Reads both the current `{"ts":..,"data":{..}}` lines and the raw
/// Claude Code JSON the pre-0.4.0 PowerShell script wrote.
pub fn latest_rate_limits(claude_dir: Option<&Path>) -> Vec<RateLimit> {
    latest_rate_limits_tail(claude_dir, TAIL_BYTES)
}

fn latest_rate_limits_tail(claude_dir: Option<&Path>, tail_bytes: u64) -> Vec<RateLimit> {
    let path = log_path(claude_dir);
    let Some(chunk) = read_tail(&path, tail_bytes) else {
        return Vec::new();
    };
    let (text, mtime) = chunk;
    for raw in split_lines(&text).into_iter().rev() {
        let raw = raw.trim().trim_start_matches('\u{feff}');
        if raw.is_empty() {
            continue;
        }
        let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let data = match obj.get("data") {
            Some(Value::Object(d)) => d,
            _ => &obj,
        };
        let Some(Value::Object(rl)) = data.get("rate_limits") else {
            continue;
        };
        let five = pct(rl, "five_hour").flatten();
        let week = pct(rl, "seven_day").flatten();
        if five.is_none() && week.is_none() {
            continue;
        }
        let ts = match obj.get("ts").and_then(number) {
            Some(t) => Some(t),
            None => legacy_time(rl, mtime),
        };
        let Some(ts) = ts else { continue };
        let Some(when) = py::from_timestamp_utc(ts) else {
            continue;
        };
        let cost = py::dict_or_empty(data.get("cost")).unwrap_or_default();
        let duration = match cost.get("total_duration_ms") {
            Some(v) => number(v).map(|ms| (ms / 1000.0).trunc() as i64),
            None => None,
        };
        return vec![RateLimit {
            timestamp: when.isoformat(),
            window_5h_percent: five,
            window_1w_percent: week,
            session_cost_usd: cost.get("total_cost_usd").and_then(Value::as_f64),
            session_duration_seconds: duration,
            ..RateLimit::default()
        }];
    }
    Vec::new()
}

/// The last `tail_bytes` of the file from a line start, decoded as
/// `utf-8-sig` with replacement, and the file's mtime.
fn read_tail(path: &Path, tail_bytes: u64) -> Option<(String, f64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let mut f = std::fs::File::open(path).ok()?;
    let size = meta.len();
    let mut buf = Vec::new();
    if size > tail_bytes {
        f.seek(SeekFrom::Start(size - tail_bytes)).ok()?;
        f.read_to_end(&mut buf).ok()?;
        // Skip the partial first line.
        let cut = buf
            .iter()
            .position(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(buf.len());
        buf.drain(..cut);
    } else {
        f.read_to_end(&mut buf).ok()?;
    }
    let body = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
    Some((String::from_utf8_lossy(body).into_owned(), mtime))
}

/// What the command prints for this stdin, or None when the Python command
/// would print nothing. Records the input as a side effect, like `main()`.
fn run(input: &[u8], claude_dir: Option<&Path>) -> (Option<String>, i32) {
    let input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
    let Ok(text) = std::str::from_utf8(input) else {
        return (None, 0);
    };
    let text = if text.is_empty() { "{}" } else { text };
    let Ok(Value::Object(data)) = serde_json::from_str::<Value>(text) else {
        return (None, 0);
    };
    let _ = record(&Value::Object(data.clone()), claude_dir);
    match summary(&data) {
        Some(s) if s.is_empty() => (None, 0),
        Some(s) => (Some(s), 0),
        None => (None, 1),
    }
}

/// `cc-telemetry statusline`: read Claude Code's JSON on stdin, log it and
/// print the summary (no newline).
pub fn cmd_statusline(_args: &[String]) -> i32 {
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return 0;
    }
    let (text, code) = run(&input, None);
    if let Some(text) = text {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }
    if code != 0 {
        eprintln!("statusline: unexpected input shape");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-telemetry-test-{}", crate::util::uuid4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample() -> Value {
        json!({
            "model": {"display_name": "Opus 5.5"},
            "rate_limits": {"five_hour": {"used_percentage": 12.4}, "seven_day": {"used_percentage": 51}},
            "cost": {"total_cost_usd": 0.4567},
        })
    }

    #[test]
    fn test_summary() {
        assert_eq!(
            summary(sample().as_object().unwrap()).unwrap(),
            "Opus 5.5 · 5h 12% · week 51% · $0.46"
        );
        assert_eq!(summary(&Map::new()).unwrap(), "");
    }

    #[test]
    fn test_record_then_read() {
        let d = temp_dir();
        record(&sample(), Some(&d)).unwrap();
        let rows = latest_rate_limits(Some(&d));
        assert_eq!(rows[0].window_5h_percent, Some(12.4));
        assert_eq!(rows[0].window_1w_percent, Some(51.0));
        assert!(rows[0].timestamp.ends_with("+00:00"));
        assert_eq!(rows[0].session_cost_usd, Some(0.4567));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn test_main_prints_summary_and_records() {
        let d = temp_dir();
        let claude = d.join(".claude");
        let input = serde_json::to_vec(&sample()).unwrap();
        let (out, code) = run(&input, Some(&claude));
        assert_eq!(code, 0);
        assert_eq!(out.as_deref(), Some("Opus 5.5 · 5h 12% · week 51% · $0.46"));
        let text = std::fs::read_to_string(claude.join("statusline.jsonl")).unwrap();
        assert!(text.starts_with("{\"ts\":"));
        assert!(text.contains(",\"data\":{\"model\":{\"display_name\":\"Opus 5.5\"},"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn test_main_ignores_bad_input() {
        let d = temp_dir();
        assert_eq!(run(b"not json", Some(&d)), (None, 0));
        assert_eq!(run(b"[1]", Some(&d)), (None, 0));
        assert!(!log_path(Some(&d)).exists(), "nothing recorded");
        // Empty input is `{}`: recorded, nothing printed.
        assert_eq!(run(b"", Some(&d)), (None, 0));
        assert!(log_path(Some(&d)).exists());
        // Python crashes on these shapes (AttributeError): no output, exit 1.
        assert_eq!(run(br#"{"model":"x"}"#, Some(&d)), (None, 1));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn test_log_is_trimmed() {
        let d = temp_dir();
        for _ in 0..60 {
            record_with(&sample(), Some(&d), 2000).unwrap();
        }
        assert!(std::fs::metadata(log_path(Some(&d))).unwrap().len() <= 2000 + 200);
        assert!(!latest_rate_limits(Some(&d)).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_legacy_lines_and_skips_undatable_ones() {
        let d = temp_dir();
        let p = log_path(Some(&d));
        let legacy = json!({"rate_limits": {"five_hour": {"used_percentage": 7, "resets_at": 1796000000},
                                            "seven_day": {"used_percentage": 9.5}},
                            "cost": {"total_cost_usd": 1.25, "total_duration_ms": 61999}});
        let undated = json!({"rate_limits": {"five_hour": {"used_percentage": 99}}});
        std::fs::write(&p, format!("\u{feff}{legacy}\r\n{undated}\nnot json\n")).unwrap();
        let rows = latest_rate_limits(Some(&d));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].window_5h_percent, Some(7.0));
        assert_eq!(rows[0].window_1w_percent, Some(9.5));
        assert_eq!(rows[0].session_duration_seconds, Some(61));
        assert_eq!(rows[0].timestamp, "2026-11-30T00:53:20+00:00");
        assert_eq!(rows[0].source, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn python_formats() {
        let m = json!({"rate_limits": {"five_hour": {"used_percentage": 12.5}, "seven_day": {"used_percentage": true}},
                       "cost": {"total_cost_usd": 2.675}, "model": {"display_name": 5.0}});
        assert_eq!(
            summary(m.as_object().unwrap()).unwrap(),
            "5.0 · 5h 12% · week 1% · $2.67"
        );
    }

    #[test]
    fn splits_like_python() {
        assert_eq!(
            split_lines("a\r\nb\rc\u{2028}d\n"),
            vec!["a", "b", "c", "d"]
        );
        assert_eq!(
            split_lines_keep(b"a\r\nb\rc\nd"),
            vec![&b"a\r\n"[..], b"b\r", b"c\n", b"d"]
        );
    }
}
