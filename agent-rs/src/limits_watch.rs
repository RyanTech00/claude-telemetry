//! Keep the dashboard's plan limits fresh between syncs (port of
//! `limits_watch.py`).
//!
//! Limits change on Anthropic's side (the Claude app, claude.ai, Cowork, a
//! free limit reset) and nothing tells third-party tools, so the daemon asks,
//! cheaply:
//!
//! - every NORMAL_S, every FAST_S for a while after something changed, and
//!   every IDLE_S once nothing has moved for an hour (unless a limit is at
//!   HOT_PERCENT+);
//! - backing off up to MAX_BACKOFF_S when Anthropic answers 429;
//! - reusing a reading another process (a hook, `sync`) took a moment ago;
//! - every FAST_S once the Claude login was refused, so a new login is noticed
//!   soon (that only looks at the login file, it asks Anthropic nothing).
//!
//! A new `rate_limits` row is written only when what the dashboard shows
//! changed. Otherwise the row already holding these values gets
//! `details.checked_at`, so the dashboard can say how recent the reading is.
//! When the login is refused that row gets `details.login_error` (since when),
//! so the dashboard can say why the limits stopped; the next reading clears it.

use crate::config::Config;
use crate::models::{RateLimit, SyncResult};
use crate::plan_usage::{self, py};
use crate::supabase::{eq, Supabase};
use chrono::Timelike;
use serde_json::{json, Map, Value};

pub const FAST_S: f64 = 120.0;
pub const NORMAL_S: f64 = 300.0;
pub const IDLE_S: f64 = 900.0;
pub const MAX_BACKOFF_S: f64 = 3600.0;
pub const RECENT_CHANGE_S: f64 = 900.0;
pub const IDLE_AFTER_S: f64 = 3600.0;
pub const HOT_PERCENT: f64 = 80.0;

/// Where readings come from: `plan_usage` in the agent, a fake in tests.
pub trait Claude: Send {
    /// `plan_usage.last_reading()`.
    fn last_reading(&self) -> Option<Map<String, Value>>;
    /// `plan_usage.read_plan_usage(max_age_s)`; Err for what Python raises.
    fn read(&mut self, max_age_s: f64) -> Result<Option<Value>, String>;
    /// `plan_usage.last_status`.
    fn last_status(&self) -> Option<u16>;
    /// `plan_usage.login_refused_at()`: epoch seconds, None while it works.
    fn login_refused_at(&self) -> Option<f64>;
    /// `plan_usage.remember(...)`.
    fn remember(&self, reading: &Value, stored_timestamp: Option<&str>, at: f64);
}

/// The two writes the watcher makes.
pub trait LimitsDb: Send {
    /// `rate_limits.update({"details": details}).eq(machine_id).eq(timestamp)`:
    /// the rows it changed.
    fn update_details(
        &self,
        machine_id: &str,
        timestamp: &str,
        details: &Value,
    ) -> Result<Value, String>;
    /// `sync_rate_limits(records, machine_id, db, log=False)`.
    fn store(&self, records: &[RateLimit], machine_id: &str) -> SyncResult;
}

struct PlanUsageSource;

impl Claude for PlanUsageSource {
    fn last_reading(&self) -> Option<Map<String, Value>> {
        plan_usage::last_reading()
    }
    fn read(&mut self, max_age_s: f64) -> Result<Option<Value>, String> {
        Ok(plan_usage::read_plan_usage_value(max_age_s))
    }
    fn last_status(&self) -> Option<u16> {
        plan_usage::last_status()
    }
    fn login_refused_at(&self) -> Option<f64> {
        plan_usage::login_refused_at()
    }
    fn remember(&self, reading: &Value, stored_timestamp: Option<&str>, at: f64) {
        plan_usage::remember(reading, stored_timestamp, Some(at))
    }
}

impl LimitsDb for Supabase {
    fn update_details(
        &self,
        machine_id: &str,
        timestamp: &str,
        details: &Value,
    ) -> Result<Value, String> {
        self.update(
            "rate_limits",
            &json!({ "details": details }),
            &[("machine_id", eq(machine_id)), ("timestamp", eq(timestamp))],
        )
    }
    fn store(&self, records: &[RateLimit], machine_id: &str) -> SyncResult {
        crate::sync::sync_rate_limits(records, machine_id, self, false)
    }
}

type Clock = Box<dyn Fn() -> f64 + Send>;
type DbFactory = Box<dyn Fn(&Config) -> Result<Box<dyn LimitsDb>, String> + Send>;

/// `enabled(config)`: plan usage and the watch not turned off, and a
/// database to write to.
pub fn enabled(config: &Config) -> bool {
    let off = |name: &str| matches!(config.feature(name), Some(Value::Bool(false)));
    let set = |k: &str| config.get(k).is_some_and(py::truthy);
    !off("plan_usage")
        && !off("limits_watch")
        && set("machine_id")
        && set("supabase_url")
        && set("supabase_service_key")
}

fn top_percent(reading: &Value) -> f64 {
    let mut values: Vec<f64> = ["window_5h_percent", "window_1w_percent"]
        .iter()
        .filter_map(|k| reading.get(*k).and_then(py::number))
        .collect();
    if let Some(Value::Array(limits)) = reading.get("details").and_then(|d| d.get("limits")) {
        values.extend(
            limits
                .iter()
                .filter_map(|x| x.as_object()?.get("percent").and_then(py::number)),
        );
    }
    values
        .into_iter()
        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
        .unwrap_or(0.0)
}

fn pct_text(v: Option<&Value>) -> String {
    match v {
        None => "None".into(),
        Some(v) => py::py_str(v),
    }
}

/// Epoch seconds as an ISO time in whole seconds.
fn iso_at(t: f64) -> Result<String, String> {
    let mut d = py::from_timestamp_utc(t).ok_or("OverflowError")?;
    d.naive = d.naive.with_nanosecond(0).ok_or("OverflowError")?;
    Ok(d.isoformat())
}

pub struct LimitsWatcher {
    clock: Clock,
    next_at: f64,
    backoff: f64,
    last_change: f64,
    /// The login refusal the dashboard was already told about.
    reported: Option<f64>,
    claude: Box<dyn Claude>,
    db: Option<Box<dyn LimitsDb>>,
    db_factory: DbFactory,
}

impl LimitsWatcher {
    pub fn new() -> LimitsWatcher {
        LimitsWatcher::with(
            Box::new(plan_usage::now_s),
            Box::new(PlanUsageSource),
            Box::new(|c: &Config| {
                Supabase::from_config(c).map(|s| Box::new(s) as Box<dyn LimitsDb>)
            }),
        )
    }

    /// A watcher with its clock, reading source and database chosen (tests).
    pub fn with(clock: Clock, claude: Box<dyn Claude>, db_factory: DbFactory) -> LimitsWatcher {
        let now = clock();
        LimitsWatcher {
            clock,
            next_at: 0.0,
            backoff: 0.0,
            last_change: now - RECENT_CHANGE_S,
            reported: None,
            claude,
            db: None,
            db_factory,
        }
    }

    /// When the next check is due (epoch seconds).
    pub fn next_at(&self) -> f64 {
        self.next_at
    }

    fn db(&mut self, config: &Config) -> Result<&dyn LimitsDb, String> {
        if self.db.is_none() {
            self.db = Some((self.db_factory)(config)?);
        }
        Ok(self.db.as_deref().expect("just set"))
    }

    fn interval(&self, reading: &Value, now: f64) -> f64 {
        if now - self.last_change < RECENT_CHANGE_S {
            return FAST_S;
        }
        if now - self.last_change > IDLE_AFTER_S && top_percent(reading) < HOT_PERCENT {
            return IDLE_S;
        }
        NORMAL_S
    }

    /// Check once if it is time; returns what happened: waiting, off, error,
    /// throttled, login_expired, unavailable, shared, unchanged or written.
    /// Never panics.
    pub fn tick(&mut self, config: &Config) -> &'static str {
        let now = (self.clock)();
        if now < self.next_at {
            return "waiting";
        }
        if !enabled(config) {
            self.next_at = now + IDLE_S;
            return "off";
        }
        match self.check(config, now) {
            Ok(r) => r,
            Err(e) => {
                crate::logging::warn(&format!("Limits watch: {e}"));
                self.next_at = now + NORMAL_S;
                "error"
            }
        }
    }

    /// Mark the last stored reading with why there are no newer ones. Without
    /// one (never read, or cleaned up) there is nothing to explain.
    fn report_login(
        &mut self,
        config: &Config,
        prev: Option<&Map<String, Value>>,
        since: f64,
    ) -> Result<(), String> {
        let Some(p) = prev else { return Ok(()) };
        let Some(stored) = p.get("stored_timestamp").filter(|v| py::truthy(v)) else {
            return Ok(());
        };
        let machine_id = config.get("machine_id").map(py::py_str).ok_or("KeyError")?;
        let mut details = p
            .get("result")
            .and_then(|r| r.get("details"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(at) = p.get("at").and_then(py::number) {
            details.insert("checked_at".into(), Value::String(iso_at(at)?));
        }
        details.insert("login_error".into(), json!({ "at": iso_at(since)? }));
        self.db(config)?.update_details(
            &machine_id,
            &py::py_str(stored),
            &Value::Object(details),
        )?;
        Ok(())
    }

    fn check(&mut self, config: &Config, now: f64) -> Result<&'static str, String> {
        let prev = self.claude.last_reading();
        let Some(reading) = self.claude.read(FAST_S)? else {
            if let Some(since) = self.claude.login_refused_at() {
                if self.reported != Some(since) {
                    self.report_login(config, prev.as_ref(), since)?;
                    self.reported = Some(since);
                }
                self.next_at = now + FAST_S;
                return Ok("login_expired");
            }
            if self.claude.last_status() == Some(429) {
                self.backoff = (self.backoff * 2.0).clamp(NORMAL_S, MAX_BACKOFF_S);
                self.next_at = now + self.backoff;
                crate::logging::info(&format!(
                    "Limits watch: Anthropic asks to slow down, next check in {}m",
                    (self.backoff / 60.0).floor() as i64
                ));
                return Ok("throttled");
            }
            self.next_at = now + IDLE_S; // no login, offline...
            return Ok("unavailable");
        };
        self.backoff = 0.0;
        self.reported = None;

        if let Some(p) = &prev {
            if p.get("result") == Some(&reading) {
                // Another process read them a moment ago and stored them itself.
                let at = p.get("at").and_then(py::number).unwrap_or(now);
                self.next_at = at + self.interval(&reading, now);
                return Ok("shared");
            }
        }

        let sig = plan_usage::reading_signature(&reading);
        let machine_id = config.get("machine_id").map(py::py_str).ok_or("KeyError")?;
        let mut result = "written";
        let mut marked = false;
        let stored = prev.as_ref().and_then(|p| {
            let same = p.get("signature").and_then(Value::as_str) == Some(sig.as_str());
            p.get("stored_timestamp")
                .filter(|v| same && py::truthy(v))
                .map(py::py_str)
        });
        if let Some(stored) = stored {
            let checked = iso_at(now)?;
            let mut details = reading
                .get("details")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            details.insert("checked_at".into(), Value::String(checked));
            let rows =
                self.db(config)?
                    .update_details(&machine_id, &stored, &Value::Object(details))?;
            // No such row (read by `status`, a sync that failed, retention...): store the reading instead.
            marked = py::truthy(&rows);
            if marked {
                self.claude.remember(&reading, Some(&stored), now);
                result = "unchanged";
            }
        }
        if !marked {
            let record = plan_usage::to_rate_limit(&reading).ok_or("TypeError")?;
            let r = self.db(config)?.store(&[record], &machine_id);
            if !r.errors.is_empty() {
                crate::logging::warn("Limits watch: could not store the new reading");
                self.next_at = now + NORMAL_S;
                return Ok("error");
            }
            self.last_change = now;
            crate::logging::info(&format!(
                "Limits watch: limits changed (5h {}%, week {}%)",
                pct_text(reading.get("window_5h_percent")),
                pct_text(reading.get("window_1w_percent"))
            ));
            result = "written";
        }
        self.next_at = now + self.interval(&reading, now);
        Ok(result)
    }
}

impl Default for LimitsWatcher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
