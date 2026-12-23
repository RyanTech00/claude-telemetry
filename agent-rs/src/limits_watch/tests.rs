//! Port of the watcher cases of agent/tests/test_limits_watch.py: a fake
//! clock, a fake Claude that shares readings through the real
//! `plan_usage_last.json` code (in a temp folder) and an in-memory database.

use super::*;
use crate::plan_usage::tests::{reading, temp_dir, T0};
use crate::plan_usage::{last_reading_at, remember_at};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const CONFIG: &str = r#"{"machine_id": "m1", "supabase_url": "https://x.supabase.co", "supabase_service_key": "svc", "features": {}}"#;

fn config() -> Config {
    Config::parse(CONFIG).unwrap()
}

fn iso(t: f64) -> String {
    py::from_timestamp_utc(t.floor()).unwrap().isoformat()
}

#[derive(Clone)]
struct Clock(Arc<Mutex<f64>>);

impl Clock {
    fn t(&self) -> f64 {
        *self.0.lock().unwrap()
    }
    fn set(&self, t: f64) {
        *self.0.lock().unwrap() = t;
    }
}

struct ClaudeState {
    calls: usize,
    status: u16,
    five: f64,
    week: f64,
    last_status: Option<u16>,
    refused: Option<f64>,
    boom: bool,
}

/// Stands in for read_plan_usage: shares fresh readings like the real one.
#[derive(Clone)]
struct FakeClaude {
    clock: Clock,
    path: PathBuf,
    s: Arc<Mutex<ClaudeState>>,
}

impl FakeClaude {
    fn call(&self, max_age_s: f64) -> Result<Option<Value>, String> {
        let mut s = self.s.lock().unwrap();
        if s.boom {
            return Err("ZeroDivisionError".into());
        }
        let now = self.clock.t();
        if let Some(prev) = last_reading_at(&self.path) {
            let age = now - prev["at"].as_f64().unwrap();
            if (0.0..max_age_s).contains(&age) {
                return Ok(Some(prev["result"].clone()));
            }
        }
        s.calls += 1;
        s.last_status = Some(s.status);
        if s.status != 200 {
            return Ok(None);
        }
        let r = reading(now, s.five, s.week, "010005", "Max 5x");
        remember_at(&self.path, &r, None, Some(now));
        Ok(Some(r))
    }
    fn calls(&self) -> usize {
        self.s.lock().unwrap().calls
    }
    fn set(&self, f: impl FnOnce(&mut ClaudeState)) {
        f(&mut self.s.lock().unwrap())
    }
}

impl Claude for FakeClaude {
    fn last_reading(&self) -> Option<Map<String, Value>> {
        last_reading_at(&self.path)
    }
    fn read(&mut self, max_age_s: f64) -> Result<Option<Value>, String> {
        self.call(max_age_s)
    }
    fn last_status(&self) -> Option<u16> {
        self.s.lock().unwrap().last_status
    }
    fn login_refused_at(&self) -> Option<f64> {
        self.s.lock().unwrap().refused
    }
    fn remember(&self, reading: &Value, stored_timestamp: Option<&str>, at: f64) {
        remember_at(&self.path, reading, stored_timestamp, Some(at))
    }
}

#[derive(Default)]
struct DbState {
    rows: Vec<Map<String, Value>>,
    updates: Vec<(String, Vec<(String, String)>)>,
    fail: bool,
}

#[derive(Clone, Default)]
struct FakeDb(Arc<Mutex<DbState>>);

impl FakeDb {
    fn rows(&self) -> Vec<Map<String, Value>> {
        self.0.lock().unwrap().rows.clone()
    }
}

impl LimitsDb for FakeDb {
    fn update_details(
        &self,
        machine_id: &str,
        timestamp: &str,
        details: &Value,
    ) -> Result<Value, String> {
        let mut s = self.0.lock().unwrap();
        if s.fail {
            return Err("database down".into());
        }
        let mut hit = Vec::new();
        for r in s.rows.iter_mut() {
            if r["machine_id"] == machine_id && r["timestamp"] == timestamp {
                r.insert("details".into(), details.clone());
                hit.push(Value::Object(r.clone()));
            }
        }
        s.updates.push((
            "rate_limits".into(),
            vec![
                ("machine_id".into(), machine_id.into()),
                ("timestamp".into(), timestamp.into()),
            ],
        ));
        Ok(Value::Array(hit))
    }

    fn store(&self, records: &[RateLimit], machine_id: &str) -> SyncResult {
        let mut s = self.0.lock().unwrap();
        let mut res = SyncResult {
            source: "rate_limits".into(),
            ..SyncResult::default()
        };
        if s.fail {
            res.errors.push("rate_limits batch: database down".into());
            return res;
        }
        for r in crate::sync::rate_limit_rows(records, machine_id) {
            s.rows.retain(|x| {
                !(x["machine_id"] == r["machine_id"] && x["timestamp"] == r["timestamp"])
            });
            s.rows.push(r);
            res.records_upserted += 1;
        }
        res
    }
}

struct World {
    dir: PathBuf,
    clock: Clock,
    db: FakeDb,
    claude: FakeClaude,
    w: LimitsWatcher,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn world() -> World {
    let dir = temp_dir();
    let clock = Clock(Arc::new(Mutex::new(T0)));
    let db = FakeDb::default();
    let claude = FakeClaude {
        clock: clock.clone(),
        path: dir.join("plan_usage_last.json"),
        s: Arc::new(Mutex::new(ClaudeState {
            calls: 0,
            status: 200,
            five: 4.5,
            week: 0.2,
            last_status: None,
            refused: None,
            boom: false,
        })),
    };
    let c = clock.clone();
    let d = db.clone();
    let w = LimitsWatcher::with(
        Box::new(move || c.t()),
        Box::new(claude.clone()),
        Box::new(move |_| Ok(Box::new(d.clone()) as Box<dyn LimitsDb>)),
    );
    World {
        dir,
        clock,
        db,
        claude,
        w,
    }
}

impl World {
    fn tick(&mut self) -> &'static str {
        self.w.tick(&config())
    }
    fn later(&self) {
        self.clock.set(self.w.next_at);
    }
    fn wait(&self) -> f64 {
        self.w.next_at - self.clock.t()
    }
}

#[test]
fn first_reading_is_stored() {
    let mut x = world();
    assert_eq!(x.tick(), "written");
    let rows = x.db.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["machine_id"], "m1");
    assert_eq!(rows[0]["window_1w_percent"], json!(0.2));
    assert_eq!(rows[0]["source"], "claude");
}

#[test]
fn waits_for_its_time() {
    let mut x = world();
    x.tick();
    x.clock.set(x.clock.t() + 60.0);
    assert_eq!(x.tick(), "waiting");
    assert_eq!(x.claude.calls(), 1);
}

#[test]
fn unchanged_marks_the_stored_row_as_checked() {
    let mut x = world();
    x.tick();
    let first = x.db.rows()[0]["timestamp"].as_str().unwrap().to_string();
    for _ in 0..3 {
        x.later();
        assert_eq!(x.tick(), "unchanged");
    }
    let rows = x.db.rows();
    assert_eq!(rows.len(), 1, "no new row while nothing changes");
    assert_eq!(rows[0]["details"]["checked_at"], json!(iso(x.clock.t())));
    let s = x.db.0.lock().unwrap();
    assert_eq!(
        s.updates.last().unwrap(),
        &(
            "rate_limits".to_string(),
            vec![
                ("machine_id".to_string(), "m1".to_string()),
                ("timestamp".to_string(), first)
            ]
        )
    );
}

#[test]
fn a_reading_nobody_stored_is_stored_not_marked() {
    let mut x = world();
    x.claude.call(SHARE).unwrap(); // e.g. `cc-telemetry status`: read Claude, stored nothing
    x.later();
    x.clock.set(x.clock.t() + FAST_S);
    assert_eq!(x.tick(), "written");
    assert_eq!(x.db.rows().len(), 1);
    x.later();
    assert_eq!(x.tick(), "unchanged");
    assert_eq!(x.db.rows().len(), 1);
}

const SHARE: f64 = crate::plan_usage::SHARE_S;

#[test]
fn a_reset_is_stored_at_once() {
    let mut x = world();
    x.claude.set(|s| s.week = 90.8);
    x.tick();
    x.later();
    x.claude.set(|s| s.week = 0.2); // a free limit reset in the Claude app
    assert_eq!(x.tick(), "written");
    let weeks: Vec<Value> =
        x.db.rows()
            .iter()
            .map(|r| r["window_1w_percent"].clone())
            .collect();
    assert_eq!(weeks, [json!(90.8), json!(0.2)]);
    assert_eq!(x.wait(), FAST_S, "looks again soon after a change");
}

#[test]
fn pace_slows_when_nothing_moves() {
    let mut x = world();
    x.tick();
    let mut intervals = Vec::new();
    for _ in 0..30 {
        x.later();
        let start = x.clock.t();
        x.tick();
        intervals.push(x.w.next_at - start);
    }
    // Soon after the first reading, then the normal pace, then slower once nothing moved for an hour.
    assert_eq!(intervals[0], FAST_S);
    assert!(intervals.contains(&NORMAL_S));
    assert_eq!(*intervals.last().unwrap(), IDLE_S);
    assert_eq!(intervals.iter().cloned().fold(0.0, f64::max), IDLE_S);
    let mut sorted = intervals.clone();
    sorted.sort_by(f64::total_cmp);
    assert_eq!(intervals, sorted, "never speeds up while nothing changes");
}

#[test]
fn a_limit_near_full_keeps_the_normal_pace() {
    let mut x = world();
    x.claude.set(|s| s.week = 91.0);
    x.tick();
    for _ in 0..30 {
        x.later();
        x.tick();
    }
    assert_eq!(x.wait(), NORMAL_S);
}

#[test]
fn backs_off_when_anthropic_says_slow_down() {
    let mut x = world();
    x.claude.set(|s| s.status = 429);
    let mut waits = Vec::new();
    for _ in 0..6 {
        assert_eq!(x.tick(), "throttled");
        waits.push(x.wait());
        x.later();
    }
    assert_eq!(
        waits,
        [
            NORMAL_S,
            600.0,
            1200.0,
            2400.0,
            MAX_BACKOFF_S,
            MAX_BACKOFF_S
        ]
    );
    x.claude.set(|s| s.status = 200);
    assert_eq!(x.tick(), "written");
    assert_eq!(x.w.backoff, 0.0);
}

#[test]
fn no_login_checks_rarely() {
    let mut x = world();
    x.claude.set(|s| s.status = 401);
    assert_eq!(x.tick(), "unavailable");
    assert_eq!(x.wait(), IDLE_S);
    assert!(x.db.rows().is_empty());
}

#[test]
fn a_refused_login_is_reported_once_and_cleared_by_the_next_reading() {
    let mut x = world();
    x.tick();
    x.later();
    let since = x.clock.t();
    x.claude.set(|s| {
        s.status = 0;
        s.refused = Some(since);
    });
    for _ in 0..3 {
        assert_eq!(x.tick(), "login_expired");
        assert_eq!(x.wait(), FAST_S, "a new login is noticed soon");
        x.later();
    }
    let rows = x.db.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["details"]["login_error"]["at"], json!(iso(since)));
    assert_eq!(
        rows[0]["details"]["checked_at"],
        json!(iso(T0)),
        "still says when it was last right"
    );
    assert!(rows[0]["details"]["limits"].is_array(), "the rest is kept");
    assert_eq!(x.db.0.lock().unwrap().updates.len(), 1, "written once");

    x.claude.set(|s| {
        s.status = 200;
        s.refused = None;
    });
    assert_eq!(x.tick(), "unchanged");
    assert!(x.db.rows()[0]["details"].get("login_error").is_none());
}

#[test]
fn a_refused_login_is_reported_again_after_database_trouble() {
    let mut x = world();
    x.tick();
    x.later();
    x.claude.set(|s| {
        s.status = 0;
        s.refused = Some(T0);
    });
    x.db.0.lock().unwrap().fail = true;
    assert_eq!(x.tick(), "error");
    x.later();
    x.db.0.lock().unwrap().fail = false;
    assert_eq!(x.tick(), "login_expired");
    assert!(x.db.rows()[0]["details"].get("login_error").is_some());
}

#[test]
fn a_refused_login_with_nothing_stored_is_quiet() {
    let mut x = world();
    x.claude.set(|s| {
        s.status = 0;
        s.refused = Some(T0);
    });
    assert_eq!(x.tick(), "login_expired");
    assert!(x.db.rows().is_empty());
}

#[test]
fn reuses_a_reading_another_process_just_took() {
    let mut x = world();
    x.tick();
    x.later();
    // A hook synced 10 s ago: it read Claude and stored the row itself.
    x.clock.set(x.clock.t() - 10.0);
    x.claude.call(SHARE).unwrap();
    x.clock.set(x.clock.t() + 10.0);
    let calls = x.claude.calls();
    assert_eq!(x.tick(), "shared");
    assert_eq!(x.claude.calls(), calls);
    assert!(x.db.0.lock().unwrap().updates.is_empty());
}

#[test]
fn can_be_turned_off() {
    for features in [r#"{"limits_watch": false}"#, r#"{"plan_usage": false}"#] {
        let mut x = world();
        let mut c = config();
        c.set("features", serde_json::from_str(features).unwrap());
        assert_eq!(x.w.tick(&c), "off");
        assert_eq!(x.claude.calls(), 0);
    }
    let mut x = world();
    let mut c = config();
    c.set("supabase_service_key", json!(""));
    assert_eq!(x.w.tick(&c), "off", "nowhere to write");
}

#[test]
fn database_trouble_never_breaks_the_daemon() {
    let mut x = world();
    x.db.0.lock().unwrap().fail = true;
    assert_eq!(x.tick(), "error");
    x.later();
    x.db.0.lock().unwrap().fail = false;
    assert!(["written", "unchanged"].contains(&x.tick()));
}

#[test]
fn database_trouble_while_marking_is_an_error() {
    let mut x = world();
    x.tick();
    x.later();
    x.db.0.lock().unwrap().fail = true;
    assert_eq!(x.tick(), "error");
    assert_eq!(x.wait(), NORMAL_S);
}

#[test]
fn unexpected_errors_never_break_the_daemon() {
    let mut x = world();
    x.claude.set(|s| s.boom = true);
    assert_eq!(x.tick(), "error");
    assert_eq!(x.wait(), NORMAL_S);
}

#[test]
fn a_missing_client_is_an_error() {
    let dir = temp_dir();
    let claude = FakeClaude {
        clock: Clock(Arc::new(Mutex::new(T0))),
        path: dir.join("plan_usage_last.json"),
        s: Arc::new(Mutex::new(ClaudeState {
            calls: 0,
            status: 200,
            five: 1.0,
            week: 2.0,
            last_status: None,
            refused: None,
            boom: false,
        })),
    };
    let mut w = LimitsWatcher::with(
        Box::new(|| T0),
        Box::new(claude),
        Box::new(|_| Err("supabase_url is not set in the config".into())),
    );
    assert_eq!(w.tick(&config()), "error");
    let _ = std::fs::remove_dir_all(&dir);
}
