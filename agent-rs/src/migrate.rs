//! `cc-telemetry migrate`: move a machine from the Python agent to this one.
//!
//! Rewrites, idempotently, every place that still runs the Python agent
//! (`python -m claude_telemetry.<module>`, the pre-0.4.0 scripts, or a copy
//! of this program that is gone) to this program: the Claude Code hooks, the
//! status line, the MCP entry and the logon service. Other tools' entries and
//! the config are left alone (only `features.hooks_configured` is set when
//! our hooks are there). The Python shim runs `cc-telemetry migrate --quiet`
//! on first use, so with nothing to do it reads three small files, asks the
//! service manager once and prints nothing.

pub mod pydeps;

use crate::claude_settings::{self as cs, ClaudePaths, Kind, Points};
use crate::config;
use crate::util::Args;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// One place that runs us (or the Python agent).
#[derive(Debug, Clone, PartialEq)]
pub struct Ref {
    /// "hooks", "status line", "MCP server", "service".
    pub what: &'static str,
    /// The command line, for display.
    pub command: String,
    /// The program it starts.
    pub exe: String,
    pub kind: Kind,
}

impl Ref {
    /// Needs rewriting to `target`: the Python agent, an old script, or a
    /// copy of this program that no longer exists.
    pub fn stale(&self, target: &str) -> bool {
        if self.command == target {
            return false;
        }
        match self.kind {
            Kind::Python | Kind::Legacy => true,
            Kind::Native => matches!(cs::points(&self.exe), Points::Missing(_)),
        }
    }
}

/// Our entries in `settings.json` and `~/.claude.json`.
pub fn claude_refs(
    settings: &Map<String, Value>,
    claude_json: Option<&Map<String, Value>>,
) -> Vec<Ref> {
    let mut out = Vec::new();
    let s = Value::Object(settings.clone());
    for cmd in cs::our_hook_commands(&s) {
        if let Some(kind) = cs::hook_kind(&cmd) {
            out.push(Ref {
                what: "hooks",
                exe: cs::command_exe(&cmd),
                command: cmd,
                kind,
            });
        }
    }
    if let Some(cmd) = settings
        .get("statusLine")
        .and_then(|v| v.get("command"))
        .and_then(Value::as_str)
    {
        if let Some(kind) = cs::statusline_kind(cmd) {
            out.push(Ref {
                what: "status line",
                exe: cs::command_exe(cmd),
                command: cmd.to_string(),
                kind,
            });
        }
    }
    if let Some(entry) = claude_json
        .and_then(|c| c.get("mcpServers"))
        .and_then(|m| m.get(cs::MCP_NAME))
    {
        if let Some(kind) = cs::mcp_kind(entry) {
            let exe = entry["command"].as_str().unwrap_or("").to_string();
            let args: Vec<&str> = entry["args"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            out.push(Ref {
                what: "MCP server",
                command: std::iter::once(exe.as_str())
                    .chain(args)
                    .collect::<Vec<_>>()
                    .join(" "),
                exe,
                kind,
            });
        }
    }
    out
}

/// The logon service, if it runs us or the Python agent.
pub fn service_ref() -> Option<(Ref, crate::service::Installed)> {
    let i = crate::service::installed()?;
    let kind = i.kind()?;
    Some((
        Ref {
            what: "service",
            command: i.command.clone(),
            exe: cs::command_exe(&i.command),
            kind,
        },
        i,
    ))
}

/// Every reference of ours on this machine, for `doctor`.
pub fn all_refs(paths: &ClaudePaths) -> Vec<Ref> {
    let settings = cs::load_json_object(&paths.settings).unwrap_or_default();
    let cj = cs::load_json_object(&paths.claude_json).ok();
    let mut refs = claude_refs(&settings, cj.as_ref());
    if let Some((r, _)) = service_ref() {
        refs.push(r);
    }
    refs
}

/// What the rewritten entries run.
#[derive(Debug, Clone)]
pub struct Targets {
    pub hook: String,
    pub statusline: String,
    pub mcp: Value,
}

impl Targets {
    pub fn here() -> Result<Targets, String> {
        Ok(Targets {
            hook: cs::hook_command()?,
            statusline: cs::statusline_command()?,
            mcp: cs::mcp_entry(),
        })
    }

    fn mcp_command(&self) -> String {
        format!("{} mcp", self.mcp["command"].as_str().unwrap_or(""))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub what: &'static str,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub changes: Vec<Change>,
    pub errors: Vec<String>,
    /// Commands of the Python agent seen (to find its Python later).
    pub python_commands: Vec<String>,
}

impl Report {
    fn note_python(&mut self, r: &Ref) {
        if r.kind == Kind::Python && !self.python_commands.contains(&r.command) {
            self.python_commands.push(if r.what == "MCP server" {
                format!("\"{}\"", r.exe)
            } else {
                r.command.clone()
            });
        }
    }
}

/// Hooks, status line and MCP entry. `config_file`: where to set
/// `features.hooks_configured` (skipped when there is no config).
pub fn migrate_claude(
    paths: &ClaudePaths,
    t: &Targets,
    config_file: &Path,
    dry_run: bool,
) -> Report {
    let mut rep = Report::default();

    // settings.json: hooks and status line, written once.
    match cs::load_json_object(&paths.settings) {
        Err(e) => rep.errors.push(e),
        Ok(mut settings) => {
            let refs = claude_refs(&settings, None);
            refs.iter().for_each(|r| rep.note_python(r));
            let mut dirty = false;

            let hooks: Vec<&Ref> = refs.iter().filter(|r| r.what == "hooks").collect();
            if hooks.iter().any(|r| r.stale(&t.hook)) {
                let from = hooks
                    .iter()
                    .filter(|r| r.stale(&t.hook))
                    .map(|r| r.command.clone())
                    .collect::<Vec<_>>()
                    .join(" | ");
                rep.changes.push(Change {
                    what: "Hooks",
                    from,
                    to: t.hook.clone(),
                });
                match cs::merge_hooks(&Value::Object(settings.clone()), &t.hook) {
                    Ok(Value::Object(m)) => {
                        settings = m;
                        dirty = true;
                    }
                    Ok(_) => {}
                    Err(e) => rep
                        .errors
                        .push(format!("{}: {e}", paths.settings.display())),
                }
            }
            let statusline = refs.iter().find(|r| r.what == "status line");
            if let Some(r) = statusline.filter(|r| r.stale(&t.statusline)) {
                rep.changes.push(Change {
                    what: "Status line",
                    from: r.command.clone(),
                    to: t.statusline.clone(),
                });
                if let Some(sl) = settings
                    .get_mut("statusLine")
                    .and_then(Value::as_object_mut)
                {
                    sl.insert("type".into(), json!("command"));
                    sl.insert("command".into(), json!(t.statusline));
                    dirty = true;
                }
            }
            if dirty && !dry_run {
                match cs::write_settings(&paths.settings, &settings) {
                    Ok(()) => {
                        for p in cs::legacy_scripts(&paths.claude_dir) {
                            let _ = std::fs::remove_file(p);
                        }
                        for old in ["statusline.ps1", "statusline.sh"] {
                            let p = paths.claude_dir.join(old);
                            let still_used = settings
                                .get("statusLine")
                                .and_then(|s| s.get("command"))
                                .and_then(Value::as_str)
                                .is_some_and(|c| c.contains(old));
                            if !still_used {
                                let _ = std::fs::remove_file(p);
                            }
                        }
                    }
                    Err(e) => rep.errors.push(e),
                }
            }

            // The config flag this command owns.
            let has_hooks = cs::hook_state(&Value::Object(settings.clone()))
                .iter()
                .any(|(_, k)| k.is_some());
            if has_hooks && config_file.exists() {
                if let Ok(mut c) = config::Config::load(config_file) {
                    if !c.feature_on("hooks_configured", false) {
                        rep.changes.push(Change {
                            what: "Config",
                            from: "features.hooks_configured unset".into(),
                            to: "features.hooks_configured = true".into(),
                        });
                        if !dry_run {
                            c.set_feature("hooks_configured", Value::Bool(true));
                            if let Err(e) = c.save(config_file) {
                                rep.errors.push(e);
                            }
                        }
                    }
                }
            }
        }
    }

    // ~/.claude.json: the MCP entry (other keys of it kept).
    if paths.claude_json.exists() {
        match cs::load_json_object(&paths.claude_json) {
            Err(e) => rep.errors.push(e),
            Ok(mut cj) => {
                let refs = claude_refs(&Map::new(), Some(&cj));
                if let Some(r) = refs.first() {
                    rep.note_python(r);
                    if r.stale(&t.mcp_command()) {
                        rep.changes.push(Change {
                            what: "MCP server",
                            from: r.command.clone(),
                            to: t.mcp_command(),
                        });
                        if !dry_run {
                            let entry = cj
                                .get_mut("mcpServers")
                                .and_then(|m| m.get_mut(cs::MCP_NAME))
                                .and_then(Value::as_object_mut)
                                .unwrap();
                            entry.insert("command".into(), t.mcp["command"].clone());
                            entry.insert("args".into(), t.mcp["args"].clone());
                            if let Err(e) = cs::write_json(&paths.claude_json, &cj, false) {
                                rep.errors.push(e);
                            }
                        }
                    }
                }
            }
        }
    }
    rep
}

/// The logon service. `restart`: stop the running instance so the new one
/// takes over now (not when the service itself started us).
pub fn migrate_service(rep: &mut Report, dry_run: bool, restart: bool) {
    let Some((r, installed)) = service_ref() else {
        return;
    };
    rep.note_python(&r);
    let interval = installed
        .interval()
        .unwrap_or(crate::service::DEFAULT_INTERVAL);
    let exe = crate::service::service_exe();
    let target = if cfg!(windows) {
        crate::service::windows_task_command(&exe, interval)
    } else {
        format!("{} daemon --interval {interval}", exe.display())
    };
    if !r.stale(&target) {
        return;
    }
    if !dry_run {
        if let Err(e) = crate::service::install(interval, restart) {
            // Not listed as moved: the old service is still the one that runs.
            rep.errors.push(format!("service: {e}"));
            return;
        }
    }
    rep.changes.push(Change {
        what: "Service",
        from: r.command.clone(),
        to: target,
    });
}

/// `~/.claude-telemetry/migrate.json`: the Python agent's old commands, so
/// `--remove-python-deps` and `doctor` still find its Python afterwards.
fn state_file() -> PathBuf {
    config::config_dir().join("migrate.json")
}

pub fn recorded_python_commands() -> Vec<String> {
    std::fs::read_to_string(state_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v["python_commands"].as_array().map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn record_python_commands(cmds: &[String]) {
    let mut all = recorded_python_commands();
    let before = all.len();
    for c in cmds {
        if !all.contains(c) {
            all.push(c.clone());
        }
    }
    if all.len() == before {
        return;
    }
    let mut m = Map::new();
    m.insert("python_commands".into(), json!(all));
    let _ = cs::write_json(&state_file(), &m, false);
}

/// Where the old agent's Python may be: recorded, still referenced, nearby.
pub fn python_hints(paths: &ClaudePaths) -> Vec<String> {
    let mut hints = recorded_python_commands();
    for r in all_refs(paths) {
        if r.kind == Kind::Python {
            hints.push(if r.what == "MCP server" {
                format!("\"{}\"", r.exe)
            } else {
                r.command
            });
        }
    }
    hints
}

/// `cc-telemetry migrate [--quiet] [--remove-python-deps] [--dry-run]`.
pub fn cmd_migrate(args: &[String]) -> i32 {
    let a = match Args::parse(args, &[], &[("-q", "--quiet")]) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Error: {e}");
            return 2;
        }
    };
    let known = ["--quiet", "--remove-python-deps", "--dry-run"];
    if let Some(u) = a.unknown(&known).first() {
        eprintln!("Error: No such option: {u}");
        return 2;
    }
    let quiet = a.flag("--quiet");
    let dry_run = a.flag("--dry-run");

    let home = config::home_dir();
    let mut lines: Vec<String> = Vec::new();
    if !dry_run {
        crate::setup::migrate_legacy_config_at(&home, &mut |l| lines.push(l));
    }
    let paths = ClaudePaths::at(&home);
    let targets = match Targets::here() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    let mut rep = migrate_claude(&paths, &targets, &config::config_file(), dry_run);
    migrate_service(&mut rep, dry_run, !quiet);
    if !dry_run && !rep.python_commands.is_empty() {
        record_python_commands(&rep.python_commands);
    }

    if !rep.changes.is_empty() {
        lines.push(format!(
            "{} cc-telemetry {} ({}):",
            if dry_run { "Would move to" } else { "Moved to" },
            crate::util::VERSION,
            crate::util::current_exe().display()
        ));
        for c in &rep.changes {
            lines.push(format!("  {:<12} {}", c.what, c.from));
            lines.push(format!("  {:<12} -> {}", "", c.to));
        }
        if rep.changes.iter().any(|c| c.what == "MCP server") && !dry_run {
            lines.push("Restart Claude Code to use the new MCP server.".into());
        }
    } else if !quiet {
        lines.push(format!(
            "Nothing to migrate: hooks, status line, MCP server and service already use cc-telemetry {} or are not set up.",
            crate::util::VERSION
        ));
    }

    // With --quiet nothing goes to stdout (the shim may run us right before
    // the status line or the MCP server talks there): logs/migrate.log only.
    if quiet {
        if !dry_run && (!lines.is_empty() || !rep.errors.is_empty()) {
            crate::logging::init("migrate.log", false, false);
            lines.iter().for_each(|l| crate::logging::info(l));
            rep.errors.iter().for_each(|e| crate::logging::error(e));
        }
    } else {
        lines.iter().for_each(|l| println!("{l}"));
    }
    for e in &rep.errors {
        eprintln!("ERROR: {e}");
    }

    if a.flag("--remove-python-deps") {
        if !rep.errors.is_empty() && !dry_run {
            eprintln!(
                "The old agent's Python packages were left installed: fix the errors above first."
            );
            return 1;
        }
        return remove_python_deps(&paths, dry_run, quiet) | i32::from(!rep.errors.is_empty());
    }
    if !rep.changes.is_empty() && rep.errors.is_empty() && !dry_run && !quiet {
        println!(
            "The old agent's Python packages can go too: cc-telemetry migrate --remove-python-deps"
        );
    }
    i32::from(!rep.errors.is_empty())
}

fn remove_python_deps(paths: &ClaudePaths, dry_run: bool, quiet: bool) -> i32 {
    let (plans, errors) = pydeps::find(&python_hints(paths));
    if plans.is_empty() {
        if !quiet {
            println!("No Python packages of the old agent left to remove.");
        }
        return 0;
    }
    let mut code = 0;
    for p in plans {
        println!("Python: {}", p.python.display());
        if let Some(v) = &p.old_agent {
            println!(
                "  The Python agent itself (cc-telemetry {v}) is still installed here and needs them.\n  Remove it first: \"{}\" -m pip uninstall cc-telemetry",
                p.python.display()
            );
        }
        if p.remove.is_empty() {
            println!("  Nothing to remove.");
        } else {
            let list: Vec<String> = p.remove.iter().map(|(n, v)| format!("{n} {v}")).collect();
            println!(
                "  {} {} packages: {}",
                if dry_run { "Would remove" } else { "Removing" },
                p.remove.len(),
                list.join(", ")
            );
            if !dry_run {
                match pydeps::uninstall(&p) {
                    Ok(()) => println!("  Removed."),
                    Err(e) => {
                        println!("  ERROR: {e}");
                        code = 1;
                    }
                }
            }
        }
        if !p.kept.is_empty() {
            let kept: Vec<String> = p.kept.iter().map(|(n, w)| format!("{n} ({w})")).collect();
            println!("  Kept: {}", kept.join(", "));
        }
    }
    if code != 0 {
        for e in errors {
            eprintln!("  {e}");
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    const PY_HOOK: &str = "C:/Python313/pythonw.exe -m claude_telemetry.hook_sync --detach";

    fn targets() -> Targets {
        Targets {
            hook: "/opt/cc/cc-telemetry hook-sync --detach".into(),
            statusline: "/opt/cc/cc-telemetry statusline".into(),
            mcp: json!({"command": "/opt/cc/cc-telemetry", "args": ["mcp"]}),
        }
    }

    fn home() -> (PathBuf, ClaudePaths) {
        let d = std::env::temp_dir().join(format!("cc-telemetry-migrate-{}", crate::util::uuid4()));
        let p = ClaudePaths::at(&d);
        std::fs::create_dir_all(&p.claude_dir).unwrap();
        (d, p)
    }

    #[test]
    fn rewrites_python_references_once() {
        let (dir, p) = home();
        let config_file = dir.join(".claude-telemetry/config.json");
        std::fs::create_dir_all(config_file.parent().unwrap()).unwrap();
        std::fs::write(&config_file, r#"{"machine_id":"m","custom":1}"#).unwrap();
        std::fs::write(
            &p.settings,
            serde_json::to_string(&json!({
                "model": "opus",
                "statusLine": {"type": "command", "command": "C:/Python313/python.exe -m claude_telemetry.statusline", "padding": 2},
                "hooks": {
                    "SessionEnd": [{"hooks": [{"type": "command", "command": PY_HOOK}]}],
                    "Stop": [{"hooks": [{"type": "command", "command": "say done"}, {"type": "command", "command": PY_HOOK}]}],
                },
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &p.claude_json,
            r#"{"numStartups":7,"mcpServers":{"cc-telemetry":{"type":"stdio","command":"C:\\Python313\\python.exe","args":["-m","claude_telemetry.mcp_server"]},"other":{"command":"x"}}}"#,
        )
        .unwrap();

        // Dry run: listed, nothing written.
        let before = std::fs::read_to_string(&p.settings).unwrap();
        let dry = migrate_claude(&p, &targets(), &config_file, true);
        assert_eq!(dry.changes.len(), 4, "{:?}", dry.changes);
        assert_eq!(std::fs::read_to_string(&p.settings).unwrap(), before);

        let rep = migrate_claude(&p, &targets(), &config_file, false);
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        let whats: Vec<&str> = rep.changes.iter().map(|c| c.what).collect();
        assert_eq!(whats, ["Hooks", "Status line", "Config", "MCP server"]);
        assert_eq!(rep.python_commands.len(), 3);

        let s: Value =
            serde_json::from_str(&std::fs::read_to_string(&p.settings).unwrap()).unwrap();
        assert_eq!(s["model"], "opus");
        assert_eq!(
            s["statusLine"]["command"],
            "/opt/cc/cc-telemetry statusline"
        );
        assert_eq!(s["statusLine"]["padding"], 2);
        assert_eq!(s["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");
        assert_eq!(
            s["hooks"]["Stop"][1]["hooks"][0]["command"],
            "/opt/cc/cc-telemetry hook-sync --detach"
        );
        assert_eq!(s["hooks"]["SessionEnd"].as_array().unwrap().len(), 1);
        let cj: Value =
            serde_json::from_str(&std::fs::read_to_string(&p.claude_json).unwrap()).unwrap();
        assert_eq!(cj["numStartups"], 7);
        assert_eq!(cj["mcpServers"]["cc-telemetry"]["type"], "stdio");
        assert_eq!(cj["mcpServers"]["cc-telemetry"]["args"], json!(["mcp"]));
        assert_eq!(cj["mcpServers"]["other"]["command"], "x");
        let c: Value =
            serde_json::from_str(&std::fs::read_to_string(&config_file).unwrap()).unwrap();
        assert_eq!(c["features"]["hooks_configured"], true);
        assert_eq!(c["custom"], 1);

        // Second run: nothing to do, nothing written.
        let mtime = std::fs::metadata(&p.settings).unwrap().modified().unwrap();
        let again = migrate_claude(&p, &targets(), &config_file, false);
        assert!(again.changes.is_empty(), "{:?}", again.changes);
        assert_eq!(
            std::fs::metadata(&p.settings).unwrap().modified().unwrap(),
            mtime
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn leaves_other_tools_and_missing_files_alone() {
        let (dir, p) = home();
        let rep = migrate_claude(&p, &targets(), &dir.join("none.json"), false);
        assert!(rep.changes.is_empty() && rep.errors.is_empty());
        assert!(!p.settings.exists() && !p.claude_json.exists());

        std::fs::write(
            &p.settings,
            r#"{"statusLine":{"type":"command","command":"npx ccusage statusline"}}"#,
        )
        .unwrap();
        let rep = migrate_claude(&p, &targets(), &dir.join("none.json"), false);
        assert!(rep.changes.is_empty());

        std::fs::write(&p.settings, "{broken").unwrap();
        let rep = migrate_claude(&p, &targets(), &dir.join("none.json"), false);
        assert_eq!(rep.errors.len(), 1);
        assert_eq!(std::fs::read_to_string(&p.settings).unwrap(), "{broken");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_rules() {
        let r = |kind, command: &str| Ref {
            what: "hooks",
            command: command.into(),
            exe: cs::command_exe(command),
            kind,
        };
        assert!(r(Kind::Python, PY_HOOK).stale("x"));
        assert!(r(Kind::Legacy, "hook-session-sync.ps1").stale("x"));
        assert!(r(Kind::Native, "/gone/cc-telemetry hook-sync --detach").stale("x"));
        assert!(!r(Kind::Native, "/gone/cc-telemetry hook-sync --detach")
            .stale("/gone/cc-telemetry hook-sync --detach"));
        let me = crate::util::current_exe();
        let here = format!("\"{}\" hook-sync --detach", me.display());
        assert!(!r(Kind::Native, &here).stale("x"));
    }
}
