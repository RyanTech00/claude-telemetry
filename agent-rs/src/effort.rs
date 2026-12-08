//! Daily usage per reasoning effort (port of `effort.py`).
//!
//! ccusage does not report the reasoning effort of a response, but Claude Code
//! records it on every assistant line (`"effort": "low" | "medium" | "high" |
//! "xhigh" | "max"`, or `perTurnEffort`). This reads the transcripts the way
//! the Python agent does, so the `effort_usage` rows stay the same:
//!
//! - files: `projects/**/*.jsonl` in Python's `Path.glob` order (3.13: a
//!   directory's files, then each subdirectory's files as it is met, then the
//!   subdirectories last-met first), case-insensitive on Windows, symlinked
//!   folders not followed;
//! - lines: text with universal newlines, invalid UTF-8 replaced, a line counts
//!   when it contains `"usage"`, parses, is `type: "assistant"`, has a non-empty
//!   usage and a model not starting with `<`;
//! - one record per `message.id` (else `uuid`) over all files: the last line seen
//!   wins (streamed content blocks repeat the id with growing usage);
//! - `since` (`YYYY-MM-DD`): files last modified before local midnight of that
//!   day are skipped, then days before it.
//!
//! Unlike the Python agent on Windows without long path support, files whose
//! path is longer than 260 characters are read too.

use crate::models::EffortUsage;
use crate::project::project_name;
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone};
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const UNKNOWN_EFFORT: &str = "unknown";

// ---------------------------------------------------------------------------
// Python's datetime.fromisoformat (3.11+), for the forms Claude Code writes
// and a few more.

enum PyDateTime {
    Naive(NaiveDateTime),
    Aware(DateTime<FixedOffset>),
}

fn digits(s: &str) -> Option<u32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `_parse_hh_mm_ss_ff`: `HH[:MM[:SS[.f+]]]` or `HH[MM[SS[.f+]]]` -> (h, m, s, µs).
fn hh_mm_ss_ff(s: &str) -> Option<(u32, u32, u32, u32)> {
    let b = s.as_bytes();
    let mut pos = 0;
    let mut comps = [0u32; 3];
    let mut has_sep = false;
    for (comp, slot) in comps.iter_mut().enumerate() {
        *slot = digits(s.get(pos..pos + 2)?)?;
        pos += 2;
        let next = b.get(pos).copied();
        if comp == 0 {
            has_sep = next == Some(b':');
        }
        let Some(next) = next else { break };
        if comp >= 2 {
            break;
        }
        if has_sep && next != b':' {
            return None;
        }
        pos += usize::from(has_sep);
    }
    let mut micros = 0;
    if pos < b.len() {
        if !matches!(b[pos], b'.' | b',') {
            return None;
        }
        let rest = &s[pos + 1..];
        let take = rest.len().min(6);
        micros = digits(&rest[..take])? * 10u32.pow((6 - take) as u32);
        if !rest[take..].bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    Some((comps[0], comps[1], comps[2], micros))
}

fn py_fromisoformat(s: &str) -> Option<PyDateTime> {
    if !s.is_ascii() || s.len() < 8 {
        return None;
    }
    let (date, rest) = if s.as_bytes().get(4) == Some(&b'-') {
        (
            NaiveDate::from_ymd_opt(
                digits(&s[0..4])? as i32,
                digits(s.get(5..7)?)?,
                digits(
                    s.get(8..10)
                        .filter(|_| s.as_bytes().get(7) == Some(&b'-'))?,
                )?,
            )?,
            s.get(10..).unwrap_or(""),
        )
    } else {
        (
            NaiveDate::from_ymd_opt(
                digits(&s[0..4])? as i32,
                digits(&s[4..6])?,
                digits(&s[6..8])?,
            )?,
            &s[8..],
        )
    };
    if rest.is_empty() {
        return Some(PyDateTime::Naive(date.and_hms_opt(0, 0, 0)?));
    }
    // Any single separator character, then the time.
    let time = rest.get(1..).filter(|t| t.len() >= 2)?;
    // `_parse_isoformat_time`: the zone starts at the first '-', else '+', else 'Z'.
    let tz_at = time
        .find('-')
        .or_else(|| time.find('+'))
        .or_else(|| time.find('Z'));
    let (clock, tz) = match tz_at {
        Some(i) => (&time[..i], Some(&time[i..])),
        None => (time, None),
    };
    let (h, m, sec, us) = hh_mm_ss_ff(clock)?;
    let naive = date.and_hms_micro_opt(h, m, sec, us)?;
    let Some(tz) = tz else {
        return Some(PyDateTime::Naive(naive));
    };
    if tz == "Z" {
        let utc = FixedOffset::east_opt(0)?;
        return Some(PyDateTime::Aware(utc.from_local_datetime(&naive).single()?));
    }
    let sign = if tz.starts_with('-') { -1 } else { 1 };
    let body = &tz[1..];
    if matches!(body.len(), 0 | 1 | 3) {
        return None;
    }
    let (th, tm, ts, tus) = hh_mm_ss_ff(body)?;
    if th >= 24 || tm >= 60 || ts >= 60 || tus != 0 {
        return None;
    }
    let offset = FixedOffset::east_opt(sign * (th * 3600 + tm * 60 + ts) as i32)?;
    Some(PyDateTime::Aware(
        offset.from_local_datetime(&naive).single()?,
    ))
}

/// `_local_date`: an ISO-8601 timestamp as a local `YYYY-MM-DD` date.
fn local_date(timestamp: &str) -> Option<String> {
    let d = match py_fromisoformat(&timestamp.replace('Z', "+00:00"))? {
        PyDateTime::Naive(n) => n.date(),
        PyDateTime::Aware(a) => a.with_timezone(&Local).date_naive(),
    };
    Some(d.format("%Y-%m-%d").to_string())
}

/// `datetime.fromisoformat(since).timestamp()`, naive meaning local time.
fn since_timestamp(since: &str) -> Option<f64> {
    let ms = match py_fromisoformat(since)? {
        PyDateTime::Naive(n) => Local.from_local_datetime(&n).earliest()?.timestamp_millis(),
        PyDateTime::Aware(a) => a.timestamp_millis(),
    };
    Some(ms as f64 / 1000.0)
}

/// `since_from_last_sync`: the local date of the last sync minus one day.
/// `last_sync[:10]` would be the UTC date, which behind UTC can already be the
/// next local day, so the rest of the local day would be skipped.
pub fn since_from_last_sync(last_sync: Option<&str>) -> Option<String> {
    let local = local_date(last_sync.filter(|s| !s.is_empty())?)?;
    let d = NaiveDate::parse_from_str(&local, "%Y-%m-%d").ok()?;
    Some((d - Duration::days(1)).format("%Y-%m-%d").to_string())
}

// ---------------------------------------------------------------------------
// Files

fn matches_jsonl(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    if cfg!(windows) {
        name.to_lowercase().ends_with(".jsonl")
    } else {
        name.ends_with(".jsonl")
    }
}

fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().collect())
        .unwrap_or_default()
}

fn is_dir_no_follow(e: &std::fs::DirEntry) -> bool {
    e.file_type().is_ok_and(|t| t.is_dir())
}

fn wildcard(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in entries(dir) {
        if matches_jsonl(&e.file_name()) {
            out.push(e.path());
        }
    }
}

/// `Path(root).glob("**/*.jsonl")` order in Python 3.13.
pub fn glob_jsonl(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    wildcard(root, &mut out);
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in entries(&dir) {
            if is_dir_no_follow(&e) {
                let p = e.path();
                wildcard(&p, &mut out);
                stack.push(p);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Lines

#[derive(Deserialize)]
struct Line {
    #[serde(default, rename = "type")]
    kind: Option<Value>,
    #[serde(default)]
    timestamp: Option<Value>,
    #[serde(default)]
    message: Option<Message>,
    #[serde(default)]
    uuid: Option<Value>,
    #[serde(default)]
    effort: Option<Value>,
    #[serde(default, rename = "perTurnEffort")]
    per_turn_effort: Option<Value>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    model: Option<Value>,
    #[serde(default)]
    usage: Option<Value>,
}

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

/// Python's `str()` for the JSON values an effort field can hold.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

/// A dict key: strings as themselves, anything else by its JSON text.
fn key_of(v: &Value) -> String {
    match v {
        Value::String(s) => format!("s{s}"),
        other => format!("v{other}"),
    }
}

/// One message: (date, project, model, effort, input, output, cache writes, cache reads).
type Record = (String, String, String, String, u64, u64, u64, u64);

fn tokens(usage: &serde_json::Map<String, Value>, field: &str) -> u64 {
    usage.get(field).and_then(Value::as_u64).unwrap_or(0)
}

fn record(text: &str, project: &str, since: Option<&str>) -> Option<(String, Record)> {
    if !text.contains("\"usage\"") {
        return None;
    }
    let line: Line = serde_json::from_str(text).ok()?;
    if line.kind.as_ref().and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let msg = line.message?;
    let usage = match msg.usage {
        Some(Value::Object(u)) if !u.is_empty() => u,
        _ => return None,
    };
    let model = match msg.model {
        Some(Value::String(m)) if !m.is_empty() && !m.starts_with('<') => m,
        _ => return None,
    };
    let date = local_date(line.timestamp.as_ref()?.as_str()?)?;
    if since.is_some_and(|s| !s.is_empty() && date.as_str() < s) {
        return None;
    }
    let key = [msg.id.as_ref(), line.uuid.as_ref()]
        .into_iter()
        .flatten()
        .find(|v| truthy(v))?;
    let effort = [line.effort.as_ref(), line.per_turn_effort.as_ref()]
        .into_iter()
        .flatten()
        .find(|v| truthy(v))
        .map_or_else(|| UNKNOWN_EFFORT.to_string(), py_str);
    Some((
        key_of(key),
        (
            date,
            project.to_string(),
            model,
            effort,
            tokens(&usage, "input_tokens"),
            tokens(&usage, "output_tokens"),
            tokens(&usage, "cache_creation_input_tokens"),
            tokens(&usage, "cache_read_input_tokens"),
        ),
    ))
}

/// Universal newlines: `\n`, `\r\n` and a lone `\r` end a line.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .flat_map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            l.split('\r')
        })
        .filter(|l| !l.is_empty())
}

fn read_file(path: &Path, project: &str, since: Option<&str>) -> Vec<(String, Record)> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    lines(&text)
        .filter_map(|l| record(l, project, since))
        .collect()
}

fn mtime_secs(path: &Path) -> Option<f64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    let d = m.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(d.as_secs_f64())
}

/// `collect_effort_usage`: daily usage per (project, model, effort), sorted.
/// `since` is an optional `YYYY-MM-DD`; earlier days are skipped.
pub fn collect(claude_dir: &Path, since: Option<&str>) -> Vec<EffortUsage> {
    let projects = claude_dir.join("projects");
    if !projects.is_dir() {
        return Vec::new();
    }
    let since = since.filter(|s| !s.is_empty());
    let since_ts = since.and_then(since_timestamp);
    let files: Vec<(PathBuf, String)> = glob_jsonl(&projects)
        .into_iter()
        .filter(|p| match since_ts {
            Some(t) => mtime_secs(p).is_some_and(|m| m >= t),
            None => true,
        })
        .map(|p| {
            let rel: Vec<_> = p
                .strip_prefix(&projects)
                .map(|r| r.components().collect())
                .unwrap_or_default();
            let project = if rel.len() > 1 {
                project_name(&rel[0].as_os_str().to_string_lossy())
            } else {
                "unknown".to_string()
            };
            (p, project)
        })
        .collect();
    let per_file: Vec<Vec<(String, Record)>> = files
        .par_iter()
        .map(|(p, project)| read_file(p, project, since))
        .collect();

    let mut messages: HashMap<String, Record> = HashMap::new();
    for (k, rec) in per_file.into_iter().flatten() {
        messages.insert(k, rec);
    }
    let mut buckets: BTreeMap<(String, String, String, String), EffortUsage> = BTreeMap::new();
    for (date, project, model, effort, inp, out, cc, cr) in messages.into_values() {
        let b = buckets
            .entry((date.clone(), project.clone(), model.clone(), effort.clone()))
            .or_insert_with(|| EffortUsage {
                date,
                project,
                model,
                effort,
                ..Default::default()
            });
        b.messages += 1;
        b.input_tokens += inp;
        b.output_tokens += out;
        b.cache_creation_tokens += cc;
        b.cache_read_tokens += cr;
        b.total_tokens += inp + out + cc + cr;
    }
    buckets.into_values().collect()
}

#[cfg(test)]
mod tests {
    //! The cases of `agent/tests/test_effort.py`.
    use super::*;
    use serde_json::json;

    /// Midday UTC so the local date matches on any test machine timezone.
    const TS: &str = "2026-04-01T12:00:00.000Z";

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(name: &str) -> Dir {
        let d =
            std::env::temp_dir().join(format!("cc-telemetry-effort-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    #[allow(clippy::too_many_arguments)]
    fn assistant(
        id: &str,
        model: &str,
        effort: Option<&str>,
        ts: &str,
        inp: u64,
        out: u64,
        cc: u64,
        cr: u64,
    ) -> Value {
        let mut e = json!({
            "type": "assistant",
            "timestamp": ts,
            "message": {"id": id, "model": model, "usage": {
                "input_tokens": inp, "output_tokens": out,
                "cache_creation_input_tokens": cc, "cache_read_input_tokens": cr}},
        });
        if let Some(effort) = effort {
            e["effort"] = json!(effort);
        }
        e
    }

    fn a(id: &str, model: &str, effort: Option<&str>) -> Value {
        assistant(id, model, effort, TS, 10, 5, 0, 0)
    }

    fn write(path: &Path, entries: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: Vec<String> = entries.iter().map(Value::to_string).collect();
        std::fs::write(path, text.join("\n") + "\n").unwrap();
    }

    const PROJECT: &str = "C--Users-TestUser-Documents-my-app";

    fn claude_dir(name: &str, entries: &[Value]) -> Dir {
        let d = tmp(name);
        write(
            &d.0.join("projects").join(PROJECT).join("session-1.jsonl"),
            entries,
        );
        d
    }

    #[test]
    fn groups_by_model_and_effort() {
        let d = claude_dir(
            "groups",
            &[
                assistant("m1", "claude-opus-4-6", Some("high"), TS, 100, 50, 0, 0),
                assistant("m2", "claude-opus-4-6", Some("high"), TS, 10, 5, 0, 1000),
                assistant("m3", "claude-opus-4-6", Some("low"), TS, 1, 1, 0, 0),
                assistant("m4", "claude-sonnet-4-6", Some("high"), TS, 2, 2, 0, 0),
            ],
        );
        let records = collect(&d.0, None);
        assert_eq!(records.len(), 3);
        let high = records
            .iter()
            .find(|r| r.model == "claude-opus-4-6" && r.effort == "high")
            .unwrap();
        assert_eq!(high.messages, 2);
        assert_eq!(high.input_tokens, 110);
        assert_eq!(high.output_tokens, 55);
        assert_eq!(high.cache_read_tokens, 1000);
        assert_eq!(high.total_tokens, 110 + 55 + 1000);
        assert_eq!(high.date, "2026-04-01");
        assert_eq!(high.project, "my-app");
    }

    #[test]
    fn streamed_message_counted_once() {
        let d = claude_dir(
            "streamed",
            &[
                assistant("m1", "claude-opus-4-6", Some("max"), TS, 10, 3, 0, 0),
                assistant("m1", "claude-opus-4-6", Some("max"), TS, 10, 40, 0, 0),
            ],
        );
        let r = collect(&d.0, None);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].messages, 1);
        assert_eq!(r[0].output_tokens, 40); // last line wins (final usage)
    }

    #[test]
    fn missing_effort_is_unknown() {
        let d = claude_dir("unknown", &[a("m1", "claude-opus-4-6", None)]);
        let r = collect(&d.0, None);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].effort, "unknown");
    }

    #[test]
    fn per_turn_effort_fallback() {
        let mut e = a("m1", "claude-opus-4-6", None);
        e["perTurnEffort"] = json!("xhigh");
        let d = claude_dir("perturn", &[e]);
        let r = collect(&d.0, None);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].effort, "xhigh");
    }

    #[test]
    fn skips_non_assistant_and_synthetic() {
        let d = claude_dir(
            "synthetic",
            &[
                json!({"type": "user", "timestamp": TS, "message": {"role": "user", "usage": {}}}),
                a("m1", "<synthetic>", Some("high")),
                a("m2", "claude-opus-4-6", Some("high")),
            ],
        );
        let models: Vec<_> = collect(&d.0, None).into_iter().map(|r| r.model).collect();
        assert_eq!(models, ["claude-opus-4-6"]);
    }

    #[test]
    fn ignores_malformed_lines() {
        let d = tmp("malformed");
        let path = d.0.join("projects").join("proj").join("s.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let good = a("m1", "claude-opus-4-6", Some("high")).to_string();
        std::fs::write(&path, format!("{{\"usage\": broken\n{good}\n")).unwrap();
        assert_eq!(collect(&d.0, None).len(), 1);
    }

    #[test]
    fn since_filters_older_days() {
        let d = claude_dir(
            "since",
            &[
                assistant(
                    "m1",
                    "claude-opus-4-6",
                    Some("high"),
                    "2026-03-01T12:00:00.000Z",
                    10,
                    5,
                    0,
                    0,
                ),
                a("m2", "claude-opus-4-6", Some("high")),
            ],
        );
        let dates: Vec<_> = collect(&d.0, Some("2026-03-15"))
            .into_iter()
            .map(|r| r.date)
            .collect();
        assert_eq!(dates, ["2026-04-01"]);
    }

    #[test]
    fn since_skips_untouched_files() {
        let d = claude_dir("untouched", &[a("m1", "claude-opus-4-6", Some("high"))]);
        let f = d.0.join("projects").join(PROJECT).join("session-1.jsonl");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86400);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(collect(&d.0, Some("2099-01-01")).is_empty());
        // Without the cutoff the file is read.
        assert_eq!(collect(&d.0, None).len(), 1);
    }

    #[test]
    fn dedupes_across_files() {
        let d = tmp("acrossfiles");
        let entry = a("m1", "claude-opus-4-6", Some("high"));
        write(
            &d.0.join("projects/proj/a.jsonl"),
            std::slice::from_ref(&entry),
        );
        write(&d.0.join("projects/proj/b.jsonl"), &[entry]);
        let r = collect(&d.0, None);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].messages, 1);
    }

    #[test]
    fn missing_projects_dir() {
        let d = tmp("missing");
        assert!(collect(&d.0.join("nope"), None).is_empty());
    }

    #[test]
    fn last_copy_in_glob_order_wins() {
        // Python's glob lists a folder's files before descending, and the
        // subfolders last-met first; the last copy of a message id wins.
        let d = tmp("order");
        let p = d.0.join("projects");
        let line = |out| assistant("m1", "claude-opus-4-6", Some("high"), TS, 1, out, 0, 0);
        write(&p.join("C--Users-TestUser-Documents-a/s.jsonl"), &[line(1)]);
        write(
            &p.join("C--Users-TestUser-Documents-a/s/subagents/x.jsonl"),
            &[line(2)],
        );
        write(&p.join("C--Users-TestUser-Documents-b/s.jsonl"), &[line(3)]);
        let order: Vec<String> = glob_jsonl(&p)
            .iter()
            .map(|f| {
                f.strip_prefix(&p)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        // Folders come in directory order, as with os.scandir: by name on
        // NTFS and APFS, unsorted on ext4.
        let top: Vec<String> = entries(&p)
            .iter()
            .map(|e| format!("{}/s.jsonl", e.file_name().to_string_lossy()))
            .collect();
        assert_eq!(
            order,
            [
                top[0].as_str(),
                top[1].as_str(),
                "C--Users-TestUser-Documents-a/s/subagents/x.jsonl",
            ]
        );
        #[cfg(windows)]
        assert_eq!(top[0], "C--Users-TestUser-Documents-a/s.jsonl");
        let r = collect(&d.0, None);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].project.as_str(), r[0].output_tokens), ("a", 2));
    }

    #[test]
    fn since_from_last_sync_none() {
        assert_eq!(since_from_last_sync(None), None);
        assert_eq!(since_from_last_sync(Some("garbage")), None);
    }

    #[test]
    fn since_from_last_sync_matches_local_conversion() {
        for ts in [
            "2026-12-04T02:00:00+00:00",
            "2026-12-04T23:30:00Z",
            "2026-06-30T12:00:00+00:00",
        ] {
            let utc = DateTime::parse_from_rfc3339(ts).unwrap();
            let local = utc.with_timezone(&Local).date_naive();
            let want = (local - Duration::days(1)).format("%Y-%m-%d").to_string();
            assert_eq!(
                since_from_last_sync(Some(ts)).as_deref(),
                Some(want.as_str())
            );
        }
    }

    #[test]
    fn since_from_last_sync_exact_dates() {
        // Midday UTC is the same local date in every timezone from -11 to +11.
        let cases = [
            ("2026-12-04T12:00:00Z", "2026-12-03"),
            ("2026-12-04T12:00:00.000Z", "2026-12-03"),
            ("2026-12-04T12:00:00+00:00", "2026-12-03"),
            ("2026-03-01T12:00:00Z", "2026-02-28"),
            ("2028-03-01T12:00:00Z", "2028-02-29"),
            ("2027-01-01T12:00:00Z", "2026-12-31"),
            // Naive forms are local already.
            ("2026-12-04", "2026-12-03"),
            ("2026-12-04T00:00:00", "2026-12-03"),
        ];
        for (ts, want) in cases {
            assert_eq!(
                since_from_last_sync(Some(ts)).as_deref(),
                Some(want),
                "{ts}"
            );
        }
        assert_eq!(since_from_last_sync(Some("")), None);
    }

    #[test]
    fn python_isoformat_forms() {
        let utc_date = |s: &str| match py_fromisoformat(s) {
            Some(PyDateTime::Aware(a)) => Some(a.naive_utc().to_string()),
            Some(PyDateTime::Naive(n)) => Some(format!("naive {n}")),
            None => None,
        };
        assert_eq!(
            utc_date("2026-12-04T02:00:00.123+01:00").as_deref(),
            Some("2026-12-04 01:00:00.123")
        );
        assert_eq!(
            utc_date("2026-12-04T02:00:00.1234567+00:00").as_deref(),
            Some("2026-12-04 02:00:00.123456")
        );
        assert_eq!(
            utc_date("2026-12-04 02:00").as_deref(),
            Some("naive 2026-12-04 02:00:00")
        );
        assert_eq!(
            utc_date("2026-12-04").as_deref(),
            Some("naive 2026-12-04 00:00:00")
        );
        assert_eq!(utc_date("2026-13-04T00:00:00+00:00"), None);
        assert_eq!(utc_date(""), None);
    }
}
