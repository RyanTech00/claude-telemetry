//! Hooks, status line and MCP registration in Claude Code's settings
//! (port of `hooks_config.py` and the setup-* commands of `cli.py`).
//!
//! What gets written now runs this program instead of `python -m ...`:
//! the hook `<exe> hook-sync --detach`, the status line `<exe> statusline`
//! and the MCP server `{"command": "<exe>", "args": ["mcp"]}`. Everything the
//! Python agent ever wrote is still recognised as ours, so running a setup
//! command again replaces old entries instead of adding a second one.

use crate::config;
use crate::util::Args;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const HOOK_EVENTS: [&str; 2] = ["SessionEnd", "Stop"];
/// Key of our entry in `mcpServers` of `~/.claude.json`.
pub const MCP_NAME: &str = "cc-telemetry";

/// Hooks the Python agent installed (module form, and the pre-0.4.0 scripts).
const PY_HOOK_MARKERS: [&str; 3] = [
    "claude_telemetry.hook_sync",
    "claude_tracker.hook_sync",
    "hook-session-sync",
];
const PY_STATUSLINE_MODULE: &str = "claude_telemetry.statusline";
const LEGACY_STATUSLINE_SCRIPTS: [&str; 2] = ["statusline.ps1", "statusline.sh"];
const PY_MCP_MARKERS: [&str; 2] = ["claude_telemetry.mcp_server", "claude_tracker.mcp_server"];

/// Who an entry of ours runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// This program (some copy of it): `cc-telemetry <command>`.
    Native,
    /// The Python agent: `python -m claude_telemetry.<module>`.
    Python,
    /// The pre-0.4.0 `.ps1`/`.sh` wrapper scripts.
    Legacy,
}

/// Where Claude Code keeps what we change, under one home folder.
#[derive(Debug, Clone)]
pub struct ClaudePaths {
    pub claude_dir: PathBuf,
    pub settings: PathBuf,
    pub claude_json: PathBuf,
}

impl ClaudePaths {
    pub fn at(home: &Path) -> ClaudePaths {
        let claude_dir = home.join(".claude");
        ClaudePaths {
            settings: claude_dir.join("settings.json"),
            claude_dir,
            claude_json: home.join(".claude.json"),
        }
    }

    /// `~/.claude` and `~/.claude.json` of this user.
    pub fn user() -> ClaudePaths {
        ClaudePaths::at(&config::home_dir())
    }
}

// ---------------------------------------------------------------------------
// Commands written into Claude Code's settings
// ---------------------------------------------------------------------------

/// The console build of this program (`cc-telemetry.exe`, not the windowless
/// twin): the status line and the MCP server talk through stdout.
pub fn console_exe() -> PathBuf {
    let exe = crate::util::current_exe();
    let is_w = exe
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("cc-telemetryw"));
    if is_w {
        let c = exe.with_file_name(if cfg!(windows) {
            "cc-telemetry.exe"
        } else {
            "cc-telemetry"
        });
        if c.exists() {
            return c;
        }
    }
    exe
}

/// The 8.3 short form of the folder holding `path` (no spaces), file name
/// kept, or the path unchanged. Only the folder is shortened so the file name
/// stays `cc-telemetry.exe` and the entry is still recognisable as ours.
#[cfg(windows)]
fn windows_short_path(path: &str) -> String {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let p = Path::new(path);
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else {
        return path.to_string();
    };
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated; the buffer passed has the size given.
    let size = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if size == 0 {
        return path.to_string();
    }
    let mut buf = vec![0u16; size as usize];
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), size) };
    if n == 0 || n >= size {
        return path.to_string();
    }
    let short = String::from_utf16_lossy(&buf[..n as usize]);
    Path::new(&short).join(name).to_string_lossy().into_owned()
}

#[cfg(not(windows))]
fn windows_short_path(path: &str) -> String {
    path.to_string()
}

/// `<exe> <args>` so it works in bash, cmd and PowerShell alike (the rules of
/// `build_module_command`): forward slashes on Windows, the short folder name
/// when the path has spaces, and quotes only when needed, so a plain path is
/// written as is. On Unix the path is single-quoted when it holds any shell
/// character; on Windows it is double-quoted (fine in bash and cmd, the
/// shells Claude Code runs hooks with), and a path that double quotes do not
/// make safe in both is refused.
pub fn build_command(exe: &Path, args: &str, windows: bool) -> Result<String, String> {
    let mut s = exe.to_string_lossy().into_owned();
    if windows {
        if s.contains(' ') {
            s = windows_short_path(&s);
        }
        s = s.replace('\\', "/");
        // Double quotes do not stop cmd from expanding `%` (and the others
        // are refused with it), nor bash from expanding `$` and backquotes.
        if let Some(c) = s
            .chars()
            .find(|c| "\"%^&|<>$`".contains(*c) || c.is_control())
        {
            return Err(format!(
                "the path {s} has a character ({c:?}) that is not safe in a hook \
                 command; move cc-telemetry to a folder without it"
            ));
        }
        if !s.chars().all(is_shell_plain) {
            s = format!("\"{s}\"");
        }
    } else if s.is_empty() || !s.chars().all(is_shell_plain) {
        s = format!("'{}'", s.replace('\'', r"'\''"));
    }
    Ok(if args.is_empty() {
        s
    } else {
        format!("{s} {args}")
    })
}

/// Characters every shell we write for takes literally outside quotes.
fn is_shell_plain(c: char) -> bool {
    c.is_alphanumeric() || "/._-+:@".contains(c)
}

/// The hook: the windowless build on Windows, so no console flashes.
pub fn hook_command() -> Result<String, String> {
    build_command(
        &crate::util::background_exe(),
        "hook-sync --detach",
        cfg!(windows),
    )
}

pub fn statusline_command() -> Result<String, String> {
    build_command(&console_exe(), "statusline", cfg!(windows))
}

/// `mcpServers["cc-telemetry"]`: started directly, no shell, so a plain path.
pub fn mcp_entry() -> Value {
    json!({"command": console_exe().to_string_lossy(), "args": ["mcp"]})
}

// ---------------------------------------------------------------------------
// Recognising our entries
// ---------------------------------------------------------------------------

/// `cc-telemetry[w][.exe] ... <sub>`: this program running `sub`.
fn is_native(command: &str, sub: &str) -> bool {
    command.to_ascii_lowercase().contains("cc-telemetry")
        && command.split_whitespace().any(|t| t == sub)
}

pub fn hook_kind(command: &str) -> Option<Kind> {
    if is_native(command, "hook-sync") {
        Some(Kind::Native)
    } else if PY_HOOK_MARKERS.iter().any(|m| command.contains(m)) {
        // Before 0.4.0 the hook was a wrapper script, without --detach.
        Some(if command.contains("--detach") {
            Kind::Python
        } else {
            Kind::Legacy
        })
    } else {
        None
    }
}

pub fn is_our_hook(command: &str) -> bool {
    hook_kind(command).is_some()
}

/// A pre-0.4.0 hook: a .ps1/.sh wrapper script instead of a direct command.
pub fn is_legacy_hook(command: &str) -> bool {
    hook_kind(command) == Some(Kind::Legacy)
}

pub fn statusline_kind(command: &str) -> Option<Kind> {
    if is_native(command, "statusline") {
        Some(Kind::Native)
    } else if command.contains(PY_STATUSLINE_MODULE) {
        Some(Kind::Python)
    } else if LEGACY_STATUSLINE_SCRIPTS
        .iter()
        .any(|m| command.contains(m))
    {
        Some(Kind::Legacy)
    } else {
        None
    }
}

/// Our status line: this program, the Python module, or the pre-0.4.0 scripts.
pub fn is_our_statusline(command: &str) -> bool {
    statusline_kind(command).is_some()
}

/// What `mcpServers["cc-telemetry"]` runs; None for something else.
pub fn mcp_kind(entry: &Value) -> Option<Kind> {
    let command = entry.get("command").and_then(Value::as_str).unwrap_or("");
    let args: Vec<&str> = entry
        .get("args")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if args
        .iter()
        .any(|a| PY_MCP_MARKERS.iter().any(|m| a.contains(m)))
        || PY_MCP_MARKERS.iter().any(|m| command.contains(m))
    {
        Some(Kind::Python)
    } else if command.to_ascii_lowercase().contains("cc-telemetry") && args == ["mcp"] {
        Some(Kind::Native)
    } else {
        None
    }
}

/// The program a command line starts: its first word, quotes removed.
pub fn command_exe(command: &str) -> String {
    let c = command.trim_start();
    if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").to_string()
    } else {
        c.split_whitespace().next().unwrap_or("").to_string()
    }
}

/// Where a reference to this program leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Points {
    /// This copy (same folder as the running program).
    Here,
    /// Another copy that exists.
    Other(String),
    /// A copy that is gone (moved or deleted).
    Missing(String),
}

/// Same folder as this program: `cc-telemetry` and `cc-telemetryw` are one install.
pub fn points(exe: &str) -> Points {
    let p = PathBuf::from(exe);
    if !p.is_file() {
        return Points::Missing(exe.to_string());
    }
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    let here = canon(&crate::util::current_exe()).and_then(|e| e.parent().map(Path::to_path_buf));
    let there = canon(&p).and_then(|e| e.parent().map(Path::to_path_buf));
    match (here, there) {
        (Some(a), Some(b)) if a == b => Points::Here,
        _ => Points::Other(exe.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Hooks (hooks_config.py)
// ---------------------------------------------------------------------------

fn entry_commands(entry: &Value) -> Vec<String> {
    let Some(obj) = entry.as_object() else {
        return Vec::new();
    };
    match obj.get("hooks") {
        Some(Value::Array(inner)) => inner
            .iter()
            .filter(|h| h.is_object())
            .map(|h| value_str(h.get("command")))
            .collect(),
        _ => vec![value_str(obj.get("command"))],
    }
}

/// `str(x)` of a JSON value for matching: strings as is, others as JSON.
fn value_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// A copy of `settings` with our hook on SessionEnd and Stop. Hooks from
/// other tools are kept; any previous copy of ours (any kind) is removed
/// first, so running setup twice never duplicates the entry.
pub fn merge_hooks(settings: &Value, command: &str) -> Result<Value, String> {
    let mut result = settings.clone();
    let root = result
        .as_object_mut()
        .ok_or("settings.json is not a JSON object")?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks
        .as_object_mut()
        .ok_or("settings.json: 'hooks' is not an object")?;
    for event in HOOK_EVENTS {
        let mut kept = strip_ours(hooks.get(event), event)?;
        kept.push(json!({"hooks": [{"type": "command", "command": command}]}));
        hooks.insert(event.to_string(), Value::Array(kept));
    }
    Ok(result)
}

/// The entries of one event without ours.
fn strip_ours(entries: Option<&Value>, event: &str) -> Result<Vec<Value>, String> {
    // Python's `hooks.get(event) or []`: any empty value means none.
    let entries = match entries {
        None => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(v) if is_falsy(v) => return Ok(Vec::new()),
        Some(_) => return Err(format!("settings.json: hooks.{event} is not a list")),
    };
    let mut kept = Vec::new();
    for entry in entries {
        let Some(obj) = entry.as_object() else {
            kept.push(entry.clone());
            continue;
        };
        match obj.get("hooks") {
            Some(Value::Array(inner)) => {
                let others: Vec<Value> = inner
                    .iter()
                    .filter(|h| !(h.is_object() && is_our_hook(&value_str(h.get("command")))))
                    .cloned()
                    .collect();
                if !others.is_empty() {
                    let mut e = obj.clone();
                    e.insert("hooks".into(), Value::Array(others));
                    kept.push(Value::Object(e));
                }
            }
            _ => {
                if !is_our_hook(&value_str(obj.get("command"))) {
                    kept.push(entry.clone());
                }
            }
        }
    }
    Ok(kept)
}

fn is_falsy(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// `settings` without our hooks; events and `hooks` left empty are removed.
/// Returns whether anything changed.
pub fn remove_hooks(settings: &mut Value) -> Result<bool, String> {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let mut changed = false;
    for event in HOOK_EVENTS {
        if !hooks.contains_key(event) {
            continue;
        }
        let kept = strip_ours(hooks.get(event), event)?;
        if hooks.get(event).and_then(Value::as_array) != Some(&kept) {
            changed = true;
            if kept.is_empty() {
                hooks.remove(event);
            } else {
                hooks.insert(event.to_string(), Value::Array(kept));
            }
        }
    }
    if changed && hooks.is_empty() {
        settings.as_object_mut().unwrap().remove("hooks");
    }
    Ok(changed)
}

/// For each event: which of our hooks is there (the newest kind wins).
pub type HookState = [(&'static str, Option<Kind>); 2];

pub fn hook_state(settings: &Value) -> HookState {
    let rank = |k: Option<Kind>| match k {
        None => 0,
        Some(Kind::Legacy) => 1,
        Some(Kind::Python) => 2,
        Some(Kind::Native) => 3,
    };
    let mut state: HookState = [(HOOK_EVENTS[0], None), (HOOK_EVENTS[1], None)];
    let Some(hooks) = settings.get("hooks").and_then(Value::as_object) else {
        return state;
    };
    for (event, found) in state.iter_mut() {
        let Some(entries) = hooks.get(*event).and_then(Value::as_array) else {
            continue;
        };
        for cmd in entries.iter().flat_map(entry_commands) {
            let k = hook_kind(&cmd);
            if rank(k) > rank(*found) {
                *found = k;
            }
        }
    }
    state
}

/// Every hook command of ours, to see where they point.
pub fn our_hook_commands(settings: &Value) -> Vec<String> {
    let Some(hooks) = settings.get("hooks").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for event in HOOK_EVENTS {
        for entry in hooks
            .get(event)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for cmd in entry_commands(entry) {
                if is_our_hook(&cmd) && !out.contains(&cmd) {
                    out.push(cmd);
                }
            }
        }
    }
    out
}

pub fn legacy_scripts(claude_dir: &Path) -> Vec<PathBuf> {
    ["hook-session-sync.ps1", "hook-session-sync.sh"]
        .iter()
        .map(|n| claude_dir.join(n))
        .filter(|p| p.exists())
        .collect()
}

// ---------------------------------------------------------------------------
// Reading and writing the settings files
// ---------------------------------------------------------------------------

/// Read a JSON object file, refusing to go on if it cannot be parsed:
/// starting from `{}` would wipe every other setting the user has.
/// A missing or empty file is `{}`.
pub fn load_json_object(path: &Path) -> Result<Map<String, Value>, String> {
    let raw = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(format!(
            "{} is not a JSON object - left untouched.",
            path.display()
        )),
        Err(e) => Err(format!(
            "{} is not valid JSON ({e}). Fix it first - it was left untouched.",
            path.display()
        )),
    }
}

/// Write a JSON file atomically (temp file, then rename), 2-space indent.
/// `backup` keeps the previous version as `<name>.bak` first.
pub fn write_json(path: &Path, value: &Map<String, Value>, backup: bool) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let with_suffix = |s: &str| {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(s);
        path.with_file_name(name)
    };
    if backup && path.exists() {
        std::fs::copy(path, with_suffix(".bak"))
            .map_err(|e| format!("Could not back up {}: {e}", path.display()))?;
    }
    let text =
        serde_json::to_string_pretty(&Value::Object(value.clone())).map_err(|e| e.to_string())?;
    let tmp = with_suffix(".tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not write {}: {e}", path.display())
    })
}

/// `~/.claude/settings.json`, keeping a `.bak` of the previous version.
pub fn write_settings(path: &Path, settings: &Map<String, Value>) -> Result<(), String> {
    write_json(path, settings, true)
}

// ---------------------------------------------------------------------------
// The setup steps (no output; the commands print)
// ---------------------------------------------------------------------------

/// What `setup_statusline` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatuslineResult {
    Installed,
    /// Replaced one of ours (an older one, or the same).
    Updated,
    /// Another tool's status line is there and `force` was not given.
    Kept,
}

/// Point Claude Code's `statusLine` at our recorder.
pub fn setup_statusline_at(
    paths: &ClaudePaths,
    command: &str,
    force: bool,
) -> Result<StatuslineResult, String> {
    std::fs::create_dir_all(&paths.claude_dir).map_err(|e| e.to_string())?;
    let mut settings = load_json_object(&paths.settings)?;
    let current_cmd = settings
        .get("statusLine")
        .and_then(|s| s.get("command"))
        .map(|c| value_str(Some(c)))
        .unwrap_or_default();
    if !current_cmd.is_empty() && !is_our_statusline(&current_cmd) && !force {
        return Ok(StatuslineResult::Kept);
    }
    settings.insert(
        "statusLine".into(),
        json!({"type": "command", "command": command, "padding": 0}),
    );
    remove_hooks_statusline(&mut settings);
    write_settings(&paths.settings, &settings)?;
    for old in LEGACY_STATUSLINE_SCRIPTS {
        let _ = std::fs::remove_file(paths.claude_dir.join(old));
    }
    Ok(if current_cmd.is_empty() {
        StatuslineResult::Installed
    } else {
        StatuslineResult::Updated
    })
}

/// Clean up the old wrong location `hooks.StatusLine`.
fn remove_hooks_statusline(settings: &mut Map<String, Value>) {
    if let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) {
        if hooks.remove("StatusLine").is_some() && hooks.is_empty() {
            settings.remove("hooks");
        }
    }
}

/// Install our hook on SessionEnd + Stop; keeps other tools' hooks and
/// refuses to touch a settings.json it cannot parse.
pub fn setup_hooks_at(paths: &ClaudePaths, command: &str) -> Result<(), String> {
    std::fs::create_dir_all(&paths.claude_dir).map_err(|e| e.to_string())?;
    let settings = Value::Object(load_json_object(&paths.settings)?);
    let updated = merge_hooks(&settings, command).map_err(|e| format!("{e} - left untouched."))?;
    write_settings(&paths.settings, updated.as_object().unwrap())?;
    // The old wrapper scripts are no longer referenced.
    for script in legacy_scripts(&paths.claude_dir) {
        let _ = std::fs::remove_file(script);
    }
    Ok(())
}

/// Register the MCP server in `~/.claude.json`.
pub fn setup_mcp_at(paths: &ClaudePaths, entry: &Value) -> Result<(), String> {
    let mut data = load_json_object(&paths.claude_json)?;
    let servers = data
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    if !servers.is_object() {
        return Err(format!(
            "{}: 'mcpServers' is not an object - left untouched.",
            paths.claude_json.display()
        ));
    }
    servers
        .as_object_mut()
        .unwrap()
        .insert(MCP_NAME.into(), entry.clone());
    write_json(&paths.claude_json, &data, false)
}

/// Remove our hooks, status line and MCP entry (for `uninstall`).
/// Returns what was removed.
pub fn remove_all_at(paths: &ClaudePaths) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    if paths.settings.exists() {
        let mut settings = Value::Object(load_json_object(&paths.settings)?);
        let mut changed = remove_hooks(&mut settings)?;
        if changed {
            done.push(format!(
                "Removed the hooks from {}",
                paths.settings.display()
            ));
        }
        let ours = settings
            .get("statusLine")
            .and_then(|s| s.get("command"))
            .is_some_and(|c| is_our_statusline(&value_str(Some(c))));
        if ours {
            settings.as_object_mut().unwrap().remove("statusLine");
            changed = true;
            done.push(format!(
                "Removed the status line from {}",
                paths.settings.display()
            ));
        }
        if changed {
            write_settings(&paths.settings, settings.as_object().unwrap())?;
        }
    }
    if paths.claude_json.exists() {
        let mut data = load_json_object(&paths.claude_json)?;
        let removed = data
            .get_mut("mcpServers")
            .and_then(Value::as_object_mut)
            .and_then(|s| s.remove(MCP_NAME))
            .is_some();
        if removed {
            write_json(&paths.claude_json, &data, false)?;
            done.push(format!(
                "Removed the MCP server from {}",
                paths.claude_json.display()
            ));
        }
    }
    Ok(done)
}

/// Set `features.hooks_configured` in the config; false when there is no config.
pub fn mark_hooks_configured() -> bool {
    let path = config::config_file();
    match config::Config::load(&path) {
        Ok(mut c) => {
            c.set_feature("hooks_configured", Value::Bool(true));
            c.save(&path).is_ok()
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn parse(args: &[String], known: &[&str]) -> Result<Args, i32> {
    let a = Args::parse(args, &[], &[]).map_err(|e| {
        eprintln!("Error: {e}");
        2
    })?;
    if let Some(u) = a.unknown(known).first() {
        eprintln!("Error: No such option: {u}");
        return Err(2);
    }
    Ok(a)
}

/// `cc-telemetry setup-statusline [--force]`.
pub fn cmd_setup_statusline(args: &[String]) -> i32 {
    let a = match parse(args, &["--force"]) {
        Ok(a) => a,
        Err(c) => return c,
    };
    let command = match statusline_command() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    match setup_statusline_at(&ClaudePaths::user(), &command, a.flag("--force")) {
        Ok(StatuslineResult::Kept) => {
            println!("Another tool already sets your Claude Code status line; it was left as is.");
            println!("Rate limits are only recorded through ours. To switch: cc-telemetry setup-statusline --force");
            0
        }
        Ok(_) => {
            println!("Statusline configured! It shows model, 5h and weekly limits, and records them for the dashboard.");
            0
        }
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

/// `cc-telemetry setup-hooks`.
pub fn cmd_setup_hooks(args: &[String]) -> i32 {
    if let Err(c) = parse(args, &[]) {
        return c;
    }
    if let Err(e) = hook_command().and_then(|c| setup_hooks_at(&ClaudePaths::user(), &c)) {
        eprintln!("Error: {e}");
        return 1;
    }
    if !mark_hooks_configured() {
        println!("WARNING: Agent not configured yet. Run 'cc-telemetry setup' first.");
    }
    println!("Hooks configured! (SessionEnd + Stop)");
    println!("The daemon (if running) will switch to a 60-minute backup interval.");
    0
}

/// `cc-telemetry setup-mcp`.
pub fn cmd_setup_mcp(args: &[String]) -> i32 {
    if let Err(c) = parse(args, &[]) {
        return c;
    }
    if config::load().is_err() {
        println!("ERROR: Agent not configured. Run 'cc-telemetry setup' first.");
        return 1;
    }
    if let Err(e) = setup_mcp_at(&ClaudePaths::user(), &mcp_entry()) {
        eprintln!("Error: {e}");
        return 1;
    }
    println!("MCP server registered: {MCP_NAME}");
    println!("\nYou can now ask Claude Code things like:");
    println!("  \"How much did I spend this week across all machines?\"");
    println!("  \"What are my top 5 projects by cost?\"");
    println!("  \"Show me the rate limit status\"");
    println!("\nRestart Claude Code to activate the MCP server.");
    0
}

/// "12s ago", "5m ago", "3h ago".
pub fn ago(secs: i64) -> String {
    let secs = secs.max(0);
    if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else {
        format!("{}h ago", secs / 3600)
    }
}

/// Age in seconds of a file's last change.
pub fn file_age_secs(path: &Path) -> Option<(std::time::SystemTime, i64)> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    let age = std::time::SystemTime::now()
        .duration_since(mtime)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some((mtime, age))
}

pub fn hook_label(k: Option<Kind>) -> &'static str {
    match k {
        Some(Kind::Native) => "YES",
        Some(Kind::Python) => "YES (old Python agent - run 'cc-telemetry migrate' to switch)",
        Some(Kind::Legacy) => "YES (legacy script - run 'cc-telemetry setup-hooks' to upgrade)",
        None => "NO",
    }
}

/// `cc-telemetry hook-status`.
pub fn cmd_hook_status(args: &[String]) -> i32 {
    if let Err(c) = parse(args, &[]) {
        return c;
    }
    let paths = ClaudePaths::user();
    let mut state: HookState = [(HOOK_EVENTS[0], None), (HOOK_EVENTS[1], None)];
    if paths.settings.exists() {
        match load_json_object(&paths.settings) {
            Ok(s) => state = hook_state(&Value::Object(s)),
            Err(e) => println!("Could not read {}: {e}", paths.settings.display()),
        }
    }
    println!("SessionEnd hook:  {}", hook_label(state[0].1));
    println!("Stop hook:        {}", hook_label(state[1].1));

    let lock = config::config_dir().join(".hook_lock");
    match file_age_secs(&lock) {
        Some((mtime, age)) => {
            let local: chrono::DateTime<chrono::Local> = mtime.into();
            println!(
                "Last hook sync:   {} ({})",
                local.format("%Y-%m-%d %H:%M:%S"),
                ago(age)
            );
        }
        None => println!("Last hook sync:   never"),
    }

    let log = crate::logging::log_dir().join("hooks.log");
    match std::fs::read(&log) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.trim().lines().collect();
            println!("\nRecent log ({}):", log.display());
            for line in &lines[lines.len().saturating_sub(5)..] {
                println!("  {line}");
            }
        }
        Err(_) => println!("\nNo hook log yet ({})", log.display()),
    }
    0
}

#[cfg(test)]
mod tests {
    //! Port of `agent/tests/test_hooks_config.py`, plus the new command forms.
    use super::*;

    const CMD: &str = "/usr/local/bin/cc-telemetry hook-sync --detach";
    const PY_CMD: &str = "/usr/bin/python3 -m claude_telemetry.hook_sync --detach";

    fn commands(settings: &Value, event: &str) -> Vec<String> {
        settings["hooks"][event]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(entry_commands)
            .collect()
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("cc-telemetry-test-{name}-{}", crate::util::uuid4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // --- build_command (build_hook_command / build_module_command) ---

    #[test]
    fn posix_plain() {
        assert_eq!(
            build_command(
                Path::new("/usr/local/bin/cc-telemetry"),
                "hook-sync --detach",
                false
            )
            .unwrap(),
            CMD
        );
    }

    #[test]
    fn posix_path_with_spaces_is_quoted() {
        assert_eq!(
            build_command(
                Path::new("/opt/my tools/cc-telemetry"),
                "hook-sync --detach",
                false
            )
            .unwrap(),
            "'/opt/my tools/cc-telemetry' hook-sync --detach"
        );
    }

    #[test]
    fn posix_shell_characters_are_single_quoted() {
        let b = |p: &str| build_command(Path::new(p), "statusline", false).unwrap();
        assert_eq!(
            b("/opt/a$(id)/cc-telemetry"),
            "'/opt/a$(id)/cc-telemetry' statusline"
        );
        assert_eq!(
            b("/opt/a;b/cc-telemetry"),
            "'/opt/a;b/cc-telemetry' statusline"
        );
        assert_eq!(
            b("/opt/a`b`/cc-telemetry"),
            "'/opt/a`b`/cc-telemetry' statusline"
        );
        assert_eq!(
            b("/opt/it's/cc-telemetry"),
            r"'/opt/it'\''s/cc-telemetry' statusline"
        );
        assert_eq!(
            b("/opt/a\"b/cc-telemetry"),
            "'/opt/a\"b/cc-telemetry' statusline"
        );
        assert_eq!(
            b("/home/u/.local/bin/cc-telemetry"),
            "/home/u/.local/bin/cc-telemetry statusline"
        );
        assert!(is_our_statusline(&b("/opt/my tools/cc-telemetry")));
    }

    #[test]
    fn windows_uses_forward_slashes() {
        let cmd = build_command(
            Path::new(r"C:\Tools\cc-telemetry\cc-telemetryw.exe"),
            "hook-sync --detach",
            true,
        )
        .unwrap();
        assert_eq!(
            cmd,
            "C:/Tools/cc-telemetry/cc-telemetryw.exe hook-sync --detach"
        );
        assert!(!cmd.contains('\\'));
        assert_eq!(
            build_command(Path::new(r"C:\Tools\cc-telemetry.exe"), "statusline", true).unwrap(),
            "C:/Tools/cc-telemetry.exe statusline"
        );
    }

    #[test]
    fn windows_spaces_short_or_quoted() {
        // No such folder: no 8.3 name, so it is quoted.
        let cmd = build_command(
            Path::new(r"C:\No Such Folder 9f2\cc-telemetry.exe"),
            "statusline",
            true,
        )
        .unwrap();
        assert_eq!(cmd, "\"C:/No Such Folder 9f2/cc-telemetry.exe\" statusline");
        assert!(is_our_statusline(&cmd));
    }

    #[test]
    fn windows_quotes_or_refuses_shell_characters() {
        let b = |p: &str| build_command(Path::new(p), "statusline", true);
        assert_eq!(
            b(r"C:\Tools(x86);a\cc-telemetry.exe").unwrap(),
            "\"C:/Tools(x86);a/cc-telemetry.exe\" statusline"
        );
        for bad in [
            r"C:\a&b\cc-telemetry.exe",
            r"C:\a%PATH%\cc-telemetry.exe",
            r"C:\a^b\cc-telemetry.exe",
            r"C:\a|b\cc-telemetry.exe",
            r"C:\a<b>\cc-telemetry.exe",
            r#"C:\a"b\cc-telemetry.exe"#,
            r"C:\a$b\cc-telemetry.exe",
            r"C:\a`b\cc-telemetry.exe",
        ] {
            assert!(b(bad).is_err(), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_short_path_keeps_file_name() {
        let d = tmp("short path");
        let exe = d.join("cc-telemetryw.exe");
        std::fs::write(&exe, b"").unwrap();
        let cmd = build_command(&exe, "hook-sync --detach", true).unwrap();
        assert!(cmd.ends_with("/cc-telemetryw.exe hook-sync --detach") || cmd.starts_with('"'));
        assert_eq!(hook_kind(&cmd), Some(Kind::Native));
        std::fs::remove_dir_all(d).unwrap();
    }

    // --- merge_hooks ---

    #[test]
    fn empty_settings() {
        let out = merge_hooks(&json!({}), CMD).unwrap();
        assert_eq!(commands(&out, "SessionEnd"), [CMD]);
        assert_eq!(commands(&out, "Stop"), [CMD]);
    }

    #[test]
    fn keeps_other_tools_hooks_and_settings() {
        let settings = json!({
            "model": "opus",
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "audit"}]}],
            },
        });
        let out = merge_hooks(&settings, CMD).unwrap();
        assert_eq!(out["model"], "opus");
        assert_eq!(out["hooks"]["PreToolUse"], settings["hooks"]["PreToolUse"]);
        assert_eq!(commands(&out, "Stop"), ["notify-send done", CMD]);
        assert_eq!(commands(&settings, "Stop"), ["notify-send done"]);
    }

    #[test]
    fn replaces_legacy_script_and_is_idempotent() {
        let legacy = r"C:\Users\TestUser\.claude\hook-session-sync.ps1";
        let settings = json!({"hooks": {
            "SessionEnd": [{"hooks": [{"type": "command", "command": legacy}]}],
            "Stop": [{"hooks": [{"type": "command", "command": legacy}]}],
        }});
        let once = merge_hooks(&settings, CMD).unwrap();
        let twice = merge_hooks(&once, CMD).unwrap();
        assert_eq!(commands(&twice, "SessionEnd"), [CMD]);
        assert_eq!(commands(&twice, "Stop"), [CMD]);
    }

    #[test]
    fn replaces_python_hooks() {
        for old in [
            PY_CMD,
            "C:/Python313/pythonw.exe -m claude_tracker.hook_sync --detach",
            "C:/Users/TestUser/.claude/hook-session-sync.ps1",
        ] {
            let settings = json!({"hooks": {"Stop": [{"hooks": [
                {"type": "command", "command": old},
            ]}]}});
            let out = merge_hooks(&settings, CMD).unwrap();
            assert_eq!(commands(&out, "Stop"), [CMD], "{old}");
        }
    }

    #[test]
    fn mixed_entry_keeps_foreign_hook() {
        let settings = json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "~/.claude/hook-session-sync.sh"},
            {"type": "command", "command": "say done"},
        ]}]}});
        let out = merge_hooks(&settings, CMD).unwrap();
        assert_eq!(commands(&out, "Stop"), ["say done", CMD]);
    }

    #[test]
    fn bad_shapes_are_refused() {
        assert!(merge_hooks(&json!({"hooks": []}), CMD).is_err());
        assert!(merge_hooks(&json!({"hooks": {"Stop": {"a": 1}}}), CMD).is_err());
        // An empty value is no hooks, as `hooks.get(event) or []` read it.
        assert!(merge_hooks(&json!({"hooks": {"Stop": {}}}), CMD).is_ok());
    }

    #[test]
    fn remove_hooks_keeps_others() {
        let mut s = merge_hooks(
            &json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]}}),
            CMD,
        )
        .unwrap();
        assert!(remove_hooks(&mut s).unwrap());
        assert_eq!(commands(&s, "Stop"), ["say done"]);
        assert!(s["hooks"].get("SessionEnd").is_none());
        assert!(!remove_hooks(&mut s).unwrap());

        let mut only_ours = merge_hooks(&json!({"model": "opus"}), CMD).unwrap();
        assert!(remove_hooks(&mut only_ours).unwrap());
        assert_eq!(only_ours, json!({"model": "opus"}));
    }

    // --- hook_state ---

    #[test]
    fn states() {
        assert_eq!(
            hook_state(&json!({})),
            [("SessionEnd", None), ("Stop", None)]
        );
        let legacy = json!({"hooks": {"Stop": [{"hooks": [{"command": "/home/a/.claude/hook-session-sync.sh"}]}]}});
        assert_eq!(
            hook_state(&legacy),
            [("SessionEnd", None), ("Stop", Some(Kind::Legacy))]
        );
        assert_eq!(
            hook_state(&merge_hooks(&legacy, CMD).unwrap()),
            [
                ("SessionEnd", Some(Kind::Native)),
                ("Stop", Some(Kind::Native))
            ]
        );
        let py = json!({"hooks": {"Stop": [{"hooks": [{"command": PY_CMD}]}]}});
        assert_eq!(hook_state(&py)[1].1, Some(Kind::Python));
    }

    #[test]
    fn is_legacy() {
        assert!(is_legacy_hook("hook-session-sync.ps1"));
        assert!(!is_legacy_hook(CMD));
        assert!(!is_legacy_hook(PY_CMD));
        assert!(!is_legacy_hook("something-else"));
        assert!(!is_our_hook("some-hook-sync --detach"));
    }

    // --- status line and MCP ---

    #[test]
    fn statusline_command_form() {
        assert_eq!(
            build_command(Path::new(r"C:\Tools\cc-telemetry.exe"), "statusline", true).unwrap(),
            "C:/Tools/cc-telemetry.exe statusline"
        );
    }

    #[test]
    fn our_statusline() {
        assert!(is_our_statusline(
            "C:/py/python.exe -m claude_telemetry.statusline"
        ));
        assert!(is_our_statusline(
            r"C:\Users\TestUser\.claude\statusline.ps1"
        ));
        assert!(is_our_statusline("/usr/local/bin/cc-telemetry statusline"));
        assert!(!is_our_statusline("npx ccusage statusline"));
        assert_eq!(
            statusline_kind("C:/py/python.exe -m claude_telemetry.statusline"),
            Some(Kind::Python)
        );
        assert_eq!(
            statusline_kind("bash ~/.claude/statusline.sh"),
            Some(Kind::Legacy)
        );
    }

    #[test]
    fn mcp_kinds() {
        assert_eq!(
            mcp_kind(
                &json!({"command": r"C:\Python313\python.exe", "args": ["-m", "claude_telemetry.mcp_server"]})
            ),
            Some(Kind::Python)
        );
        assert_eq!(
            mcp_kind(&json!({"command": "/usr/local/bin/cc-telemetry", "args": ["mcp"]})),
            Some(Kind::Native)
        );
        assert_eq!(
            mcp_kind(&json!({"command": "npx", "args": ["other"]})),
            None
        );
    }

    #[test]
    fn command_exe_unquotes() {
        assert_eq!(
            command_exe("\"/opt/my tools/cc-telemetry\" statusline"),
            "/opt/my tools/cc-telemetry"
        );
        assert_eq!(
            command_exe("C:/Python313/pythonw.exe -m x"),
            "C:/Python313/pythonw.exe"
        );
        assert!(matches!(
            points("/no/such/cc-telemetry"),
            Points::Missing(_)
        ));
    }

    // --- the setup steps on a temp home ---

    #[test]
    fn setup_steps_on_temp_home() {
        let home = tmp("home");
        let p = ClaudePaths::at(&home);
        std::fs::create_dir_all(&p.claude_dir).unwrap();
        std::fs::write(
            &p.settings,
            serde_json::to_string(&json!({
                "model": "opus",
                "statusLine": {"type": "command", "command": "C:/py/python.exe -m claude_telemetry.statusline", "padding": 0},
                "hooks": {"Stop": [{"hooks": [{"type": "command", "command": PY_CMD}]}], "StatusLine": [{"command": "x"}]},
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(p.claude_dir.join("hook-session-sync.ps1"), "").unwrap();
        std::fs::write(p.claude_dir.join("statusline.ps1"), "").unwrap();

        setup_hooks_at(&p, CMD).unwrap();
        let r = setup_statusline_at(&p, "/usr/local/bin/cc-telemetry statusline", false).unwrap();
        assert_eq!(r, StatuslineResult::Updated);
        let s = Value::Object(load_json_object(&p.settings).unwrap());
        assert_eq!(s["model"], "opus");
        assert_eq!(commands(&s, "Stop"), [CMD]);
        assert_eq!(
            s["statusLine"]["command"],
            "/usr/local/bin/cc-telemetry statusline"
        );
        assert!(s["hooks"].get("StatusLine").is_none());
        assert!(p.settings.with_file_name("settings.json.bak").exists());
        assert!(!p.claude_dir.join("hook-session-sync.ps1").exists());
        assert!(!p.claude_dir.join("statusline.ps1").exists());

        // Another tool's status line is kept unless forced.
        let mut m = load_json_object(&p.settings).unwrap();
        m.insert(
            "statusLine".into(),
            json!({"type": "command", "command": "npx ccusage statusline"}),
        );
        write_settings(&p.settings, &m).unwrap();
        assert_eq!(
            setup_statusline_at(&p, "x cc-telemetry statusline", false).unwrap(),
            StatuslineResult::Kept
        );
        assert_eq!(
            setup_statusline_at(&p, "x cc-telemetry statusline", true).unwrap(),
            StatuslineResult::Updated
        );

        // MCP keeps the rest of ~/.claude.json.
        std::fs::write(
            &p.claude_json,
            r#"{"numStartups": 3, "mcpServers": {"other": {"command": "x"}}}"#,
        )
        .unwrap();
        setup_mcp_at(
            &p,
            &json!({"command": "/usr/local/bin/cc-telemetry", "args": ["mcp"]}),
        )
        .unwrap();
        let cj = load_json_object(&p.claude_json).unwrap();
        assert_eq!(cj["numStartups"], 3);
        assert_eq!(cj["mcpServers"]["other"]["command"], "x");
        assert_eq!(cj["mcpServers"][MCP_NAME]["args"], json!(["mcp"]));

        let removed = remove_all_at(&p).unwrap();
        assert_eq!(removed.len(), 3, "{removed:?}");
        let s = Value::Object(load_json_object(&p.settings).unwrap());
        assert!(s.get("hooks").is_none());
        assert!(s.get("statusLine").is_none());
        assert!(load_json_object(&p.claude_json).unwrap()["mcpServers"]
            .get(MCP_NAME)
            .is_none());

        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn unparseable_settings_are_left_alone() {
        let home = tmp("bad");
        let p = ClaudePaths::at(&home);
        std::fs::create_dir_all(&p.claude_dir).unwrap();
        std::fs::write(&p.settings, "{ not json").unwrap();
        let e = setup_hooks_at(&p, CMD).unwrap_err();
        assert!(e.contains("left untouched"), "{e}");
        assert_eq!(std::fs::read_to_string(&p.settings).unwrap(), "{ not json");
        std::fs::write(&p.claude_json, "[1]").unwrap();
        assert!(setup_mcp_at(&p, &json!({})).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
