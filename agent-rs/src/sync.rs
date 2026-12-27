//! Sending the collected records to Supabase (port of `sync.py`), and one
//! full sync cycle as `sync`, the daemon and the hook run it.
//!
//! The rows, conflict keys, `last_sync` updates and `sync_log` entries are the
//! Python agent's, so both agents can feed the same database.

use crate::config::{self, Config};
use crate::models::{EffortUsage, RateLimit, StatsExtra, SyncResult};
use crate::report::{BlockUsage, DailyUsage, SessionUsage};
use crate::supabase::{eq, not_in, Supabase};
use crate::util::now_iso;
use crate::{logging, report, scan};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Instant;

fn row<T: Serialize>(machine_id: &str, record: &T) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("machine_id".into(), Value::String(machine_id.to_string()));
    if let Value::Object(fields) = serde_json::to_value(record).expect("record serializes") {
        m.extend(fields);
    }
    m
}

fn cost(r: &Map<String, Value>) -> f64 {
    r.get("cost_usd").and_then(Value::as_f64).unwrap_or(0.0)
}

/// Keep one row per key, the one with the highest cost, at the first row's place.
fn dedupe_by(rows: Vec<Map<String, Value>>, key: &[&str]) -> Vec<Map<String, Value>> {
    let mut index: HashMap<Vec<String>, usize> = HashMap::new();
    let mut out: Vec<Map<String, Value>> = Vec::new();
    for r in rows {
        let k: Vec<String> = key
            .iter()
            .map(|f| r.get(*f).map(Value::to_string).unwrap_or_default())
            .collect();
        match index.get(&k) {
            Some(&i) => {
                if cost(&r) > cost(&out[i]) {
                    out[i] = r;
                }
            }
            None => {
                index.insert(k, out.len());
                out.push(r);
            }
        }
    }
    out
}

fn rows_value(rows: Vec<Map<String, Value>>) -> Value {
    Value::Array(rows.into_iter().map(Value::Object).collect())
}

#[allow(clippy::too_many_arguments)]
fn finish(
    db: &Supabase,
    machine_id: &str,
    source: &str,
    upserted: usize,
    errors: Vec<String>,
    start: Instant,
    mark: bool,
    log: bool,
) -> SyncResult {
    let duration_ms = start.elapsed().as_millis() as u64;
    if mark && errors.is_empty() {
        if let Err(e) = config::update_last_sync(source, &now_iso()) {
            logging::warn(&format!("Could not save last_sync for {source}: {e}"));
        }
    }
    if log {
        log_sync(db, machine_id, source, upserted, &errors, duration_ms);
    }
    SyncResult {
        source: source.into(),
        records_upserted: upserted,
        errors,
        duration_ms,
    }
}

/// Rows that share (machine, date, project, model) are added up: several
/// project folders can map to one name (every paperclip folder is "Paperclip").
fn sum_daily(rows: Vec<Map<String, Value>>) -> Vec<Map<String, Value>> {
    const SUMMED: [&str; 6] = [
        "input_tokens",
        "output_tokens",
        "cache_creation_tokens",
        "cache_read_tokens",
        "total_tokens",
        "cost_usd",
    ];
    let key = |r: &Map<String, Value>| -> Vec<String> {
        ["machine_id", "date", "project", "model"]
            .iter()
            .map(|f| r.get(*f).map(Value::to_string).unwrap_or_default())
            .collect()
    };
    let mut index: HashMap<Vec<String>, usize> = HashMap::new();
    let mut out: Vec<Map<String, Value>> = Vec::new();
    for r in rows {
        match index.get(&key(&r)) {
            Some(&i) => {
                for f in SUMMED {
                    let add = |a: Option<&Value>, b: Option<&Value>| -> Value {
                        match (a.and_then(Value::as_u64), b.and_then(Value::as_u64)) {
                            (Some(x), Some(y)) if f != "cost_usd" => json!(x + y),
                            _ => json!(
                                a.and_then(Value::as_f64).unwrap_or(0.0)
                                    + b.and_then(Value::as_f64).unwrap_or(0.0)
                            ),
                        }
                    };
                    let v = add(out[i].get(f), r.get(f));
                    out[i].insert(f.into(), v);
                }
            }
            None => {
                index.insert(key(&r), out.len());
                out.push(r);
            }
        }
    }
    out
}

/// `sync_daily_usage`; `cutoff` is `since_from_last_sync(last_sync)` (a local
/// date, YYYY-MM-DD), None with --force or before the first sync.
pub fn sync_daily_usage(
    records: &[DailyUsage],
    machine_id: &str,
    db: &Supabase,
    cutoff: Option<&str>,
) -> SyncResult {
    let start = Instant::now();
    let rows: Vec<_> = records
        .iter()
        .filter(|r| cutoff.is_none_or(|c| r.date.as_str() >= c))
        .map(|r| row(machine_id, r))
        .collect();
    let rows = sum_daily(rows);
    let mut errors = Vec::new();
    let mut upserted = 0;
    if !rows.is_empty() {
        let n = rows.len();
        match db.upsert(
            "daily_usage",
            &rows_value(rows),
            "machine_id,date,project,model",
        ) {
            Ok(()) => upserted = n,
            Err(e) => errors.push(format!("daily_usage batch: {e}")),
        }
    }
    finish(
        db,
        machine_id,
        "daily_usage",
        upserted,
        errors,
        start,
        true,
        true,
    )
}

/// `sync_effort_usage` (full-day totals, so resending is harmless).
pub fn sync_effort_usage(records: &[EffortUsage], machine_id: &str, db: &Supabase) -> SyncResult {
    let start = Instant::now();
    let rows: Vec<_> = records
        .iter()
        .map(|r| Value::Object(row(machine_id, r)))
        .collect();
    let mut errors = Vec::new();
    let mut upserted = 0;
    for chunk in rows.chunks(500) {
        match db.upsert(
            "effort_usage",
            &Value::Array(chunk.to_vec()),
            "machine_id,date,project,model,effort",
        ) {
            Ok(()) => upserted += chunk.len(),
            Err(e) => {
                errors.push(format!("effort_usage batch: {e}"));
                break;
            }
        }
    }
    finish(
        db,
        machine_id,
        "effort_usage",
        upserted,
        errors,
        start,
        true,
        true,
    )
}

/// `sync_sessions`.
pub fn sync_sessions(records: &[SessionUsage], machine_id: &str, db: &Supabase) -> SyncResult {
    let start = Instant::now();
    let rows = dedupe_by(
        records.iter().map(|r| row(machine_id, r)).collect(),
        &["machine_id", "session_id"],
    );
    let mut errors = Vec::new();
    let mut upserted = 0;
    if !rows.is_empty() {
        let n = rows.len();
        match db.upsert("sessions", &rows_value(rows), "machine_id,session_id") {
            Ok(()) => upserted = n,
            Err(e) => errors.push(format!("sessions batch: {e}")),
        }
    }
    finish(
        db, machine_id, "sessions", upserted, errors, start, true, true,
    )
}

const RATE_BASE: [&str; 4] = [
    "window_5h_percent",
    "window_1w_percent",
    "session_cost_usd",
    "session_duration_seconds",
];
/// Columns added in migration 008, only sent when set.
const RATE_NEW: [&str; 4] = [
    "source",
    "five_hour_resets_at",
    "seven_day_resets_at",
    "details",
];

/// The `rate_limits` rows; public for the watcher and tests.
pub fn rate_limit_rows(records: &[RateLimit], machine_id: &str) -> Vec<Map<String, Value>> {
    records
        .iter()
        .map(|r| {
            let all = row(machine_id, r);
            let mut m = Map::new();
            m.insert("machine_id".into(), json!(machine_id));
            m.insert("timestamp".into(), json!(r.timestamp));
            for k in RATE_BASE {
                m.insert(k.into(), all.get(k).cloned().unwrap_or(Value::Null));
            }
            for k in RATE_NEW {
                if let Some(v) = all.get(k).filter(|v| !v.is_null()) {
                    m.insert(k.into(), v.clone());
                }
            }
            m
        })
        .collect()
}

/// `sync_rate_limits`; `log = false` writes no `sync_log` row (the watcher).
pub fn sync_rate_limits(
    records: &[RateLimit],
    machine_id: &str,
    db: &Supabase,
    log: bool,
) -> SyncResult {
    let start = Instant::now();
    let rows = rate_limit_rows(records, machine_id);
    let mut errors = Vec::new();
    let mut upserted = 0;
    if !rows.is_empty() {
        let n = rows.len();
        match db.upsert(
            "rate_limits",
            &rows_value(rows.clone()),
            "machine_id,timestamp",
        ) {
            Ok(()) => upserted = n,
            Err(e) => {
                let has_new = rows
                    .iter()
                    .any(|r| RATE_NEW.iter().any(|k| r.contains_key(*k)));
                if has_new && (e.contains("column") || e.contains("PGRST204")) {
                    // A database without migration 008: send what it can store.
                    let plain: Vec<_> = rows
                        .into_iter()
                        .map(|mut r| {
                            for k in RATE_NEW {
                                r.remove(k);
                            }
                            r
                        })
                        .collect();
                    match db.upsert("rate_limits", &rows_value(plain), "machine_id,timestamp") {
                        Ok(()) => upserted = n,
                        Err(e2) => errors.push(format!("rate_limits batch: {e2}")),
                    }
                } else {
                    errors.push(format!("rate_limits batch: {e}"));
                }
            }
        }
    }
    finish(
        db,
        machine_id,
        "rate_limits",
        upserted,
        errors,
        start,
        true,
        log,
    )
}

/// `sync_stats_extra` (one row per machine).
pub fn sync_stats_extra(stats: &StatsExtra, machine_id: &str, db: &Supabase) -> SyncResult {
    let start = Instant::now();
    let mut errors = Vec::new();
    let mut upserted = 0;
    match db.upsert(
        "stats_extra",
        &Value::Object(row(machine_id, stats)),
        "machine_id",
    ) {
        Ok(()) => upserted = 1,
        Err(e) => errors.push(format!("stats_extra: {e}")),
    }
    finish(
        db,
        machine_id,
        "stats_extra",
        upserted,
        errors,
        start,
        true,
        true,
    )
}

/// `sync_blocks`: also clears `is_active` on blocks that are no longer active.
pub fn sync_blocks(records: &[BlockUsage], machine_id: &str, db: &Supabase) -> SyncResult {
    let start = Instant::now();
    let rows = dedupe_by(
        records.iter().map(|r| row(machine_id, r)).collect(),
        &["machine_id", "block_start"],
    );
    let mut errors = Vec::new();
    let mut upserted = 0;
    if !rows.is_empty() {
        let active: Vec<String> = rows
            .iter()
            .filter(|r| r.get("is_active") == Some(&Value::Bool(true)))
            .filter_map(|r| {
                r.get("block_start")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        let mut filters = vec![("machine_id", eq(machine_id)), ("is_active", eq("true"))];
        if !active.is_empty() {
            filters.push(("block_start", not_in(&active)));
        }
        let _ = db.update("blocks", &json!({"is_active": false}), &filters); // best effort
        let n = rows.len();
        match db.upsert("blocks", &rows_value(rows), "machine_id,block_start") {
            Ok(()) => upserted = n,
            Err(e) => errors.push(format!("blocks batch: {e}")),
        }
    }
    finish(
        db, machine_id, "blocks", upserted, errors, start, false, true,
    )
}

/// `_log_sync`: a `sync_log` row and `machines.last_sync_at`.
fn log_sync(
    db: &Supabase,
    machine_id: &str,
    source: &str,
    upserted: usize,
    errors: &[String],
    duration_ms: u64,
) {
    let entry = json!({
        "machine_id": machine_id,
        "source": source,
        "records_upserted": upserted,
        "errors": if errors.is_empty() { Value::Null } else { json!(errors) },
        "duration_ms": duration_ms,
    });
    let r = db.insert("sync_log", &entry).and_then(|_| {
        db.update(
            "machines",
            &json!({"last_sync_at": now_iso()}),
            &[("id", eq(machine_id))],
        )
        .map(|_| ())
    });
    if let Err(e) = r {
        logging::warn(&format!("Failed to log sync: {e}"));
    }
}

/// Who runs the cycle; each sends what the Python entry point sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `cc-telemetry sync`: prints progress, everything.
    Manual,
    /// The daemon: everything, plus the sync interval.
    Daemon,
    /// The Claude Code hook: no stats cache.
    Hook,
}

#[derive(Debug, Clone)]
pub struct CycleOpts {
    pub mode: Mode,
    pub force: bool,
    pub daily_only: bool,
    pub verbose: bool,
    pub interval_minutes: Option<u64>,
}

impl CycleOpts {
    pub fn new(mode: Mode) -> CycleOpts {
        CycleOpts {
            mode,
            force: false,
            daily_only: false,
            verbose: false,
            interval_minutes: None,
        }
    }
}

/// Records upserted per source, in order.
pub type CycleReport = Vec<(String, usize)>;

/// `machines` upsert (prevents foreign-key failures) and version report.
pub fn register_machine(config: &Config, db: &Supabase, with_os: bool) -> Result<(), String> {
    let machine_id = config.machine_id()?;
    let host = crate::util::hostname();
    let mut m = json!({
        "id": machine_id,
        "name": config.str("machine_name").map(str::to_string).unwrap_or_else(|| host.clone()),
        "api_key": config.str("api_key").unwrap_or(""),
        "hostname": host,
    });
    if with_os {
        m["os"] = json!(crate::util::detect_os());
    }
    db.upsert("machines", &m, "id")?;
    crate::updater::report_version(db, machine_id);
    Ok(())
}

/// One sync cycle. `Manual` prints what `cc-telemetry sync` printed.
pub fn run_cycle(config: &Config, opts: &CycleOpts) -> Result<CycleReport, String> {
    run_cycle_counted(config, opts).map(|(r, _)| r)
}

/// `run_cycle`, plus how many uploads failed (`sync` then exits 1).
pub fn run_cycle_counted(
    config: &Config,
    opts: &CycleOpts,
) -> Result<(CycleReport, usize), String> {
    let manual = opts.mode == Mode::Manual;
    let say = |s: &str| {
        if manual {
            print!("{s}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
    };
    let machine_id = config.machine_id()?.to_string();
    let db = Supabase::from_config(config)?;
    if manual {
        println!(
            "Syncing machine: {} ({}...)",
            config.str("machine_name").unwrap_or(""),
            &machine_id[..machine_id.len().min(8)]
        );
    }
    register_machine(config, &db, manual)
        .map_err(|e| format!("Cannot register machine in Supabase: {e}"))?;
    if let (Mode::Daemon, Some(m)) = (opts.mode, opts.interval_minutes) {
        // Needs migration 007; ignored on older schemas.
        if let Err(e) = db.update(
            "machines",
            &json!({"sync_interval_minutes": m}),
            &[("id", eq(&machine_id))],
        ) {
            logging::debug(&format!("Could not report sync interval: {e}"));
        }
    }

    let mut report: CycleReport = Vec::new();
    let failed = std::cell::Cell::new(0usize);
    let record = |r: &SyncResult, report: &mut CycleReport| {
        failed.set(failed.get() + r.errors.len());
        if manual {
            println!("  Upserted: {} ({}ms)", r.records_upserted, r.duration_ms);
            for e in &r.errors {
                eprintln!("  ERROR: {e}");
            }
        } else {
            for e in &r.errors {
                logging::warn(&format!("{} error: {e}", r.source));
            }
        }
        report.push((r.source.clone(), r.records_upserted));
    };

    // One pass over the transcripts feeds daily usage, sessions and blocks.
    let collected = crate::collect(&scan::project_roots());
    // The local date of the last sync minus one day: last_sync[:10] is the UTC
    // date, which behind UTC is already the next local day.
    let cutoff = if opts.force {
        None
    } else {
        crate::effort::since_from_last_sync(config.last_sync("daily_usage"))
    };
    let since = cutoff.as_ref().map(|d| d.replace('-', ""));

    say("\n  Collecting daily usage...");
    let daily = report::daily(&collected.priced, &collected.files, since.as_deref());
    say(&format!(" {} records\n", daily.len()));
    if manual && opts.verbose {
        for d in daily.iter().take(5) {
            println!(
                "    {} | {} | {} | ${:.4}",
                d.date, d.project, d.model, d.cost_usd
            );
        }
        if daily.len() > 5 {
            println!("    ... and {} more", daily.len() - 5);
        }
    }
    let r = sync_daily_usage(&daily, &machine_id, &db, cutoff.as_deref());
    record(&r, &mut report);
    if opts.daily_only {
        if manual && failed.get() > 0 {
            eprintln!("\nDone with {} error(s).", failed.get());
        } else {
            say("\nDone (daily-only mode).\n");
        }
        return Ok((report, failed.get()));
    }

    say("\n  Collecting sessions...");
    let sessions = report::sessions(&collected.priced, &collected.files);
    say(&format!(" {} sessions\n", sessions.len()));
    if manual && opts.verbose {
        for s in sessions.iter().take(5) {
            println!(
                "    {} | {} | ${:.4}",
                &s.session_id[..s.session_id.len().min(40)],
                s.project,
                s.cost_usd
            );
        }
    }
    let r = sync_sessions(&sessions, &machine_id, &db);
    record(&r, &mut report);

    let blocks_now = || report::blocks(&collected.priced, chrono::Utc::now().timestamp_millis());
    if opts.mode == Mode::Hook {
        let blocks = blocks_now();
        if !blocks.is_empty() {
            let r = sync_blocks(&blocks, &machine_id, &db);
            record(&r, &mut report);
        }
    }

    let claude_dir = config.claude_data_dir();
    say("\n  Collecting effort usage...");
    let last_effort = if opts.force {
        None
    } else {
        config.last_sync("effort_usage")
    };
    let effort = crate::effort::collect(
        &claude_dir,
        crate::effort::since_from_last_sync(last_effort).as_deref(),
    );
    say(&format!(" {} records\n", effort.len()));
    if manual && opts.verbose {
        for e in effort.iter().take(5) {
            println!(
                "    {} | {} | {} | {} | {} tokens",
                e.date, e.project, e.model, e.effort, e.total_tokens
            );
        }
    }
    if !effort.is_empty() {
        let r = sync_effort_usage(&effort, &machine_id, &db);
        record(&r, &mut report);
    }

    say("\n  Reading plan limits...");
    let rate =
        crate::plan_usage::collect_rate_limits(&claude_dir, config.feature_on("plan_usage", true));
    match rate {
        Some(rows) if !rows.is_empty() => {
            let rl = &rows[0];
            let origin = if rl.source.as_deref() == Some("claude") { "from Claude" } else { "from the status line" };
            let pct = |v: Option<f64>| v.map(crate::plan_usage::fmt_percent).unwrap_or_else(|| "None".into());
            say(&format!(" 5h {}% · week {}% ({origin})\n", pct(rl.window_5h_percent), pct(rl.window_1w_percent)));
            let r = sync_rate_limits(&rows, &machine_id, &db, true);
            record(&r, &mut report);
        }
        _ => say(" none (log in to Claude Code with `claude` and /login, or run 'cc-telemetry setup-statusline')\n"),
    }

    if opts.mode != Mode::Hook {
        say("\n  Reading stats cache...");
        match crate::stats::read_stats_cache(&claude_dir) {
            Some(stats) => {
                say(" found\n");
                let r = sync_stats_extra(&stats, &machine_id, &db);
                record(&r, &mut report);
            }
            None => say(" not found\n"),
        }

        say("\n  Collecting blocks...");
        let blocks = blocks_now();
        say(&format!(" {} blocks\n", blocks.len()));
        if !blocks.is_empty() {
            let r = sync_blocks(&blocks, &machine_id, &db);
            record(&r, &mut report);
        }
    }
    if manual && failed.get() > 0 {
        eprintln!("\nSync finished with {} error(s).", failed.get());
    } else {
        say("\nSync complete!\n");
    }
    Ok((report, failed.get()))
}

/// `cc-telemetry sync [--verbose] [--daily-only] [--force]`.
pub fn cmd_sync(args: &[String]) -> i32 {
    let a = match crate::util::Args::parse(args, &[], &[("-v", "--verbose")]) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let config = match config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let mut opts = CycleOpts::new(Mode::Manual);
    opts.verbose = a.flag("--verbose");
    opts.daily_only = a.flag("--daily-only");
    opts.force = a.flag("--force");
    match run_cycle_counted(&config, &opts) {
        Ok((_, 0)) => {
            if crate::own_key::move_over(&config) {
                println!("\nThis computer now uses its own key; the database key was removed from its config.");
            }
            0
        }
        Ok(_) => 1,
        Err(e) => {
            eprintln!("\n  ERROR: {e}");
            eprintln!("  Run 'cc-telemetry doctor' to see what is wrong.");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_rows_with_one_key_are_added_up() {
        let r = |p: &str, t: u64, c: f64| {
            let mut m = Map::new();
            for (k, v) in [
                ("machine_id", json!("m")),
                ("date", json!("2026-01-02")),
                ("project", json!(p)),
                ("model", json!("x")),
            ] {
                m.insert(k.into(), v);
            }
            for k in [
                "input_tokens",
                "output_tokens",
                "cache_creation_tokens",
                "cache_read_tokens",
                "total_tokens",
            ] {
                m.insert(k.into(), json!(t));
            }
            m.insert("cost_usd".into(), json!(c));
            m
        };
        let out = sum_daily(vec![
            r("Paperclip", 1, 0.5),
            r("my-project", 7, 9.0),
            r("Paperclip", 2, 0.25),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["total_tokens"], json!(3));
        assert_eq!(out[0]["cost_usd"], json!(0.75));
        assert_eq!(out[1]["project"], json!("my-project"));
    }

    #[test]
    fn dedupe_keeps_highest_cost_in_first_place() {
        let r = |p: &str, c: f64| {
            let mut m = Map::new();
            m.insert("k".into(), json!(p));
            m.insert("cost_usd".into(), json!(c));
            m
        };
        let out = dedupe_by(
            vec![r("a", 1.0), r("b", 1.0), r("a", 3.0), r("a", 2.0)],
            &["k"],
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["cost_usd"], json!(3.0));
        assert_eq!(out[1]["k"], json!("b"));
    }

    #[test]
    fn rate_rows_send_new_columns_only_when_set() {
        let rows = rate_limit_rows(
            &[RateLimit {
                timestamp: "t".into(),
                window_5h_percent: Some(12.5),
                source: Some("claude".into()),
                ..Default::default()
            }],
            "m",
        );
        assert_eq!(rows[0]["window_1w_percent"], Value::Null);
        assert_eq!(rows[0]["source"], json!("claude"));
        assert!(!rows[0].contains_key("details"));
    }
}
