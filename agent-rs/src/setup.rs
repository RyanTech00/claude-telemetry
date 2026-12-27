//! setup, uninstall, status and local (port of `cli.py`), and the old
//! `claude_tracker` -> `claude_telemetry` migration every command ran first.

use crate::claude_settings::{self as cs, ClaudePaths, StatuslineResult};
use crate::config::{self, Config};
use crate::util::{self, Args};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::Path;

// ---------------------------------------------------------------------------
// Small helpers shared with service.rs / doctor.rs
// ---------------------------------------------------------------------------

/// A config value as Python's `str()` printed it; `default` when the key is missing.
pub fn py_str(v: Option<&Value>, default: &str) -> String {
    match v {
        None => default.to_string(),
        Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(other) => other.to_string(),
    }
}

/// `  <source:20> <timestamp or never>` for each `last_sync` entry.
pub fn print_last_sync(c: &Config) {
    if let Some(Value::Object(m)) = c.get("last_sync") {
        for (source, ts) in m {
            let ts = match ts {
                Value::String(s) if !s.is_empty() => s.clone(),
                Value::Null | Value::String(_) | Value::Bool(false) => "never".into(),
                other => other.to_string(),
            };
            println!("  {source:20} {ts}");
        }
    }
}

/// `1234567` -> `1,234,567`.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn parse(
    args: &[String],
    with_value: &[&str],
    flags: &[&str],
    aliases: &[(&str, &str)],
) -> Result<Args, i32> {
    let a = Args::parse(args, with_value, aliases).map_err(|e| {
        eprintln!("Error: {e}");
        2
    })?;
    let known: Vec<&str> = with_value.iter().chain(flags).copied().collect();
    if let Some(u) = a.unknown(&known).first() {
        eprintln!("Error: No such option: {u}");
        return Err(2);
    }
    if let Some(p) = a.positional.first() {
        eprintln!("Error: Got unexpected extra argument ({p})");
        return Err(2);
    }
    Ok(a)
}

// ---------------------------------------------------------------------------
// Prompts (click.prompt / click.confirm)
// ---------------------------------------------------------------------------

/// Raised as click's Abort on end of input.
struct Aborted;

fn read_line() -> Result<String, Aborted> {
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().lock().read_line(&mut s) {
        Ok(0) | Err(_) => Err(Aborted),
        Ok(_) => Ok(s.trim_end_matches(['\r', '\n']).to_string()),
    }
}

/// `Label [default]: `; empty input takes the default, none means ask again.
fn prompt(label: &str, default: Option<&str>) -> Result<String, Aborted> {
    let default = default.filter(|d| !d.is_empty());
    loop {
        match default {
            Some(d) => print!("{label} [{d}]: "),
            None => print!("{label}: "),
        }
        let v = read_line()?;
        let v = v.trim();
        if !v.is_empty() {
            return Ok(v.to_string());
        }
        if let Some(d) = default {
            return Ok(d.to_string());
        }
    }
}

/// Like `prompt`, without echo and without ever showing the current value.
/// None: keep the current one.
fn prompt_secret(label: &str, has_current: bool) -> Result<Option<String>, Aborted> {
    loop {
        if has_current {
            print!("{label} [keep current]: ");
        } else {
            print!("{label}: ");
        }
        let v = read_hidden()?;
        let v = v.trim();
        if !v.is_empty() {
            return Ok(Some(v.to_string()));
        }
        if has_current {
            return Ok(None);
        }
    }
}

/// A line read with the terminal's echo off (when stdin is a terminal).
fn read_hidden() -> Result<String, Aborted> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return read_line();
    }
    let _guard = EchoOff::new();
    let r = read_line();
    println!();
    r
}

struct EchoOff {
    #[cfg(windows)]
    restore: Option<(windows_sys::Win32::Foundation::HANDLE, u32)>,
}

impl EchoOff {
    #[cfg(windows)]
    fn new() -> EchoOff {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
        };
        // SAFETY: plain console API calls on this process's stdin handle.
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(h, &mut mode) != 0
                && SetConsoleMode(h, mode & !ENABLE_ECHO_INPUT) != 0
            {
                return EchoOff {
                    restore: Some((h, mode)),
                };
            }
        }
        EchoOff { restore: None }
    }

    #[cfg(not(windows))]
    fn new() -> EchoOff {
        let _ = std::process::Command::new("stty")
            .arg("-echo")
            .stdin(std::process::Stdio::inherit())
            .status();
        EchoOff {}
    }
}

impl Drop for EchoOff {
    #[cfg(windows)]
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        if let Some((h, mode)) = self.restore {
            // SAFETY: restores the mode read from the same handle.
            unsafe { SetConsoleMode(h, mode) };
        }
    }

    #[cfg(not(windows))]
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty")
            .arg("echo")
            .stdin(std::process::Stdio::inherit())
            .status();
    }
}

/// `Label [Y/n]: ` / `Label [y/N]: `.
fn confirm(label: &str, default: bool) -> Result<bool, Aborted> {
    loop {
        print!("{label} [{}]: ", if default { "Y/n" } else { "y/N" });
        let v = read_line()?.trim().to_ascii_lowercase();
        match v.as_str() {
            "" => return Ok(default),
            "y" | "yes" | "t" | "true" | "1" => return Ok(true),
            "n" | "no" | "f" | "false" | "0" => return Ok(false),
            _ => println!("Error: invalid input"),
        }
    }
}

fn aborted() -> i32 {
    eprintln!("\nAborted!");
    1
}

// ---------------------------------------------------------------------------
// setup
// ---------------------------------------------------------------------------

/// `DEFAULT_CONFIG` of config.py.
fn default_config(claude_dir: &Path) -> Map<String, Value> {
    let v = json!({
        "machine_id": null,
        "machine_name": null,
        "supabase_url": null,
        "supabase_service_key": null,
        "api_key": null,
        "claude_data_dir": claude_dir.to_string_lossy(),
        "sync_interval_minutes": 15,
        "last_sync": {"daily_usage": null, "sessions": null, "rate_limits": null, "stats_extra": null},
        "features": {},
    });
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

/// `generate_api_key()`: `ct_` + 32 hex digits.
pub fn generate_api_key() -> String {
    format!("ct_{}", util::uuid4().replace('-', ""))
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => true,
    }
}

/// The config `setup` starts from: the existing one (its keys kept), with
/// the defaults filled in; machine id, API key, `last_sync` and `features`
/// carried over only when there was a machine id, as before.
fn base_config(existing: Option<&Config>, claude_dir: &Path) -> Map<String, Value> {
    let defaults = default_config(claude_dir);
    let Some(ex) = existing.filter(|e| truthy(e.get("machine_id"))) else {
        let mut m = existing.map(|e| e.raw().clone()).unwrap_or_default();
        for k in ["machine_id", "api_key"] {
            m.insert(k.into(), Value::Null);
        }
        for (k, v) in defaults {
            if k == "last_sync" || k == "features" || !m.contains_key(&k) {
                m.insert(k, v);
            }
        }
        return m;
    };
    let mut m = ex.raw().clone();
    for (k, v) in defaults {
        let replace = match k.as_str() {
            "last_sync" => !truthy(m.get("last_sync")) || !m["last_sync"].is_object(),
            "features" => !m.get("features").is_some_and(Value::is_object),
            _ => !m.contains_key(&k),
        };
        if replace {
            m.insert(k, v);
        }
    }
    if !truthy(m.get("api_key")) {
        m.insert("api_key".into(), json!(generate_api_key()));
    }
    m
}

/// `setup --non-interactive --dashboard` reads the machine's key from here when
/// `--api-key` is not given.
pub const MACHINE_KEY_ENV: &str = "CC_TELEMETRY_MACHINE_KEY";

/// Point the config at the dashboard with this machine's own key. The service
/// key goes, and so does `last_sync` when it is another machine's: the new one
/// has nothing stored yet.
fn use_dashboard(m: &mut Map<String, Value>, origin: &str, id: &str, key: &str) {
    let id = id.trim().to_ascii_lowercase();
    if m.get("machine_id").and_then(Value::as_str) != Some(id.as_str()) {
        m.insert("last_sync".into(), json!({}));
    }
    m.insert("machine_id".into(), json!(id));
    m.insert("api_key".into(), json!(key.trim()));
    m.insert("dashboard_url".into(), json!(origin));
    m.remove("supabase_service_key");
    m.remove("supabase_url");
}

/// The setup code from the dashboard's Deploy page: all `setup` needs, so it
/// asks nothing. In the environment and not on the command line, where other
/// programs on the machine could see the key.
pub const SETUP_CODE_ENV: &str = "CC_TELEMETRY_SETUP";

/// `<machine key>:<machine id>@<dashboard address>`
#[derive(Debug, PartialEq)]
struct SetupCode {
    key: String,
    id: String,
    origin: String,
}

fn parse_code(code: &str) -> Option<SetupCode> {
    let (who, url) = code.trim().split_once('@')?;
    let (key, id) = who.split_once(':')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    };
    if !plain(key) || !plain(id) {
        return None;
    }
    Some(SetupCode {
        key: key.into(),
        id: id.into(),
        origin: crate::supabase::dashboard_origin(url)?,
    })
}

const BAD_CODE: &str =
    "that setup code isn't complete. Copy the command again from Deploy in your dashboard.";

/// Who the dashboard says this machine is: checks the code, and gives the name.
fn introduce(code: &SetupCode) -> Result<String, String> {
    let db = crate::supabase::Supabase::through_dashboard(&code.origin, &code.id, &code.key);
    let answer = db
        .hello()
        .and_then(|a| crate::own_key::check_hello(&a, &code.id).map(|()| a))
        .map_err(|e| {
            format!(
                "The dashboard at {} didn't accept this machine: {e}",
                code.origin
            )
        })?;
    let name = answer["machine"]["name"].as_str().unwrap_or("").trim();
    Ok(if name.is_empty() {
        util::hostname()
    } else {
        name.to_string()
    })
}

/// Check the key with the dashboard before anything is saved.
fn check_dashboard(origin: &str, id: &str, key: &str) -> Result<(), String> {
    let db = crate::supabase::Supabase::through_dashboard(origin, id.trim(), key.trim());
    crate::own_key::confirm(&db, id.trim())
        .map_err(|e| format!("The dashboard at {origin} didn't accept this machine: {e}"))
}

const BAD_DASHBOARD: &str =
    "the dashboard address must be its https:// address alone, like https://my-dashboard.pages.dev";

/// `cc-telemetry setup`.
/// `setup --non-interactive` reads the service key from here when
/// `--supabase-key` is not given.
pub const SUPABASE_KEY_ENV: &str = "CC_TELEMETRY_SUPABASE_KEY";

pub fn cmd_setup(args: &[String]) -> i32 {
    let a = match parse(
        args,
        &[
            "--name",
            "--supabase-url",
            "--supabase-key",
            "--machine-id",
            "--api-key",
            "--dashboard",
        ],
        &["--non-interactive", "--minimal"],
        &[],
    ) {
        Ok(a) => a,
        Err(c) => return c,
    };
    match setup(&a) {
        Ok(code) => code,
        Err(Aborted) => aborted(),
    }
}

fn setup(a: &Args) -> Result<i32, Aborted> {
    // Taken out of the environment, so the programs started from here don't get it.
    let code = std::env::var(SETUP_CODE_ENV)
        .ok()
        .filter(|c| !c.trim().is_empty());
    std::env::remove_var(SETUP_CODE_ENV);
    let mut code = match code.as_deref().map(parse_code) {
        Some(None) => {
            println!("ERROR: {BAD_CODE}");
            return Ok(1);
        }
        c => c.flatten(),
    };
    let non_interactive = a.flag("--non-interactive") || code.is_some();
    let minimal = a.flag("--minimal");
    println!("=== Claude Telemetry — Setup Wizard ===\n");

    // The collector is built in: no Node.js, no ccusage to install.
    println!("  Collector: built in (cc-telemetry {})", util::VERSION);
    let claude_dir = config::home_dir().join(".claude");
    println!(
        "  Claude dir: {} ({})",
        claude_dir.display(),
        if claude_dir.exists() {
            "exists"
        } else {
            "NOT FOUND"
        }
    );
    println!();

    let path = config::config_file();
    let existing = if path.exists() {
        match Config::load(&path) {
            Ok(c) => Some(c),
            Err(e) => {
                println!("ERROR: {e}");
                return Ok(1);
            }
        }
    } else {
        None
    };
    if let Some(ex) = &existing {
        println!(
            "Existing config found. Machine ID: {}",
            py_str(ex.get("machine_id"), "None")
        );
        if !non_interactive && !confirm("Update existing config?", true)? {
            println!("Setup cancelled.");
            return Ok(0);
        }
    }

    let mut m = base_config(existing.as_ref(), &claude_dir);
    let set = |m: &mut Map<String, Value>, k: &str, v: &str| {
        m.insert(k.into(), Value::String(v.to_string()));
    };
    // What the Deploy page gives: the dashboard's address and this machine's key.
    let mut dashboard = a.value("--dashboard").map(str::to_string);
    if !non_interactive && dashboard.is_none() {
        println!(
            "Open Deploy in your dashboard to register this computer: it gives you a setup code.\n"
        );
        while code.is_none() {
            let v = prompt("Setup code (or - to answer one by one)", Some("-"))?;
            if v == "-" {
                break;
            }
            code = parse_code(&v);
            if code.is_none() {
                println!("Error: {BAD_CODE}");
            }
        }
    }
    if !non_interactive && dashboard.is_none() && code.is_none() {
        let current = existing
            .as_ref()
            .and_then(|e| e.str("dashboard_url"))
            .unwrap_or("-");
        let v = prompt(
            "Dashboard address (or - to connect to Supabase with its service key)",
            Some(current),
        )?;
        dashboard = Some(v).filter(|v| v != "-");
    }
    if let Some(c) = &code {
        let name = match introduce(c) {
            Ok(n) => n,
            Err(e) => {
                println!("ERROR: {e}");
                println!("Nothing was changed.");
                return Ok(1);
            }
        };
        set(&mut m, "machine_name", &name);
        use_dashboard(&mut m, &c.origin, &c.id, &c.key);
        dashboard = Some(c.origin.clone());
    } else if let Some(url) = &dashboard {
        let Some(origin) = crate::supabase::dashboard_origin(url) else {
            println!("ERROR: {BAD_DASHBOARD}");
            return Ok(1);
        };
        let env_key = std::env::var(MACHINE_KEY_ENV)
            .ok()
            .filter(|k| !k.trim().is_empty());
        let old = |k: &str| {
            existing
                .as_ref()
                .and_then(|e| e.str(k))
                .filter(|s| !s.is_empty())
        };
        let (name, id, key);
        if non_interactive {
            let (Some(n), Some(i), Some(k)) = (
                a.value("--name"),
                a.value("--machine-id"),
                a.value("--api-key").or(env_key.as_deref()),
            ) else {
                println!("ERROR: --name, --machine-id and --api-key (or {MACHINE_KEY_ENV}) are required with --dashboard in non-interactive mode.");
                return Ok(1);
            };
            (name, id, key) = (n.to_string(), i.to_string(), k.to_string());
        } else {
            let host = util::hostname();
            name = prompt(
                "Machine name",
                Some(a.value("--name").or(old("machine_name")).unwrap_or(&host)),
            )?;
            id = prompt("Machine ID", a.value("--machine-id").or(old("machine_id")))?;
            let current = a
                .value("--api-key")
                .or(env_key.as_deref())
                .or(old("api_key"));
            key = match prompt_secret("Machine key", current.is_some())? {
                Some(k) => k,
                None => current.unwrap_or_default().to_string(),
            };
        }
        if let Err(e) = check_dashboard(&origin, &id, &key) {
            println!("ERROR: {e}");
            println!("Nothing was changed.");
            return Ok(1);
        }
        set(&mut m, "machine_name", &name);
        use_dashboard(&mut m, &origin, &id, &key);
    } else if non_interactive {
        // The key from the environment keeps it out of the process list.
        let env_key = std::env::var(SUPABASE_KEY_ENV)
            .ok()
            .filter(|k| !k.trim().is_empty());
        let (Some(name), Some(url), Some(key)) = (
            a.value("--name"),
            a.value("--supabase-url"),
            a.value("--supabase-key").or(env_key.as_deref()),
        ) else {
            println!("ERROR: in non-interactive mode give --dashboard, --name, --machine-id and the machine's key in {MACHINE_KEY_ENV} (the Deploy page has the whole command), or --name, --supabase-url and --supabase-key (or {SUPABASE_KEY_ENV}).");
            return Ok(1);
        };
        if !crate::http::is_secure_base_url(url) {
            println!("ERROR: {}", crate::supabase::NOT_HTTPS);
            return Ok(1);
        }
        set(&mut m, "machine_name", name);
        set(&mut m, "supabase_url", url.trim());
        set(&mut m, "supabase_service_key", key);
    } else {
        let ex_str = |k: &str| {
            existing
                .as_ref()
                .and_then(|e| e.str(k))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let host = util::hostname();
        let name = prompt(
            "Machine name",
            Some(&ex_str("machine_name").unwrap_or(host)),
        )?;
        set(&mut m, "machine_name", &name);
        let url = loop {
            let url = prompt("Supabase URL", ex_str("supabase_url").as_deref())?;
            if crate::http::is_secure_base_url(&url) {
                break url;
            }
            println!("Error: {}", crate::supabase::NOT_HTTPS);
        };
        set(&mut m, "supabase_url", url.trim());
        let current_key = ex_str("supabase_service_key");
        match prompt_secret("Supabase service_role key", current_key.is_some())? {
            Some(k) => set(&mut m, "supabase_service_key", &k),
            None => set(&mut m, "supabase_service_key", &current_key.unwrap()),
        }
    }
    if dashboard.is_some() {
        // Set above, checked with the dashboard.
    } else if let Some(id) = a.value("--machine-id").filter(|_| non_interactive) {
        set(&mut m, "machine_id", id);
    } else if !truthy(m.get("machine_id")) {
        set(&mut m, "machine_id", &util::uuid4());
    }
    if dashboard.is_some() {
    } else if let Some(k) = a.value("--api-key").filter(|_| non_interactive) {
        set(&mut m, "api_key", k);
    } else if !truthy(m.get("api_key")) {
        set(&mut m, "api_key", &generate_api_key());
    }
    set(&mut m, "claude_data_dir", &claude_dir.to_string_lossy());
    // Rate limits come from our own status line, not ccost.
    if let Some(f) = m.get_mut("features").and_then(Value::as_object_mut) {
        f.remove("ccost_installed");
        f.remove("ccost_path");
    }

    let mut cfg = Config::default();
    *cfg.raw_mut() = m;
    if let Err(e) = cfg.save(&path) {
        println!("ERROR: {e}");
        return Ok(1);
    }
    println!("\nConfig saved to {}", path.display());

    let name = cfg.str("machine_name").unwrap_or("").to_string();
    match crate::supabase::Supabase::from_config(&cfg)
        .and_then(|db| crate::sync::register_machine(&cfg, &db, true))
    {
        Ok(()) => println!("Machine registered: {name}"),
        Err(e) => {
            println!("WARNING: Could not register machine: {e}");
            println!("You can retry with 'cc-telemetry sync' after fixing the connection.");
        }
    }

    let mut auto_configure = !minimal;
    if !minimal && !non_interactive && code.is_none() {
        println!();
        auto_configure = confirm(
            "Configure everything automatically? (hooks, MCP, statusline, service)",
            true,
        )?;
    }

    let mut configured: Vec<&str> = Vec::new();
    if auto_configure {
        println!();
        let paths = ClaudePaths::user();
        match cs::statusline_command().and_then(|c| cs::setup_statusline_at(&paths, &c, false)) {
            Ok(StatuslineResult::Kept) => println!(
                "  Statusline: kept your current one (use 'setup-statusline --force' to switch)"
            ),
            Ok(_) => {
                configured.push("statusline");
                println!("  Statusline configured");
            }
            Err(e) => println!("  Statusline failed: {e}"),
        }
        match cs::hook_command().and_then(|c| cs::setup_hooks_at(&paths, &c)) {
            Ok(()) => {
                cs::mark_hooks_configured();
                configured.push("hooks");
                println!("  Hooks configured (SessionEnd + Stop)");
            }
            Err(e) => println!("  Hooks failed: {e}"),
        }
        match cs::setup_mcp_at(&paths, &cs::mcp_entry()) {
            Ok(()) => {
                configured.push("mcp");
                println!("  MCP server registered");
            }
            Err(e) => println!("  MCP server failed: {e}"),
        }
        match crate::service::install(crate::service::DEFAULT_INTERVAL, true) {
            Ok(lines) => {
                for l in lines {
                    println!("{l}");
                }
                configured.push("service");
            }
            Err(e) => println!("  Service install failed: {e}"),
        }

        println!("\n  Running initial sync...");
        let _ = std::io::stdout().flush();
        let result = config::load().and_then(|c| {
            crate::sync::run_cycle(&c, &crate::sync::CycleOpts::new(crate::sync::Mode::Daemon))
        });
        match result {
            Ok(report) => {
                let total: usize = report.iter().map(|(_, n)| n).sum();
                println!("  Synced {total} records");
                configured.push("sync");
            }
            Err(e) => println!("  Initial sync failed: {e}"),
        }
    }

    let id = cfg.str("machine_id").unwrap_or("");
    println!("\n{}", "=".repeat(40));
    println!("Machine:  {name}");
    println!("ID:       {}...", trunc(id, 8));
    if !configured.is_empty() {
        println!("Enabled:  {}", configured.join(", "));
    }
    println!();
    if auto_configure && code.is_some() {
        // The one command from Deploy: check it too, so there is nothing left to type.
        println!("Everything is configured. Checking it:\n");
        crate::doctor::cmd_doctor(&[]);
    } else if auto_configure {
        println!("Everything is configured! Run 'cc-telemetry doctor' to verify.");
    } else {
        println!("Base config saved. Run individual commands to enable more features:");
        println!("  cc-telemetry setup-hooks        # real-time sync");
        println!("  cc-telemetry setup-mcp          # Claude Code MCP integration");
        println!("  cc-telemetry setup-statusline   # rate limit tracking");
        println!("  cc-telemetry install-service    # background daemon");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// uninstall
// ---------------------------------------------------------------------------

/// `cc-telemetry uninstall [-y]`.
pub fn cmd_uninstall(args: &[String]) -> i32 {
    let a = match parse(args, &[], &["--yes"], &[("-y", "--yes")]) {
        Ok(a) => a,
        Err(c) => return c,
    };
    if !a.flag("--yes") {
        match confirm(
            "This will remove all cc-telemetry config from this machine. Data in Supabase is NOT affected. Continue?",
            false,
        ) {
            Ok(true) => {}
            Ok(false) | Err(Aborted) => return aborted(),
        }
    }

    for l in crate::service::uninstall() {
        println!("{l}");
    }
    match cs::remove_all_at(&ClaudePaths::user()) {
        Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
        Err(e) => println!("WARNING: Claude Code settings left as they are: {e}"),
    }

    let dir = config::config_dir();
    let mut code = 0;
    if dir.exists() {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => println!("Removed {}", dir.display()),
            Err(e) => {
                println!("ERROR: Could not remove {}: {e}", dir.display());
                code = 1;
            }
        }
    } else {
        println!("Config directory not found: {}", dir.display());
    }

    println!(
        "\nAgent removed from this machine.\n\
         To also delete your data from the server, remove the machine from\n\
         the dashboard Settings page or delete the Supabase project."
    );
    println!(
        "The program itself is still at {} (delete it, or 'pip uninstall cc-telemetry' if pip installed it).",
        util::current_exe().display()
    );
    code
}

// ---------------------------------------------------------------------------
// status
// ---------------------------------------------------------------------------

/// `cc-telemetry status`.
pub fn cmd_status(args: &[String]) -> i32 {
    if let Err(c) = parse(args, &[], &[], &[]) {
        return c;
    }
    let c = match config::load() {
        Ok(c) => c,
        Err(_) => {
            println!("Not configured. Run 'cc-telemetry setup' first.");
            return 0;
        }
    };
    println!("Machine:     {}", py_str(c.get("machine_name"), "unknown"));
    println!("Machine ID:  {}", py_str(c.get("machine_id"), "N/A"));
    if crate::supabase::has_service_key(&c) {
        println!(
            "Supabase:    {} (with the project's full key)",
            py_str(c.get("supabase_url"), "N/A")
        );
    } else {
        println!(
            "Dashboard:   {} (with this machine's own key)",
            py_str(c.get("dashboard_url"), "N/A")
        );
    }
    println!("Claude dir:  {}", py_str(c.get("claude_data_dir"), "N/A"));
    println!(
        "Agent:       cc-telemetry {} (collector built in)",
        util::VERSION
    );
    println!();
    println!("Last sync:");
    print_last_sync(&c);
    0
}

// ---------------------------------------------------------------------------
// local
// ---------------------------------------------------------------------------

/// The short model names of `local`: `claude-opus-4-7` -> `7`, as before.
/// `claude-opus-4-5-20251101` -> `opus-4-5`.
fn short_model(m: &str) -> String {
    let name = m.strip_prefix("claude-").unwrap_or(m);
    let b = name.as_bytes();
    let name = if b.len() >= 9
        && b[b.len() - 9] == b'-'
        && b[b.len() - 8..].iter().all(u8::is_ascii_digit)
    {
        &name[..name.len() - 9]
    } else {
        name
    };
    if name.is_empty() {
        m.to_string()
    } else {
        name.to_string()
    }
}

/// `", ".join(sorted({_short_model(m) for m in models}))`.
fn short_models(models: &[String]) -> String {
    let mut v: Vec<String> = models.iter().map(|m| short_model(m)).collect();
    v.sort();
    v.dedup();
    v.join(", ")
}

/// `cc-telemetry local [--daily] [--sessions] [--projects]`.
pub fn cmd_local(args: &[String]) -> i32 {
    let a = match parse(args, &[], &["--daily", "--sessions", "--projects"], &[]) {
        Ok(a) => a,
        Err(c) => return c,
    };
    let (mut daily, sessions, projects) = (
        a.flag("--daily"),
        a.flag("--sessions"),
        a.flag("--projects"),
    );
    if !(daily || sessions || projects) {
        daily = true;
    }
    let c = crate::collect(&crate::scan::project_roots());
    let records = if daily || projects {
        crate::report::daily(&c.priced, &c.files, None)
    } else {
        Vec::new()
    };

    if daily {
        println!("=== Daily Usage (local) ===\n");
        println!(
            "{:12} {:30} {:25} {:>12} {:>10}",
            "Date", "Project", "Model", "Tokens", "Cost"
        );
        println!("{}", "-".repeat(93));
        for r in &records {
            println!(
                "{:12} {:30} {:25} {:>12} ${:>9.4}",
                r.date,
                r.project,
                r.model,
                thousands(r.total_tokens),
                r.cost_usd
            );
        }
        let cost: f64 = records.iter().map(|r| r.cost_usd).sum();
        let tokens: u64 = records.iter().map(|r| r.total_tokens).sum();
        println!("{}", "-".repeat(93));
        println!(
            "{:12} {:30} {:25} {:>12} ${:>9.4}",
            "TOTAL",
            "",
            "",
            thousands(tokens),
            cost
        );
    }

    if sessions {
        println!("\n=== Sessions (local) ===\n");
        println!(
            "{:40} {:25} {:20} {:>10}",
            "Session ID", "Project", "Models", "Cost"
        );
        println!("{}", "-".repeat(99));
        for s in crate::report::sessions(&c.priced, &c.files) {
            let models = if s.models.is_empty() {
                "?".to_string()
            } else {
                short_models(&s.models)
            };
            println!(
                "{:40} {:25} {:20} ${:>9.4}",
                trunc(&s.session_id, 40),
                trunc(&s.project, 25),
                trunc(&models, 20),
                s.cost_usd
            );
        }
    }

    if projects {
        println!("\n=== Project Summary (local) ===\n");
        // In order of first appearance, then by cost (a stable sort, as before).
        let mut totals: Vec<(String, f64, u64, Vec<String>)> = Vec::new();
        for r in &records {
            let i = match totals.iter().position(|t| t.0 == r.project) {
                Some(i) => i,
                None => {
                    totals.push((r.project.clone(), 0.0, 0, Vec::new()));
                    totals.len() - 1
                }
            };
            let t = &mut totals[i];
            t.1 += r.cost_usd;
            t.2 += r.total_tokens;
            if !t.3.contains(&r.model) {
                t.3.push(r.model.clone());
            }
        }
        totals.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        println!("{:35} {:>12} {:>10} Models", "Project", "Tokens", "Cost");
        println!("{}", "-".repeat(90));
        for (proj, cost, tokens, models) in totals {
            let models = short_models(&models);
            println!(
                "{:35} {:>12} ${:>9.4} {}",
                trunc(&proj, 35),
                thousands(tokens),
                cost,
                models
            );
        }
    }
    0
}

// ---------------------------------------------------------------------------
// The claude_tracker -> claude_telemetry migration (`_migrate_legacy_config`)
// ---------------------------------------------------------------------------

/// Run before the user-facing commands, as the Python CLI group did before
/// each of its commands. Not for what Claude Code and the service start
/// (hook, status line, MCP server, daemon), which must stay fast and quiet.
pub fn before_command(command: Option<&str>) {
    let skip = [
        "hook-sync",
        "statusline",
        "mcp",
        "daemon",
        "collect",
        "migrate",
        "--version",
        "-V",
        "version",
        "--help",
        "-h",
        "help",
    ];
    match command {
        Some(c) if !skip.contains(&c) => {
            migrate_legacy_config_at(&config::home_dir(), &mut |l| println!("{l}"));
        }
        _ => {}
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| {
        String::from_utf8_lossy(&b)
            .trim_start_matches('\u{feff}')
            .to_string()
    })
}

/// `json.dumps(data).replace("claude_tracker", "claude_telemetry")`, parsed back.
fn renamed(text: &str) -> Option<Map<String, Value>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = serde_json::to_string(&v)
        .ok()?
        .replace("claude_tracker", "claude_telemetry");
    match serde_json::from_str(&s).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Migrate from the claude_tracker naming. Idempotent and silent when there
/// is nothing to do; `say` gets one line per change. Never fails.
pub fn migrate_legacy_config_at(home: &Path, say: &mut dyn FnMut(String)) {
    let legacy_dir = home.join(".claude-tracker");
    let new_dir = home.join(".claude-telemetry");
    let paths = ClaudePaths::at(home);

    // 1. The config folder.
    if legacy_dir.exists() && !new_dir.exists() && std::fs::rename(&legacy_dir, &new_dir).is_ok() {
        say(format!(
            "Migrated config: {} → {}",
            legacy_dir.display(),
            new_dir.display()
        ));
    }

    // 2. Hooks in ~/.claude/settings.json.
    if let Some(text) = read_text(&paths.settings).filter(|t| t.contains("claude_tracker")) {
        if let Some(m) = renamed(&text) {
            if cs::write_json(&paths.settings, &m, false).is_ok() {
                say(format!("Migrated hooks in {}", paths.settings.display()));
            }
        }
    }

    // 3. The MCP server in ~/.claude.json.
    let claude_json = read_text(&paths.claude_json);
    if let Some(text) = claude_json
        .as_deref()
        .filter(|t| t.contains("claude_tracker"))
    {
        if let Some(m) = renamed(text) {
            if cs::write_json(&paths.claude_json, &m, false).is_ok() {
                say(format!(
                    "Migrated MCP config in {}",
                    paths.claude_json.display()
                ));
            }
        }
    }

    // 4. Hook scripts that still name claude_tracker.
    for name in ["hook-session-sync.ps1", "hook-session-sync.sh"] {
        let script = paths.claude_dir.join(name);
        if let Some(content) = read_text(&script).filter(|t| t.contains("claude_tracker")) {
            if std::fs::write(
                &script,
                content.replace("claude_tracker", "claude_telemetry"),
            )
            .is_ok()
            {
                say(format!("Migrated hook script: {}", script.display()));
            }
        }
    }

    // 5. hooks.StatusLine -> top-level statusLine.
    if let Some(text) = read_text(&paths.settings).filter(|t| t.contains("\"StatusLine\"")) {
        if let Ok(Value::Object(mut data)) = serde_json::from_str::<Value>(&text) {
            let old = data
                .get_mut("hooks")
                .and_then(Value::as_object_mut)
                .and_then(|h| h.remove("StatusLine"));
            if let Some(old) = old {
                let cmd = old
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|e| e.get("command"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !cmd.is_empty() {
                    data.insert(
                        "statusLine".into(),
                        json!({"type": "command", "command": cmd, "padding": 0}),
                    );
                }
                if data["hooks"].as_object().is_some_and(Map::is_empty) {
                    data.remove("hooks");
                }
                if cs::write_json(&paths.settings, &data, false).is_ok() {
                    say("Migrated StatusLine from hooks to top-level statusLine".into());
                }
            }
        }
    }

    // 6. MCP key "claude-telemetry" -> "cc-telemetry".
    let claude_json = read_text(&paths.claude_json).or(claude_json);
    if let Some(text) = claude_json.filter(|t| t.contains("\"claude-telemetry\"")) {
        if let Ok(Value::Object(mut data)) = serde_json::from_str::<Value>(&text) {
            let moved = match data.get_mut("mcpServers").and_then(Value::as_object_mut) {
                Some(s) if s.contains_key("claude-telemetry") && !s.contains_key(cs::MCP_NAME) => {
                    let v = s.remove("claude-telemetry").unwrap();
                    s.insert(cs::MCP_NAME.into(), v);
                    true
                }
                _ => false,
            };
            if moved && cs::write_json(&paths.claude_json, &data, false).is_ok() {
                say("Migrated MCP key: claude-telemetry → cc-telemetry".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("cc-telemetry-setup-{}", util::uuid4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn formats() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(short_model("claude-opus-4-7"), "opus-4-7");
        assert_eq!(short_model("claude-opus-4-5-20251101"), "opus-4-5");
        assert_eq!(
            short_models(&[
                "claude-haiku-4-5".into(),
                "claude-opus-4-5-20251101".into(),
                "claude-opus-4-5".into()
            ]),
            "haiku-4-5, opus-4-5"
        );
        assert_eq!(py_str(None, "N/A"), "N/A");
        assert_eq!(py_str(Some(&Value::Null), "N/A"), "None");
        assert_eq!(generate_api_key().len(), 35);
    }

    #[test]
    fn setup_code() {
        let id = "11111111-2222-4333-8444-555555555555";
        let ok = parse_code(&format!(" ct_ab12:{id}@https://my-dashboard.pages.dev/\n")).unwrap();
        assert_eq!(ok.key, "ct_ab12");
        assert_eq!(ok.id, id);
        assert_eq!(ok.origin, "https://my-dashboard.pages.dev");
        for bad in [
            "",
            "ct_ab12",
            "ct_ab12:id",
            "ct_ab12@https://x.dev",
            ":id@https://x.dev",
            "ct_ab12:@https://x.dev",
            "ct ab:id@https://x.dev",
            "ct_ab12:id@http://x.dev",
            "ct_ab12:id@https://x.dev/path",
            "ct_ab12:id@https://user@x.dev",
        ] {
            assert_eq!(parse_code(bad), None, "{bad}");
        }
    }

    #[test]
    fn base_config_keeps_identity_and_unknown_keys() {
        let ex = Config::parse(
            r#"{"machine_id":"m1","api_key":"ct_x","machine_name":"TestPC","sync_interval_minutes":5,
                "last_sync":{"daily_usage":"2026-01-01T00:00:00+00:00"},
                "features":{"plan_usage":false,"ccost_installed":true},"custom":1}"#,
        )
        .unwrap();
        let m = base_config(Some(&ex), Path::new("/home/testuser/.claude"));
        assert_eq!(m["machine_id"], "m1");
        assert_eq!(m["api_key"], "ct_x");
        assert_eq!(m["sync_interval_minutes"], 5);
        assert_eq!(m["custom"], 1);
        assert_eq!(m["features"]["plan_usage"], false);
        assert_eq!(m["last_sync"]["daily_usage"], "2026-01-01T00:00:00+00:00");

        let fresh = base_config(None, Path::new("/home/testuser/.claude"));
        assert_eq!(fresh["machine_id"], Value::Null);
        assert_eq!(fresh["sync_interval_minutes"], 15);
        assert!(fresh["last_sync"].get("stats_extra").is_some());

        let no_id = Config::parse(r#"{"api_key":"ct_old","features":{"a":1}}"#).unwrap();
        let m = base_config(Some(&no_id), Path::new("/x"));
        assert_eq!(m["api_key"], Value::Null);
        assert_eq!(m["features"], json!({}));
    }

    #[test]
    fn legacy_migration() {
        let home = tmp();
        let p = ClaudePaths::at(&home);
        std::fs::create_dir_all(home.join(".claude-tracker")).unwrap();
        std::fs::write(home.join(".claude-tracker/config.json"), "{}").unwrap();
        std::fs::create_dir_all(&p.claude_dir).unwrap();
        std::fs::write(
            &p.settings,
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"python -m claude_tracker.hook_sync"}]}],
                "StatusLine":[{"command":"pwsh statusline.ps1"}]}}"#,
        )
        .unwrap();
        std::fs::write(
            &p.claude_json,
            r#"{"mcpServers":{"claude-telemetry":{"command":"python","args":["-m","claude_tracker.mcp_server"]}}}"#,
        )
        .unwrap();
        std::fs::write(
            p.claude_dir.join("hook-session-sync.sh"),
            "python3 -m claude_tracker.hook_sync",
        )
        .unwrap();

        let mut lines = Vec::new();
        migrate_legacy_config_at(&home, &mut |l| lines.push(l));
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert!(home.join(".claude-telemetry/config.json").exists());
        let s: Value =
            serde_json::from_str(&std::fs::read_to_string(&p.settings).unwrap()).unwrap();
        assert_eq!(
            s["hooks"]["Stop"][0]["hooks"][0]["command"],
            "python -m claude_telemetry.hook_sync"
        );
        assert_eq!(s["statusLine"]["command"], "pwsh statusline.ps1");
        assert!(s["hooks"].get("StatusLine").is_none());
        let cj: Value =
            serde_json::from_str(&std::fs::read_to_string(&p.claude_json).unwrap()).unwrap();
        assert_eq!(
            cj["mcpServers"]["cc-telemetry"]["args"][1],
            "claude_telemetry.mcp_server"
        );
        assert!(
            std::fs::read_to_string(p.claude_dir.join("hook-session-sync.sh"))
                .unwrap()
                .contains("claude_telemetry")
        );

        // Nothing left to do: silent.
        let mut again = Vec::new();
        migrate_legacy_config_at(&home, &mut |l| again.push(l));
        assert!(again.is_empty(), "{again:?}");
        std::fs::remove_dir_all(home).unwrap();
    }
}
