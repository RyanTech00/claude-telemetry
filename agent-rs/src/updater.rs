//! Updating the agent when asked from Telegram or the dashboard (port of
//! `updater.py`), and by hand with `cc-telemetry update`.
//!
//! A request is a row in `agent_updates` (migration 009) for this machine with
//! the version to install. The daemon looks for one every minute. It only ever
//! installs that exact version of cc-telemetry, and only if it is newer than
//! the running one: the row carries a version number, never a URL or a
//! command. Then it writes back the result, replies on Telegram when the
//! request came from there, and the daemon restarts itself on the new binary.
//!
//! How the new version gets installed depends on how this binary was
//! installed (see `install.rs`): from a PyPI wheel, with that Python's
//! `pip install --upgrade cc-telemetry==X`; otherwise from the GitHub release
//! `vX`, checked against its `SHA256SUMS`.
//!
//! Turn it off with `"features": {"remote_update": false}` in the agent config.

mod install;
pub mod signing;
#[cfg(test)]
mod tests;

pub use install::{
    cleanup_old_binaries, exe_dir, for_this_binary, parse_sha256sums, pip_command, target_triples,
    Attempt, Installer, Method, PipInstaller, ReleaseInstaller,
};

use crate::config::Config;
use crate::supabase::{eq, Filter, Supabase};
use crate::util::VERSION;
use serde_json::{json, Map, Value};

pub const PACKAGE: &str = "cc-telemetry";
pub const REPO: &str = "RyanTech00/claude-telemetry";

/// The two PostgREST calls the updater needs, so tests can use a fake table.
pub trait Db {
    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String>;
    fn update(&self, table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String>;
}

impl Db for Supabase {
    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
        Supabase::select(self, table, query)
    }
    fn update(&self, table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String> {
        Supabase::update(self, table, patch, filters)
    }
}

/// The HTTP calls the updater makes (Telegram, GitHub), injectable for tests.
pub trait Net {
    /// POST a JSON body; the HTTP status.
    fn post_json(&self, url: &str, body: &Value) -> Result<u16, String>;
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String>;
    fn get_json(&self, url: &str) -> Result<Value, String>;
}

/// The real network.
pub struct Web;

impl Net for Web {
    fn post_json(&self, url: &str, body: &Value) -> Result<u16, String> {
        // The URL can carry a bot token: no redirects.
        crate::http::request("POST", url, &[], Some(body)).map(|r| r.status)
    }
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        crate::http::get_bytes(url, &[])
    }
    fn get_json(&self, url: &str) -> Result<Value, String> {
        // GitHub's public API, no secret sent: redirects are fine.
        let r = crate::http::request_public(
            "GET",
            url,
            &[
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
            ],
            None,
        )?;
        if !r.ok() {
            return Err(format!("HTTP {}", r.status));
        }
        r.json().ok_or_else(|| "invalid JSON".to_string())
    }
}

/// Log through the shared log file (and, in tests, a capture buffer).
fn log(level: &str, msg: &str) {
    #[cfg(test)]
    tests::capture(level, msg);
    crate::logging::write(level, msg);
}

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

/// `VERSION_RE = ^\d{1,4}\.\d{1,4}\.\d{1,4}$` (ASCII digits only).
pub fn is_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

pub fn parse_version(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|x| x.parse::<u64>().ok()).collect()
}

/// Numeric comparison: `0.10.0` is newer than `0.9.9`.
pub fn is_newer(target: &str, current: &str) -> bool {
    match (parse_version(target), parse_version(current)) {
        (Some(t), Some(c)) => t > c,
        _ => false,
    }
}

/// Python's `repr()` of a string, for the "Ignored: '...'" message.
fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

// ---------------------------------------------------------------------------
// Version report and the agent_updates rows
// ---------------------------------------------------------------------------

/// Tell the dashboard which agent version runs here (needs migration 009).
pub fn report_version(db: &Supabase, machine_id: &str) {
    report_version_to(db, machine_id)
}

pub fn report_version_to(db: &dyn Db, machine_id: &str) {
    if let Err(e) = db.update(
        "machines",
        &json!({"agent_version": VERSION}),
        &[("id", eq(machine_id))],
    ) {
        // Column missing before migration 009.
        log("DEBUG", &format!("Could not report the agent version: {e}"));
    }
}

/// The oldest pending request for this machine.
pub fn pending_request(db: &dyn Db, machine_id: &str) -> Option<Map<String, Value>> {
    let rows = db.select(
        "agent_updates",
        &[
            ("select", "*".to_string()),
            ("machine_id", eq(machine_id)),
            ("status", eq("pending")),
            ("order", "requested_at.asc".to_string()),
            ("limit", "1".to_string()),
        ],
    );
    match rows {
        Ok(Value::Array(rows)) => rows.into_iter().next().and_then(|r| match r {
            Value::Object(m) => Some(m),
            _ => None,
        }),
        Ok(_) => None,
        Err(e) => {
            // Table missing before migration 009, or offline.
            log(
                "DEBUG",
                &format!("Could not check for update requests: {e}"),
            );
            None
        }
    }
}

fn id_filter(row_id: &Value) -> String {
    eq(&value_text(row_id))
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn finish(db: &dyn Db, row_id: &Value, status: &str, message: &str) -> Result<(), String> {
    let message: String = message.chars().take(500).collect();
    db.update(
        "agent_updates",
        &json!({"status": status, "finished_at": crate::util::now_iso(), "message": message}),
        &[("id", id_filter(row_id))],
    )
    .map(|_| ())
}

/// pending -> running, only if nobody else did it first.
fn claim(db: &dyn Db, row_id: &Value) -> Result<bool, String> {
    let res = db.update(
        "agent_updates",
        &json!({"status": "running", "started_at": crate::util::now_iso()}),
        &[("id", id_filter(row_id)), ("status", eq("pending"))],
    )?;
    Ok(match res {
        Value::Array(a) => !a.is_empty(),
        Value::Null => false,
        Value::Object(m) => !m.is_empty(),
        _ => true,
    })
}

/// `int(x)` for ids that may arrive as numbers or strings.
fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// Telegram
// ---------------------------------------------------------------------------

fn telegram_config(db: &dyn Db, user_id: Option<&Value>) -> Option<Map<String, Value>> {
    let user_id = user_id.filter(|v| truthy(Some(v)))?;
    let rows = db
        .select(
            "user_preferences",
            &[
                ("select", "telegram".to_string()),
                ("user_id", eq(&value_text(user_id))),
                ("limit", "1".to_string()),
            ],
        )
        .ok()?;
    let cfg = rows.get(0)?.get("telegram")?.as_object()?.clone();
    let has_token = truthy(cfg.get("bot_token"));
    let has_chat = cfg.get("chat_id").is_some_and(|v| !v.is_null());
    (has_token && has_chat).then_some(cfg)
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Reply under the message whose button asked for this update.
pub fn notify_telegram(
    db: &dyn Db,
    net: &dyn Net,
    row: &Map<String, Value>,
    machine_name: &str,
    ok: bool,
    message: &str,
) {
    let Some(row_chat) = row.get("telegram_chat_id").filter(|v| !v.is_null()) else {
        return;
    };
    let Some(cfg) = telegram_config(db, row.get("requested_by")) else {
        return;
    };
    let (Some(cfg_chat), Some(row_chat)) = (cfg.get("chat_id").and_then(as_int), as_int(row_chat))
    else {
        return;
    };
    if cfg_chat != row_chat {
        return;
    }
    let head = if ok {
        format!("✅ <b>{}</b>: ", escape_html(machine_name))
    } else {
        format!("❌ <b>{}</b>: ", escape_html(machine_name))
    };
    let mut body = json!({
        "chat_id": cfg["chat_id"],
        "text": head + &escape_html(message),
        "parse_mode": "HTML",
        "disable_web_page_preview": true,
    });
    if truthy(row.get("telegram_message_id")) {
        if let Some(mid) = row.get("telegram_message_id").and_then(as_int) {
            body["reply_parameters"] =
                json!({"message_id": mid, "allow_sending_without_reply": true});
        }
    }
    let token = value_text(&cfg["bot_token"]);
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    // Never log the URL or the transport's message: the URL holds the bot token.
    match net.post_json(&url, &body) {
        Ok(s) if (200..300).contains(&s) => {}
        Ok(s) => log(
            "WARNING",
            &format!("Could not reply on Telegram (HTTP {s})"),
        ),
        Err(_) => log("WARNING", "Could not reply on Telegram (connection error)"),
    }
}

// ---------------------------------------------------------------------------
// Applying a request
// ---------------------------------------------------------------------------

fn tail(text: &str, lines: usize) -> String {
    let kept: Vec<&str> = text
        .trim()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    kept[kept.len().saturating_sub(lines)..].join("\n")
}

/// Apply one update request. `Ok(true)` when a new version was installed
/// (restart now). Database errors come back as `Err`.
pub fn handle_request(
    db: &dyn Db,
    net: &dyn Net,
    installer: &dyn Installer,
    row: &Map<String, Value>,
    machine_name: &str,
) -> Result<bool, String> {
    let id = row.get("id").cloned().unwrap_or(Value::Null);
    let target = match row.get("target_version") {
        None | Some(Value::Null) => String::new(),
        Some(v) => value_text(v),
    };
    if !is_version(&target) {
        finish(
            db,
            &id,
            "failed",
            &format!("Ignored: {} is not a version number.", py_repr(&target)),
        )?;
        return Ok(false);
    }
    if !is_newer(&target, VERSION) {
        let msg = format!("already on {VERSION}, nothing to do.");
        finish(db, &id, "done", &msg)?;
        notify_telegram(db, net, row, machine_name, true, &msg);
        return Ok(false);
    }
    if !claim(db, &id)? {
        return Ok(false);
    }

    let via = row
        .get("requested_via")
        .filter(|v| !v.is_null())
        .map(value_text)
        .unwrap_or_else(|| "None".into());
    log(
        "INFO",
        &format!("Updating cc-telemetry {VERSION} -> {target} (requested from {via})"),
    );
    let method = installer.method();
    let a = installer.install(&target);

    let now = if a.ok { a.installed.clone() } else { None };
    if a.ok && now.as_deref() == Some(target.as_str()) {
        let msg =
            format!("updated from {VERSION} to {target}. The agent restarted on the new version.");
        finish(db, &id, "done", &msg)?;
        notify_telegram(db, net, row, machine_name, true, &msg);
        log("INFO", &format!("Update to {target} installed"));
        return Ok(true);
    }

    let detail = tail(&a.detail, 4);
    let msg = if a.ok {
        format!(
            "update to {target} failed: {} finished, but version {} is installed.",
            method.tool(),
            now.as_deref().unwrap_or("unknown")
        )
    } else if detail.is_empty() {
        format!(
            "update to {target} failed. {} did not install it.",
            method.tool()
        )
    } else {
        format!("update to {target} failed. {detail}")
    };
    finish(db, &id, "failed", &msg)?;
    notify_telegram(
        db,
        net,
        row,
        machine_name,
        false,
        &format!("{msg} {}", method.manual_hint()),
    );
    log("WARNING", &format!("Update to {target} failed: {msg}"));
    Ok(false)
}

/// Look for an update request for this machine and apply it. True means:
/// restart now.
pub fn check_and_update(config: &Config) -> bool {
    check_and_update_with(
        config,
        || Supabase::from_config(config).map(|s| Box::new(s) as Box<dyn Db>),
        &Web,
        for_this_binary,
    )
}

/// `check_and_update` with the database, network and installer injected.
/// The installer is only built when there is a request to apply.
pub fn check_and_update_with(
    config: &Config,
    connect: impl FnOnce() -> Result<Box<dyn Db>, String>,
    net: &dyn Net,
    installer: impl FnOnce() -> Box<dyn Installer>,
) -> bool {
    if !config.feature_on("remote_update", true) {
        return false;
    }
    let Ok(machine_id) = config.machine_id() else {
        log("DEBUG", "Update check skipped: no machine_id");
        return false;
    };
    let db = match connect() {
        Ok(db) => db,
        Err(e) => {
            log("DEBUG", &format!("Update check skipped: {e}"));
            return false;
        }
    };
    let Some(row) = pending_request(db.as_ref(), machine_id) else {
        return false;
    };
    let name = config
        .str("machine_name")
        .filter(|s| !s.is_empty())
        .unwrap_or("this PC")
        .to_string();
    let installer = installer();
    match handle_request(db.as_ref(), net, installer.as_ref(), &row, &name) {
        Ok(restart) => restart,
        Err(e) => {
            let id = row.get("id").cloned().unwrap_or(Value::Null);
            log(
                "WARNING",
                &format!("Update request {} failed: {e}", value_text(&id)),
            );
            let _ = finish(
                db.as_ref(),
                &id,
                "failed",
                &format!("The agent hit an error ({e})."),
            );
            false
        }
    }
}

/// Start the daemon again on the newly installed binary. Never returns.
///
/// Windows: a new detached daemon (the windowless twin when it is there),
/// then this process exits. Elsewhere: exec in place, so systemd / launchd
/// keep tracking the same process id.
pub fn restart_daemon(interval_minutes: u64, verbose: bool) -> ! {
    let interval = interval_minutes.to_string();
    let mut args = vec!["daemon", "--interval", interval.as_str()];
    if verbose {
        args.push("--verbose");
    }
    let dir = exe_dir();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let exe = install::installed_exe(&dir, false);
        let e = std::process::Command::new(&exe).args(&args).exec();
        log(
            "ERROR",
            &format!("Could not restart the daemon in place: {e}"),
        );
    }
    let exe = install::installed_exe(&dir, true);
    if let Err(e) = crate::util::spawn_detached(&exe, &args) {
        log("ERROR", &format!("Could not restart the daemon: {e}"));
        std::process::exit(1);
    }
    std::process::exit(0)
}

/// A program file that replaced the running one is ready to start: there,
/// not empty, and no update is still staging files next to it.
pub fn install_looks_complete(path: &std::path::Path) -> bool {
    let big_enough = std::fs::metadata(path).is_ok_and(|m| m.len() > 0);
    let staging = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .is_some_and(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("cc-telemetry") && (n.ends_with(".new") || n.ends_with(".new.exe"))
            })
        });
    big_enough && !staging
}

// ---------------------------------------------------------------------------
// cc-telemetry update [--check] [--version X]
// ---------------------------------------------------------------------------

pub fn latest_url() -> String {
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

/// The newest release's version (`tag_name` without its `v`).
pub fn latest_version(net: &dyn Net) -> Result<String, String> {
    let v = net
        .get_json(&latest_url())
        .map_err(|e| format!("Could not ask GitHub for the latest release: {e}"))?;
    let tag = v
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or("GitHub's answer has no tag_name")?;
    let ver = tag.strip_prefix('v').unwrap_or(tag);
    if is_version(ver) {
        Ok(ver.to_string())
    } else {
        Err(format!("the latest release tag {tag:?} is not a version"))
    }
}

pub fn cmd_update(args: &[String]) -> i32 {
    let a = match crate::util::Args::parse(args, &["--version"], &[]) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let bad = a.unknown(&["--check", "--version"]);
    if !bad.is_empty() || !a.positional.is_empty() {
        eprintln!("Usage: cc-telemetry update [--check] [--version X]");
        return 2;
    }
    cleanup_old_binaries(&exe_dir());
    let installer = for_this_binary();
    println!("cc-telemetry {VERSION} ({})", installer.describe());

    let explicit = a.value("--version");
    let target = match explicit {
        Some(v) => {
            let v = v.strip_prefix('v').unwrap_or(v);
            if !is_version(v) {
                eprintln!(
                    "Error: {} is not a version number (like 1.2.3).",
                    py_repr(v)
                );
                return 2;
            }
            v.to_string()
        }
        None => match latest_version(&Web) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Error: {e}");
                return 1;
            }
        },
    };

    if a.flag("--check") {
        if is_newer(&target, VERSION) {
            println!(
                "Update available: {VERSION} -> {target}. Run 'cc-telemetry update' to install it."
            );
        } else if explicit.is_some() {
            println!("{target} is not newer than {VERSION}.");
        } else {
            println!("Up to date (latest release: {target}).");
        }
        return 0;
    }
    if target == VERSION || (explicit.is_none() && !is_newer(&target, VERSION)) {
        println!("Already on {VERSION}, nothing to do.");
        return 0;
    }

    println!("Installing {target}...");
    let r = installer.install(&target);
    if r.ok && r.installed.as_deref() == Some(target.as_str()) {
        println!("Updated from {VERSION} to {target}.");
        println!(
            "A running daemon switches to it within two minutes (or at the next update check)."
        );
        return 0;
    }
    let detail = tail(&r.detail, 4);
    if r.ok {
        eprintln!(
            "Update to {target} failed: {} finished, but version {} is installed.",
            installer.method().tool(),
            r.installed.as_deref().unwrap_or("unknown")
        );
    } else if detail.is_empty() {
        eprintln!("Update to {target} failed.");
    } else {
        eprintln!("Update to {target} failed. {detail}");
    }
    1
}
