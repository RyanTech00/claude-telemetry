//! Plan usage limits, read from the same source as the Claude app's usage
//! screen (port of `plan_usage.py`).
//!
//! `GET https://api.anthropic.com/api/oauth/usage` with the OAuth login Claude
//! Code keeps in `~/.claude/.credentials.json` (macOS: read-only from the
//! Keychain). Not a documented public API: everything fails soft, and the
//! status line log stays as the fallback. Every few hours the plan and the
//! subscription's state are read from the profile and account URLs; only
//! those fields are kept, never names, emails or ids.
//!
//! The token only goes to Anthropic (usage, profile, account and Claude Code's
//! own token URL). It is never logged, printed or uploaded. Only a token that
//! has already expired is renewed (Claude Code renews its own a few minutes
//! before expiry), under the same lock file, changing only the token fields.
//!
//! Several processes read the limits (daemon watcher, hooks, `sync`); they take
//! turns under a lock and share a reading younger than SHARE_S through
//! `plan_usage_last.json`. That file, `subscription.json` and the lock files
//! are the Python agent's, in the same format, so both agents can share them.

pub mod py;

use crate::models::RateLimit;
use crate::statusline;
use chrono::Timelike;
use py::{dumps, number, truthy, PyDateTime};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
/// Claude Code's public OAuth client id (the one its login was issued to).
pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
pub const ACCOUNT_URL: &str = "https://api.anthropic.com/api/oauth/account";
/// The subscription rarely changes: ask at most this often.
pub const SUBSCRIPTION_EVERY_S: f64 = 6.0 * 3600.0;
pub const USER_AGENT: &str = "cc-telemetry";
pub const TIMEOUT: u64 = 20;
/// Renew only once the token has been expired this long.
pub const EXPIRY_GRACE_MS: f64 = 60_000.0;
/// A login Anthropic refused to renew is not sent again for this long (only a
/// new login fixes it; the daily try is in case the refusal was a mistake).
pub const REFUSED_RETRY_S: f64 = 24.0 * 3600.0;
/// A reading this fresh is shared with the next caller.
pub const SHARE_S: f64 = 30.0;

/// HTTP status of the last usage request (-1: not asked, or no answer).
static LAST_STATUS: AtomicI32 = AtomicI32::new(-1);

/// `plan_usage.last_status`: the watcher backs off when Anthropic answers 429.
pub fn last_status() -> Option<u16> {
    u16::try_from(LAST_STATUS.load(Ordering::Relaxed)).ok()
}

fn set_last_status(v: Option<u16>) {
    LAST_STATUS.store(v.map(i32::from).unwrap_or(-1), Ordering::Relaxed);
}

/// Why a step failed. `Reach` is Python's `PlanUsageError` (a readable reason,
/// never containing a token); `Unexpected` names the Python exception type
/// the same input would have raised.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Reach(String),
    Unexpected(&'static str),
}

/// One request to Anthropic, as the fake HTTP in tests sees it.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<Value>,
}

/// `_http_json`: (status, JSON body or null); Err only when nothing answered.
pub type HttpFn = dyn Fn(&HttpRequest) -> Result<(u16, Value), Fail> + Send + Sync;
type KeychainFn = dyn Fn() -> Option<Value> + Send + Sync;
type LogFn = dyn Fn(&str, &str) + Send + Sync;
/// The `claudeAiOauth` object and where it came from ("file" or "keychain").
pub type Login = (Map<String, Value>, &'static str);

pub fn now_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn utc_now() -> PyDateTime {
    PyDateTime::utc(chrono::Utc::now().naive_utc())
}

/// `now.replace(microsecond=0).isoformat()`.
fn iso_seconds(t: &PyDateTime) -> String {
    let mut t = *t;
    t.naive = t
        .naive
        .with_nanosecond(0)
        .expect("zero nanoseconds is valid");
    t.isoformat()
}

/// The paths and the outside world of one reader. `PlanUsage::new()` is the
/// real one; tests swap the paths, the HTTP and the Keychain.
pub struct PlanUsage {
    pub(crate) credentials: PathBuf,
    pub(crate) refresh_lock: PathBuf,
    pub(crate) subscription_cache: PathBuf,
    pub(crate) read_lock: PathBuf,
    pub(crate) last_reading: PathBuf,
    pub(crate) refused_login: PathBuf,
    pub(crate) http: Box<HttpFn>,
    pub(crate) keychain: Box<KeychainFn>,
    pub(crate) log: Box<LogFn>,
    last_status: AtomicI32,
}

pub fn credentials_path() -> PathBuf {
    crate::config::home_dir()
        .join(".claude")
        .join(".credentials.json")
}

impl Default for PlanUsage {
    fn default() -> Self {
        Self::new()
    }
}

impl PlanUsage {
    pub fn new() -> PlanUsage {
        let dir = crate::config::config_dir();
        PlanUsage {
            credentials: credentials_path(),
            refresh_lock: dir.join(".oauth_refresh.lock"),
            subscription_cache: dir.join("subscription.json"),
            read_lock: dir.join(".plan_usage_read.lock"),
            last_reading: dir.join("plan_usage_last.json"),
            refused_login: dir.join("login_refused.json"),
            http: Box::new(real_http),
            keychain: Box::new(read_keychain),
            log: Box::new(crate::logging::write),
            last_status: AtomicI32::new(-1),
        }
    }

    /// Status of the last usage request this reader made.
    pub fn last_status(&self) -> Option<u16> {
        u16::try_from(self.last_status.load(Ordering::Relaxed)).ok()
    }

    fn set_status(&self, v: Option<u16>) {
        self.last_status
            .store(v.map(i32::from).unwrap_or(-1), Ordering::Relaxed);
    }

    fn info(&self, msg: &str) {
        (self.log)("INFO", msg)
    }

    fn warn(&self, msg: &str) {
        (self.log)("WARNING", msg)
    }

    /// `load_login()`: (claudeAiOauth, "file" / "keychain"), or None.
    pub fn load_login(&self) -> Result<Option<Login>, Fail> {
        if self.credentials.exists() {
            let parsed = std::fs::read_to_string(&self.credentials)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok());
            let oauth = match parsed {
                Some(Value::Object(m)) => m.get("claudeAiOauth").cloned(),
                Some(_) => return Err(Fail::Unexpected("AttributeError")),
                None => None,
            };
            if let Some(Value::Object(o)) = oauth {
                if o.get("accessToken").is_some_and(truthy) {
                    return Ok(Some((o, "file")));
                }
            }
        }
        if let Some(Value::Object(data)) = (self.keychain)() {
            if let Some(Value::Object(o)) = data.get("claudeAiOauth") {
                if o.get("accessToken").is_some_and(truthy) {
                    return Ok(Some((o.clone(), "keychain")));
                }
            }
        }
        Ok(None)
    }

    fn get(&self, url: &str, token: &str) -> Result<(u16, Value), Fail> {
        (self.http)(&HttpRequest {
            method: "GET",
            url: url.to_string(),
            headers: vec![
                ("Authorization", format!("Bearer {token}")),
                ("anthropic-beta", "oauth-2025-04-20".into()),
                ("Accept", "application/json".into()),
                ("User-Agent", USER_AGENT.into()),
            ],
            body: None,
        })
    }

    pub fn fetch_usage(&self, token: &str) -> Result<(u16, Value), Fail> {
        self.get(USAGE_URL, token)
    }

    /// `refresh_login()`: renew an expired login in the credentials file.
    pub fn refresh_login(&self) -> Result<Option<Map<String, Value>>, Fail> {
        if !self.credentials.exists() || !acquire_lock(&self.refresh_lock, 120.0) {
            return Ok(None);
        }
        let r = self.refresh_locked();
        release_lock(&self.refresh_lock);
        match r {
            Ok(v) => Ok(v),
            Err(Fail::Unexpected(kind @ ("OSError" | "ValueError" | "JSONDecodeError"))) => {
                self.warn(&format!(
                    "Plan usage: could not renew the Claude login ({kind})"
                ));
                Ok(None)
            }
            Err(Fail::Reach(_)) => {
                self.warn("Plan usage: could not renew the Claude login (PlanUsageError)");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// The refusal on file for this refresh token: (first refused, last tried).
    fn refusal(&self, refresh: &Value) -> Option<(f64, f64)> {
        let text = std::fs::read_to_string(&self.refused_login).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        if v.get("login")?.as_str()? != login_id(refresh) {
            return None; // another login since then
        }
        Some((number(v.get("at")?)?, number(v.get("tried_at")?)?))
    }

    /// When Anthropic refused to renew the login now in the credentials file
    /// (epoch seconds), or None when it still works or was replaced.
    pub fn login_refused_at(&self) -> Option<f64> {
        let full = self.read_credentials().ok()?;
        let oauth = full.get("claudeAiOauth")?.as_object()?;
        if !expired(oauth, None) {
            return None;
        }
        self.refusal(oauth.get("refreshToken")?).map(|(at, _)| at)
    }

    fn read_credentials(&self) -> Result<Map<String, Value>, Fail> {
        let text =
            std::fs::read_to_string(&self.credentials).map_err(|_| Fail::Unexpected("OSError"))?;
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err(Fail::Unexpected("AttributeError")),
            Err(_) => Err(Fail::Unexpected("JSONDecodeError")),
        }
    }

    fn refresh_locked(&self) -> Result<Option<Map<String, Value>>, Fail> {
        // Re-read under the lock: Claude Code or another process may have renewed it.
        let full = self.read_credentials()?;
        let oauth = match full.get("claudeAiOauth") {
            Some(Value::Object(o)) if o.get("refreshToken").is_some_and(truthy) => o.clone(),
            _ => return Ok(None),
        };
        if !expired(&oauth, None) {
            return Ok(Some(oauth));
        }
        let refresh = oauth["refreshToken"].clone();
        let refused = self.refusal(&refresh);
        if refused.is_some_and(|(_, tried)| (0.0..REFUSED_RETRY_S).contains(&(now_s() - tried))) {
            return Ok(None);
        }
        let mut body = Map::new();
        body.insert("grant_type".into(), json!("refresh_token"));
        body.insert("refresh_token".into(), refresh.clone());
        body.insert("client_id".into(), json!(CLIENT_ID));
        if let Some(Value::Array(scopes)) = oauth.get("scopes") {
            if !scopes.is_empty() {
                let parts: Option<Vec<&str>> = scopes.iter().map(Value::as_str).collect();
                let parts = parts.ok_or(Fail::Unexpected("TypeError"))?;
                body.insert("scope".into(), json!(parts.join(" ")));
            }
        }
        let (status, data) = (self.http)(&HttpRequest {
            method: "POST",
            url: TOKEN_URL.into(),
            headers: vec![
                ("Content-Type", "application/json".into()),
                ("User-Agent", USER_AGENT.into()),
            ],
            body: Some(Value::Object(body)),
        })?;
        let data = match data {
            Value::Object(d) if status == 200 && d.get("access_token").is_some_and(truthy) => d,
            _ if matches!(status, 400 | 401) => {
                let now = now_s();
                let note = json!({
                    "login": login_id(&refresh),
                    "at": refused.map_or(now, |(at, _)| at),
                    "tried_at": now,
                });
                let _ = write_atomic(&self.refused_login, ".tmp", &dumps(&note, false, false));
                self.warn(&format!(
                    "Plan usage: the Claude login has expired (HTTP {status}). Run `claude auth login`; plan limits stop until then."
                ));
                return Ok(None);
            }
            _ => {
                self.warn(&format!(
                    "Plan usage: renewing the Claude login failed (HTTP {status}). Trying again later."
                ));
                return Ok(None);
            }
        };

        // Re-read once more and change only the token fields.
        let mut full = self.read_credentials()?;
        let mut cur = match full.get("claudeAiOauth") {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        let expires_in = match data.get("expires_in") {
            Some(v) if truthy(v) => match v {
                Value::String(s) => s
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| Fail::Unexpected("ValueError"))?,
                v => number(v).ok_or(Fail::Unexpected("TypeError"))?,
            },
            _ => 3600.0,
        };
        let expires_at = now_s() * 1000.0 + expires_in * 1000.0;
        if !expires_at.is_finite() {
            return Err(Fail::Unexpected("OverflowError"));
        }
        cur.insert("accessToken".into(), data["access_token"].clone());
        cur.insert(
            "refreshToken".into(),
            match data.get("refresh_token") {
                Some(v) if truthy(v) => v.clone(),
                _ => refresh,
            },
        );
        cur.insert("expiresAt".into(), json!(expires_at.trunc() as i64));
        if let Some(Value::String(scope)) = data.get("scope") {
            if !scope.trim().is_empty() {
                cur.insert(
                    "scopes".into(),
                    json!(scope.split_whitespace().collect::<Vec<_>>()),
                );
            }
        }
        full.insert("claudeAiOauth".into(), Value::Object(cur.clone()));
        let tmp = with_suffix(&self.credentials, ".cc-telemetry.tmp");
        // Claude Code keeps this file owner-only (0600 on Unix); the temp file
        // that replaces it is created that way, so the rename keeps it so.
        crate::util::write_new_private(&tmp, dumps(&Value::Object(full), false, false).as_bytes())
            .and_then(|_| std::fs::rename(&tmp, &self.credentials))
            .map_err(|_| Fail::Unexpected("OSError"))?;
        Ok(Some(cur))
    }

    fn read_subscription_cache(&self) -> Option<Map<String, Value>> {
        let text = std::fs::read_to_string(&self.subscription_cache).ok()?;
        match serde_json::from_str(&text).ok()? {
            Value::Object(m) => Some(m),
            _ => None,
        }
    }

    /// `read_subscription`: the plan and its state, asked at most every
    /// SUBSCRIPTION_EVERY_S. Never fails.
    pub fn read_subscription(&self, token: &str, now: Option<PyDateTime>) -> Option<Value> {
        let now = now.unwrap_or_else(utc_now);
        let cached = self.read_subscription_cache();
        let checked = cached
            .as_ref()
            .and_then(|c| c.get("checked_at"))
            .unwrap_or(&Value::Null);
        if let Some(checked) = py::fromisoformat(&py::py_str(checked)) {
            // A naive time can't be compared with an aware one (TypeError): ask again.
            if checked.offset_us.is_some() {
                if let (Some(a), Some(b)) = (now.to_utc(), checked.to_utc()) {
                    let age = (a - b).num_microseconds().map(|us| us as f64 / 1e6);
                    if age.is_some_and(|s| s < SUBSCRIPTION_EVERY_S) {
                        return cached.map(Value::Object);
                    }
                }
            }
        }
        let cached = cached.map(Value::Object);
        let profile = match self.get(PROFILE_URL, token) {
            Ok((200, p)) => p,
            Ok((status, _)) => {
                self.info(&format!("Plan usage: profile answered HTTP {status}"));
                return cached;
            }
            Err(Fail::Reach(e)) => {
                self.info(&format!("Plan usage: {e}"));
                return cached;
            }
            Err(Fail::Unexpected(kind)) => {
                self.warn(&format!("Plan usage: subscription check failed ({kind})"));
                return cached;
            }
        };
        let account = match self.get(ACCOUNT_URL, token) {
            Ok((200, a)) => Some(a),
            Ok(_) | Err(Fail::Reach(_)) => None,
            Err(Fail::Unexpected(kind)) => {
                self.warn(&format!("Plan usage: subscription check failed ({kind})"));
                return cached;
            }
        };
        let Some(sub) = parse_subscription(&profile, account.as_ref(), Some(now)) else {
            return cached;
        };
        if let Err(()) = write_atomic(&self.subscription_cache, ".tmp", &dumps(&sub, false, false))
        {
            self.warn("Plan usage: subscription check failed (OSError)");
            return cached;
        }
        Some(sub)
    }

    /// `last_reading()`: {at, result, signature, stored_timestamp} of the
    /// last reading any process took.
    pub fn last_reading(&self) -> Option<Map<String, Value>> {
        last_reading_at(&self.last_reading)
    }

    /// `remember(result, stored_timestamp, at)`.
    pub fn remember(&self, result: &Value, stored_timestamp: Option<&str>, at: Option<f64>) {
        remember_at(&self.last_reading, result, stored_timestamp, at)
    }

    /// `read_plan_usage(max_age_s)`: the current reading as the Python dict,
    /// or None (no login, offline, API changed...). One process asks at a
    /// time; a reading younger than `max_age_s` is reused.
    pub fn read(&self, max_age_s: f64) -> Option<Value> {
        let deadline = now_s() + TIMEOUT as f64 + 10.0;
        let stale = TIMEOUT as f64 * 3.0;
        let mut locked = acquire_lock(&self.read_lock, stale);
        while !locked && now_s() < deadline {
            // Another process is asking right now: wait for its answer.
            std::thread::sleep(Duration::from_millis(500));
            locked = acquire_lock(&self.read_lock, stale);
        }
        let out = self.read_locked(max_age_s);
        if locked {
            release_lock(&self.read_lock);
        }
        out
    }

    fn read_locked(&self, max_age_s: f64) -> Option<Value> {
        let prev = self.last_reading();
        if let Some(p) = &prev {
            let age = now_s() - p["at"].as_f64().unwrap_or(f64::NAN);
            if (0.0..max_age_s).contains(&age) {
                return p.get("result").cloned();
            }
        }
        self.set_status(None);
        let result = self.read_now()?;
        // Same values as before: the row that already holds them stays the one to mark as checked.
        let stored = prev.as_ref().and_then(|p| {
            let same = p.get("signature") == Some(&json!(reading_signature(&result)));
            let stored = p.get("stored_timestamp").filter(|v| truthy(v));
            if same {
                stored.and_then(Value::as_str)
            } else {
                None
            }
        });
        self.remember(&result, stored, None);
        Some(result)
    }

    fn read_now(&self) -> Option<Value> {
        match self.read_now_inner() {
            Ok(v) => v,
            Err(Fail::Reach(e)) => {
                self.info(&format!("Plan usage: {e}"));
                None
            }
            Err(Fail::Unexpected(kind)) => {
                self.warn(&format!("Plan usage: unexpected {kind}"));
                None
            }
        }
    }

    fn read_now_inner(&self) -> Result<Option<Value>, Fail> {
        let Some((mut oauth, place)) = self.load_login()? else {
            return Ok(None);
        };
        if expired(&oauth, None) {
            if place != "file" {
                return Ok(None); // Keychain logins are read-only for us
            }
            match self.refresh_login()? {
                Some(o) => oauth = o,
                None => return Ok(None),
            }
        }
        let token_value = oauth.get("accessToken").cloned().unwrap_or(Value::Null);
        let mut token = py::py_str(&token_value);
        let (mut status, mut data) = self.fetch_usage(&token)?;
        self.set_status(Some(status));
        if status == 401 && place == "file" {
            // Expiry time may be off; renew only if it really has expired.
            if let Some(renewed) = self.refresh_login()? {
                let new = renewed.get("accessToken").cloned().unwrap_or(Value::Null);
                if new != token_value {
                    token = py::py_str(&new);
                    (status, data) = self.fetch_usage(&token)?;
                    self.set_status(Some(status));
                }
            }
        }
        if status != 200 {
            self.info(&format!("Plan usage: Anthropic answered HTTP {status}"));
            return Ok(None);
        }
        let Some(mut result) = parse_usage(&data, None) else {
            return Ok(None);
        };
        if let Some(sub) = self.read_subscription(&token, None) {
            result["details"]
                .as_object_mut()
                .expect("parse_usage builds details")
                .insert("subscription".into(), sub);
        }
        Ok(Some(result))
    }

    /// `collector.collect_rate_limits` with this reader.
    pub fn collect_rate_limits(
        &self,
        claude_dir: Option<&Path>,
        plan_usage: bool,
    ) -> Option<Vec<RateLimit>> {
        if plan_usage {
            if let Some(r) = self.read(SHARE_S).as_ref().and_then(to_rate_limit) {
                return Some(vec![r]);
            }
        }
        let rows = statusline::latest_rate_limits(claude_dir);
        (!rows.is_empty()).then_some(rows)
    }
}

/// `_expired`: unknown expiry is not expired (just try it).
pub fn expired(oauth: &Map<String, Value>, now_ms: Option<f64>) -> bool {
    let Some(exp) = oauth.get("expiresAt").and_then(number) else {
        return false;
    };
    if exp <= 0.0 {
        return false;
    }
    now_ms.unwrap_or_else(|| now_s() * 1000.0) > exp + EXPIRY_GRACE_MS
}

/// Names a login without keeping its token: a short hash of the refresh token.
fn login_id(refresh: &Value) -> String {
    crate::util::sha256_hex(py::py_str(refresh).as_bytes())[..16].to_string()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn write_atomic(path: &Path, suffix: &str, text: &str) -> Result<(), ()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| ())?;
    }
    let tmp = with_suffix(path, suffix);
    std::fs::write(&tmp, text).map_err(|_| ())?;
    std::fs::rename(&tmp, path).map_err(|_| ())
}

/// `_acquire_lock(stale_s, path)`: create the lock file, removing one older
/// than `stale_s`. False when another process holds it.
pub fn acquire_lock(path: &Path, stale_s: f64) -> bool {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(m) = std::fs::metadata(path) {
        let age = m
            .modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        if age > stale_s {
            let _ = std::fs::remove_file(path);
        }
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .is_ok()
}

pub fn release_lock(path: &Path) {
    let _ = std::fs::remove_file(path);
}

// ---------------------------------------------------------------- parsing

/// `_iso`: an ISO time as UTC isoformat, None when it isn't one.
fn iso(v: Option<&Value>) -> Value {
    let Some(Value::String(s)) = v else {
        return Value::Null;
    };
    if s.is_empty() {
        return Value::Null;
    }
    py::fromisoformat(&s.replace('Z', "+00:00"))
        .and_then(|t| t.astimezone_utc())
        .map(|t| Value::String(t.isoformat()))
        .unwrap_or(Value::Null)
}

/// `_num`: int or float (not bool) as a float.
fn num(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Number(n)) => n.as_f64().map(Value::from).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn str_or_null(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) => Value::String(s.clone()),
        _ => Value::Null,
    }
}

/// `str(x or "")`.
fn str_or_empty(v: Option<&Value>) -> Value {
    match v {
        Some(v) if truthy(v) => Value::String(py::py_str(v)),
        _ => Value::String(String::new()),
    }
}

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

/// `x or []` iterated: only lists hold items here.
fn items(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn window(data: &Map<String, Value>, key: &str) -> (Value, Value) {
    let Some(w) = obj(data.get(key)) else {
        return (Value::Null, Value::Null);
    };
    let mut pct = num(w.get("utilization_precise"));
    if pct.is_null() {
        pct = num(w.get("utilization"));
    }
    (pct, iso(w.get("resets_at")))
}

fn display_name(scope: Option<&Map<String, Value>>, key: &str) -> Value {
    str_or_null(
        scope
            .and_then(|s| obj(s.get(key)))
            .and_then(|m| m.get("display_name")),
    )
}

fn limits(data: &Map<String, Value>) -> Value {
    let mut out = Vec::new();
    for item in items(data.get("limits")) {
        let Some(item) = item.as_object() else {
            continue;
        };
        let scope = obj(item.get("scope"));
        let mut pct = num(item.get("percent_precise"));
        if pct.is_null() {
            pct = num(item.get("percent"));
        }
        let mut m = Map::new();
        m.insert("kind".into(), str_or_empty(item.get("kind")));
        m.insert("group".into(), str_or_empty(item.get("group")));
        m.insert("percent".into(), pct);
        m.insert("severity".into(), str_or_null(item.get("severity")));
        m.insert("resets_at".into(), iso(item.get("resets_at")));
        m.insert("model".into(), display_name(scope, "model"));
        m.insert("surface".into(), display_name(scope, "surface"));
        m.insert(
            "is_active".into(),
            Value::Bool(item.get("is_active").is_some_and(truthy)),
        );
        out.push(Value::Object(m));
    }
    Value::Array(out)
}

fn breakdown(data: &Map<String, Value>) -> Value {
    let Some(b) = obj(data.get("seven_day_breakdown")) else {
        return Value::Null;
    };
    let mut rows = Vec::new();
    for r in items(b.get("rows")) {
        let Some(r) = r.as_object() else { continue };
        let Some(Value::String(name)) = r.get("display_name") else {
            continue;
        };
        let mut m = Map::new();
        m.insert("key".into(), str_or_empty(r.get("key")));
        m.insert("name".into(), Value::String(name.clone()));
        m.insert("percent".into(), num(r.get("percent")));
        m.insert("percent_of_limit".into(), num(r.get("percent_of_limit")));
        rows.push(Value::Object(m));
    }
    let mut m = Map::new();
    m.insert("window_started_at".into(), iso(b.get("window_started_at")));
    m.insert("rows".into(), Value::Array(rows));
    Value::Object(m)
}

fn extra(data: &Map<String, Value>) -> Value {
    let Some(e) = obj(data.get("extra_usage")) else {
        return Value::Null;
    };
    let mut m = Map::new();
    m.insert(
        "enabled".into(),
        Value::Bool(e.get("is_enabled").is_some_and(truthy)),
    );
    m.insert("utilization".into(), num(e.get("utilization")));
    m.insert("used_credits".into(), num(e.get("used_credits")));
    m.insert("monthly_limit".into(), num(e.get("monthly_limit")));
    m.insert("currency".into(), str_or_null(e.get("currency")));
    Value::Object(m)
}

/// `parse_usage`: the usage response as a RateLimit-shaped dict, keeping
/// only known fields. None when it has neither window.
pub fn parse_usage(data: &Value, now: Option<PyDateTime>) -> Option<Value> {
    let data = data.as_object()?;
    let (five, five_reset) = window(data, "five_hour");
    let (week, week_reset) = window(data, "seven_day");
    if five.is_null() && week.is_null() {
        return None;
    }
    let now = now.unwrap_or_else(utc_now);
    let mut details = Map::new();
    details.insert("limits".into(), limits(data));
    details.insert("breakdown".into(), breakdown(data));
    details.insert("extra_usage".into(), extra(data));
    let mut m = Map::new();
    m.insert("timestamp".into(), Value::String(iso_seconds(&now)));
    m.insert("window_5h_percent".into(), five);
    m.insert("window_1w_percent".into(), week);
    m.insert("session_cost_usd".into(), Value::Null);
    m.insert("session_duration_seconds".into(), Value::Null);
    m.insert("source".into(), json!("claude"));
    m.insert("five_hour_resets_at".into(), five_reset);
    m.insert("seven_day_resets_at".into(), week_reset);
    m.insert("details".into(), Value::Object(details));
    Some(Value::Object(m))
}

/// `_plan_label`: "Max 5x", "Pro", ... or None.
pub fn plan_label(org_type: &Value, tier: &Value) -> Option<String> {
    if let Value::String(t) = tier {
        // re.search(r"max_(\d+)x", tier)
        let mut rest = t.as_str();
        while let Some(i) = rest.find("max_") {
            let after = &rest[i + 4..];
            let n: String = after.chars().take_while(char::is_ascii_digit).collect();
            if !n.is_empty() && after[n.len()..].starts_with('x') {
                return Some(format!("Max {n}x"));
            }
            rest = &rest[i + 1..];
        }
    }
    match org_type.as_str()? {
        "claude_pro" => Some("Pro".into()),
        "claude_max" => Some("Max".into()),
        "claude_team" => Some("Team".into()),
        "claude_enterprise" => Some("Enterprise".into()),
        _ => None,
    }
}

/// `_str`: a non-empty string or None.
fn nonempty(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Value::String(s.clone()),
        _ => Value::Null,
    }
}

/// `parse_subscription`: the plan and its state. Keeps no names, emails or ids.
pub fn parse_subscription(
    profile: &Value,
    account: Option<&Value>,
    now: Option<PyDateTime>,
) -> Option<Value> {
    let org = obj(profile.as_object()?.get("organization"))?;
    let (mut billing_issue, mut paused) = (Value::Null, Value::Null);
    if let Some(Value::Object(account)) = account {
        for m in items(account.get("memberships")) {
            let Some(o) = obj(m.as_object().and_then(|m| m.get("organization"))) else {
                continue;
            };
            let uuid = org.get("uuid");
            if uuid.is_some_and(truthy) && o.get("uuid") == uuid {
                billing_issue = Value::Bool(o.get("billing_issue").is_some_and(truthy));
                paused = Value::Bool(o.get("subscription_pause").is_some_and(truthy));
            }
        }
    }
    let now = now.unwrap_or_else(utc_now);
    let null = Value::Null;
    let label = plan_label(
        org.get("organization_type").unwrap_or(&null),
        org.get("rate_limit_tier").unwrap_or(&null),
    );
    let mut m = Map::new();
    m.insert(
        "plan".into(),
        label.map(Value::String).unwrap_or(Value::Null),
    );
    m.insert(
        "organization_type".into(),
        nonempty(org.get("organization_type")),
    );
    m.insert(
        "rate_limit_tier".into(),
        nonempty(org.get("rate_limit_tier")),
    );
    m.insert("billing_type".into(), nonempty(org.get("billing_type")));
    m.insert("status".into(), nonempty(org.get("subscription_status")));
    m.insert("started_at".into(), iso(org.get("subscription_created_at")));
    m.insert("billing_issue".into(), billing_issue);
    m.insert("paused".into(), paused);
    m.insert("checked_at".into(), Value::String(iso_seconds(&now)));
    Some(Value::Object(m))
}

/// `_minute`: an ISO time to the nearest minute (reset times come back a few
/// ms apart). A string that isn't one is kept as is.
fn minute(v: Option<&Value>) -> Value {
    let Some(Value::String(s)) = v else {
        return Value::Null;
    };
    let Some(mut t) = py::fromisoformat(&s.replace('Z', "+00:00")) else {
        return Value::String(s.clone());
    };
    let up = t.naive.second() >= 30;
    t.naive = t
        .naive
        .with_second(0)
        .and_then(|n| n.with_nanosecond(0))
        .expect("valid");
    if up {
        t.naive += chrono::Duration::minutes(1);
    }
    Value::String(t.isoformat())
}

/// `reading_signature`: what the dashboard shows of a reading, as a short
/// hash. Equal means nothing changed. Same hash as the Python agent.
pub fn reading_signature(reading: &Value) -> String {
    let pct = |v: Option<&Value>| match num(v) {
        Value::Null => Value::Null,
        n => Value::from(py::round1(n.as_f64().unwrap_or(0.0))),
    };
    let empty = Map::new();
    let as_map = |v: Option<&Value>| -> Map<String, Value> {
        match v {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        }
    };
    let r = reading.as_object().unwrap_or(&empty);
    let d = as_map(r.get("details"));
    let sub = as_map(d.get("subscription"));
    let null = Value::Null;
    let g = |m: &Map<String, Value>, k: &str| m.get(k).cloned().unwrap_or(Value::Null);

    let mut limits: Vec<Value> = items(d.get("limits"))
        .iter()
        .filter_map(Value::as_object)
        .map(|x| {
            json!([
                py::py_str(x.get("kind").unwrap_or(&null)),
                py::py_str(x.get("model").unwrap_or(&null)),
                py::py_str(x.get("surface").unwrap_or(&null)),
                pct(x.get("percent")),
                minute(x.get("resets_at")),
                g(x, "is_active"),
                g(x, "severity"),
            ])
        })
        .collect();
    limits.sort_by_cached_key(|v| dumps(v, false, false));
    let breakdown: Vec<Value> = items(as_map(d.get("breakdown")).get("rows"))
        .iter()
        .filter_map(Value::as_object)
        .map(|x| {
            json!([
                g(x, "key"),
                pct(x.get("percent")),
                pct(x.get("percent_of_limit"))
            ])
        })
        .collect();
    let key = json!({
        "5h": pct(r.get("window_5h_percent")),
        "1w": pct(r.get("window_1w_percent")),
        "5h_reset": minute(r.get("five_hour_resets_at")),
        "1w_reset": minute(r.get("seven_day_resets_at")),
        "limits": limits,
        "breakdown": breakdown,
        "extra": g(&as_map(d.get("extra_usage")), "enabled"),
        "plan": [g(&sub, "plan"), g(&sub, "status"), g(&sub, "billing_issue"), g(&sub, "paused")],
    });
    crate::util::sha256_hex(dumps(&key, true, false).as_bytes())[..16].to_string()
}

// ---------------------------------------------------------------- the shared reading

pub(crate) fn last_reading_at(path: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    let Value::Object(r) = serde_json::from_str(&text).ok()? else {
        return None;
    };
    (r.get("result").is_some_and(Value::is_object) && r.get("at").and_then(number).is_some())
        .then_some(r)
}

pub(crate) fn remember_at(
    path: &Path,
    result: &Value,
    stored_timestamp: Option<&str>,
    at: Option<f64>,
) {
    let stored = match stored_timestamp {
        Some(s) if !s.is_empty() => Value::String(s.into()),
        _ => result.get("timestamp").cloned().unwrap_or(Value::Null),
    };
    let mut m = Map::new();
    m.insert("at".into(), Value::from(at.unwrap_or_else(now_s)));
    m.insert("result".into(), result.clone());
    m.insert("signature".into(), json!(reading_signature(result)));
    m.insert("stored_timestamp".into(), stored);
    let _ = write_atomic(path, ".tmp", &dumps(&Value::Object(m), false, false));
}

/// `plan_usage.last_reading()` from the shared file.
pub fn last_reading() -> Option<Map<String, Value>> {
    PlanUsage::new().last_reading()
}

/// When Anthropic refused this computer's Claude login, if it did
/// (`PlanUsage::login_refused_at`).
pub fn login_refused_at() -> Option<f64> {
    PlanUsage::new().login_refused_at()
}

/// `plan_usage.remember(...)` into the shared file.
pub fn remember(result: &Value, stored_timestamp: Option<&str>, at: Option<f64>) {
    PlanUsage::new().remember(result, stored_timestamp, at)
}

/// The reading as a `rate_limits` record.
pub fn to_rate_limit(v: &Value) -> Option<RateLimit> {
    serde_json::from_value(v.clone()).ok()
}

/// `read_plan_usage(max_age_s)` as the Python dict (the watcher compares and
/// hashes it). Sets `last_status()`.
pub fn read_plan_usage_value(max_age_s: f64) -> Option<Value> {
    let p = PlanUsage::new();
    p.set_status(last_status());
    let r = p.read(max_age_s);
    set_last_status(p.last_status());
    r
}

/// `read_plan_usage(max_age_s)`: the current reading, shared between
/// processes for `max_age_s` seconds.
pub fn read_plan_usage(max_age_s: f64) -> Option<RateLimit> {
    read_plan_usage_value(max_age_s)
        .as_ref()
        .and_then(to_rate_limit)
}

/// `collect_rate_limits`: Claude's usage source first (when `plan_usage`),
/// else the last reading the status line logged. None when there is no data.
pub fn collect_rate_limits(claude_dir: &Path, plan_usage: bool) -> Option<Vec<RateLimit>> {
    let dir = (!claude_dir.as_os_str().is_empty()).then_some(claude_dir);
    let p = PlanUsage::new();
    p.set_status(last_status());
    let r = p.collect_rate_limits(dir, plan_usage);
    set_last_status(p.last_status());
    r
}

/// A percent as Python prints a float (`12.0`, `12.5`).
pub fn fmt_percent(v: f64) -> String {
    py::float_repr(v)
}

// ---------------------------------------------------------------- the outside world

fn http_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(TIMEOUT))
            .timeout(Duration::from_secs(TIMEOUT))
            .build()
    })
}

fn parse_body(text: &str) -> Option<Value> {
    serde_json::from_str(if text.is_empty() { "null" } else { text }).ok()
}

/// `_http_json` over ureq. The error names Python's exception types; it never
/// carries the URL, a header or the body.
fn real_http(req: &HttpRequest) -> Result<(u16, Value), Fail> {
    let reach = |kind: &str| Fail::Reach(format!("could not reach Anthropic ({kind})"));
    let mut r = http_agent().request(req.method, &req.url);
    for (k, v) in &req.headers {
        r = r.set(k, v);
    }
    let res = match &req.body {
        Some(b) => r.send_string(&dumps(b, false, false)),
        None => r.call(),
    };
    match res {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.into_string().map_err(|_| reach("OSError"))?;
            let body = parse_body(&text).ok_or_else(|| reach("JSONDecodeError"))?;
            Ok((status, body))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp
                .into_string()
                .ok()
                .and_then(|t| parse_body(&t))
                .unwrap_or(Value::Null);
            Ok((code, body))
        }
        Err(ureq::Error::Transport(t)) => {
            let timeout = t.kind() == ureq::ErrorKind::Io
                && t.message().is_some_and(|m| m.contains("timed out"));
            Err(reach(if timeout { "TimeoutError" } else { "URLError" }))
        }
    }
}

/// `_read_keychain`: Claude Code's login from the macOS Keychain, read-only.
fn read_keychain() -> Option<Value> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    use std::io::Read;
    use std::process::{Command, Stdio};
    // By full path, so no other `security` earlier on PATH answers instead.
    let mut child = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    if !status.success() {
        return None;
    }
    serde_json::from_str(&out).ok()
}

#[cfg(test)]
pub(crate) mod tests;
