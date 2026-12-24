//! `cc-telemetry doctor` (port of `cli.py`).
//!
//! The same checks as before, minus Node.js and ccusage (the collector is
//! built in), plus two for the move off Python: whether the hooks, status
//! line, MCP server and service run this program, and whether the old
//! agent's Python packages are still installed.

use crate::claude_settings::{self as cs, ClaudePaths, Kind, Points};
use crate::config;
use crate::migrate::{self, pydeps};
use serde_json::Value;

struct Checks {
    passed: usize,
    total: usize,
    color: bool,
}

impl Checks {
    fn paint(&self, s: &str, code: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }

    /// `  OK  <label:28> <detail>` or `  FAIL  <label:28> <hint>`.
    fn check(&mut self, label: &str, ok: bool, detail: &str, hint: &str) {
        self.total += 1;
        if ok {
            self.passed += 1;
            println!("  {}  {label:<28} {detail}", self.paint("OK", "32"));
        } else {
            println!("  {}  {label:<28} {hint}", self.paint("FAIL", "31"));
        }
    }
}

/// Colors on a terminal only (and Windows consoles told to read them).
fn use_color() -> bool {
    use std::io::IsTerminal;
    if std::env::var_os("NO_COLOR").is_some() || !std::io::stdout().is_terminal() {
        return false;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            STD_OUTPUT_HANDLE,
        };
        // SAFETY: console mode calls on this process's stdout handle.
        unsafe {
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(h, &mut mode) == 0 {
                return false;
            }
            if mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING == 0
                && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) == 0
            {
                return false;
            }
        }
    }
    true
}

/// The "uses this program" check: (ok, detail, hint).
fn references_check(refs: &[migrate::Ref]) -> (bool, String, String) {
    if refs.is_empty() {
        return (true, "nothing set up yet".into(), String::new());
    }
    let mut python = Vec::new();
    let mut gone = Vec::new();
    let mut here = Vec::new();
    let mut other = Vec::new();
    for r in refs {
        let what = r.what.to_string();
        let list = match r.kind {
            Kind::Python | Kind::Legacy => &mut python,
            Kind::Native => match cs::points(&r.exe) {
                Points::Here => &mut here,
                Points::Other(p) => {
                    other.push(format!("{what} (copy at {p})"));
                    continue;
                }
                Points::Missing(_) => &mut gone,
            },
        };
        if !list.contains(&what) {
            list.push(what);
        }
    }
    if !python.is_empty() || !gone.is_empty() {
        let mut parts = Vec::new();
        if !python.is_empty() {
            parts.push(format!(
                "{} still run(s) the Python agent",
                python.join(", ")
            ));
        }
        if !gone.is_empty() {
            parts.push(format!(
                "{} point(s) at a copy that is gone",
                gone.join(", ")
            ));
        }
        return (
            false,
            String::new(),
            format!("{}. Run: cc-telemetry migrate", parts.join("; ")),
        );
    }
    here.extend(other);
    (true, here.join(", "), String::new())
}

/// `cc-telemetry doctor`.
pub fn cmd_doctor(args: &[String]) -> i32 {
    if let Some(a) = args.first() {
        eprintln!("Error: No such option: {a}");
        return 2;
    }
    println!("Claude Telemetry — Health Check\n");
    let mut c = Checks {
        passed: 0,
        total: 0,
        color: use_color(),
    };
    let paths = ClaudePaths::user();

    // 1. This program (the collector is built in: no Node.js, no ccusage).
    c.check(
        "Agent",
        true,
        &format!(
            "cc-telemetry {} ({})",
            crate::util::VERSION,
            crate::util::current_exe().display()
        ),
        "",
    );

    // 2. Plan limits: Claude's usage source first, else the status line log.
    let pct = |v: Option<f64>| {
        v.map(crate::plan_usage::fmt_percent)
            .unwrap_or_else(|| "None".into())
    };
    if let Some(now) = crate::plan_usage::read_plan_usage(30.0) {
        c.check(
            "Plan limits",
            true,
            &format!(
                "from Claude: 5h {}% · week {}%",
                pct(now.window_5h_percent),
                pct(now.window_1w_percent)
            ),
            "",
        );
    } else if crate::plan_usage::login_refused_at().is_some() {
        c.check(
            "Plan limits",
            false,
            "",
            "The Claude login saved here has expired. Run `claude auth login`, with the account you use in the Claude app",
        );
    } else {
        let rl = crate::plan_usage::collect_rate_limits(&paths.claude_dir, false)
            .and_then(|v| v.into_iter().next());
        let seen = rl
            .map(|r| {
                format!(
                    "status line only, last seen {} UTC",
                    r.timestamp
                        .chars()
                        .take(16)
                        .collect::<String>()
                        .replace('T', " ")
                )
            })
            .unwrap_or_default();
        c.check(
            "Plan limits",
            !seen.is_empty(),
            &seen,
            &format!(
                "No Claude Code login and no data in {}. Run `claude auth login`",
                paths.claude_dir.join("statusline.jsonl").display()
            ),
        );
    }

    // 3. Config.
    let cfg = config::load().ok();
    let config_ok = cfg.as_ref().is_some_and(crate::supabase::is_configured);
    let own_key = cfg
        .as_ref()
        .is_some_and(|k| config_ok && !crate::supabase::has_service_key(k));
    match &cfg {
        Some(k) => {
            let name = crate::setup::py_str(k.get("machine_name"), "?");
            let mid: String = crate::setup::py_str(k.get("machine_id"), "?")
                .chars()
                .take(8)
                .collect();
            c.check(
                "Config valid",
                config_ok,
                &format!("{name} ({mid}...)"),
                "Run: cc-telemetry setup",
            );
        }
        None => c.check("Config valid", false, "", "Run: cc-telemetry setup"),
    }

    // 4. The database, through the dashboard or directly (keys are never printed).
    let reach = if own_key {
        "Dashboard reachable"
    } else {
        "Supabase reachable"
    };
    if config_ok {
        let r = crate::supabase::Supabase::from_config(cfg.as_ref().unwrap()).and_then(|db| {
            db.select(
                "machines",
                &[("select", "id".into()), ("limit", "1".into())],
            )
        });
        match r {
            Ok(_) if own_key => c.check(reach, true, "connected with this machine's own key", ""),
            Ok(_) => c.check(
                reach,
                true,
                "connected with the project's full key (moves to its own key once the dashboard is on 0.6)",
                "",
            ),
            Err(e) => c.check(reach, false, "", &format!("Check URL/key: {e}")),
        }
    } else {
        c.check(reach, false, "", "Fix config first");
    }

    // 5-7. Status line, hooks, MCP server.
    let settings = cs::load_json_object(&paths.settings).ok();
    let settings_v = Value::Object(settings.clone().unwrap_or_default());
    let statusline_ok = settings_v
        .get("statusLine")
        .and_then(|s| s.get("command"))
        .and_then(Value::as_str)
        .is_some_and(cs::is_our_statusline);
    c.check(
        "Statusline configured",
        statusline_ok,
        "",
        "Run: cc-telemetry setup-statusline",
    );

    let st = cs::hook_state(&settings_v);
    let hooks_ok = st.iter().all(|(_, k)| k.is_some());
    let old = if st.iter().any(|(_, k)| *k == Some(Kind::Legacy)) {
        " (legacy script)"
    } else if st.iter().any(|(_, k)| *k == Some(Kind::Python)) {
        " (Python agent)"
    } else {
        ""
    };
    c.check(
        "Hooks configured",
        hooks_ok,
        &format!("SessionEnd + Stop{old}"),
        "Run: cc-telemetry setup-hooks",
    );

    let mcp_ok = cs::load_json_object(&paths.claude_json)
        .ok()
        .and_then(|cj| cj.get("mcpServers").map(|m| m.get(cs::MCP_NAME).is_some()))
        .unwrap_or(false);
    c.check(
        "MCP server registered",
        mcp_ok,
        "",
        "Run: cc-telemetry setup-mcp",
    );
    if mcp_ok {
        // Registered is not enough: v0.4.0 shipped a server that failed to
        // start, so Claude Code showed it as "connection closed".
        let entry = cs::load_json_object(&paths.claude_json)
            .ok()
            .and_then(|cj| {
                cj.get("mcpServers")
                    .and_then(|m| m.get(cs::MCP_NAME))
                    .cloned()
            });
        match entry.as_ref().map(mcp_starts) {
            Some(Ok(())) => c.check("MCP server starts", true, "", ""),
            Some(Err(e)) => c.check(
                "MCP server starts",
                false,
                "",
                &format!("{e} - Run: cc-telemetry setup-mcp"),
            ),
            None => c.check(
                "MCP server starts",
                false,
                "",
                "Run: cc-telemetry setup-mcp",
            ),
        }
    }

    // 8. Daemon.
    c.check(
        "Daemon running",
        crate::service::daemon_running(),
        "",
        "Run: cc-telemetry install-service",
    );

    // 9. All of it runs this program, not the Python agent.
    let (ok, detail, hint) = references_check(&migrate::all_refs(&paths));
    c.check("Uses this program", ok, &detail, &hint);

    // 10. Last sync.
    match &cfg {
        Some(k) => match k.last_sync("daily_usage").filter(|s| !s.is_empty()) {
            Some(last) => c.check(
                "Last sync",
                true,
                &last.chars().take(19).collect::<String>().replace('T', " "),
                "",
            ),
            None => c.check("Last sync", false, "", "Run: cc-telemetry sync"),
        },
        None => c.check("Last sync", false, "", "Fix config first"),
    }

    // 11. The hook fired lately.
    let age = cs::file_age_secs(&config::config_dir().join(".hook_lock")).map(|(_, a)| a);
    let active = age.is_some_and(|a| a < 86400);
    c.check(
        "Hook sync active",
        active,
        &age.map(|a| format!("{}m ago", a / 60)).unwrap_or_default(),
        "Hooks may not be firing — check logs",
    );

    // 12. The old agent's Python packages.
    let (plans, _errors) = pydeps::find(&migrate::python_hints(&paths));
    if plans.is_empty() {
        c.check("Old Python dependencies", true, "none left", "");
    } else {
        for p in &plans {
            let py = p.python.display();
            let hint = match &p.old_agent {
                Some(v) => format!(
                    "the Python agent cc-telemetry {v} is still installed. Run: \"{py}\" -m pip uninstall cc-telemetry, then cc-telemetry migrate --remove-python-deps"
                ),
                None => format!(
                    "{} packages left in {py}. Run: cc-telemetry migrate --remove-python-deps",
                    p.remove.len()
                ),
            };
            c.check("Old Python dependencies", false, "", &hint);
            if !p.remove.is_empty() {
                let names: Vec<&str> = p.remove.iter().map(|(n, _)| n.as_str()).collect();
                println!("        {}", names.join(", "));
            }
        }
    }

    let summary = format!("{}/{}", c.passed, c.total);
    let code = if c.passed == c.total {
        "32"
    } else if c.passed + 2 >= c.total {
        "33"
    } else {
        "31"
    };
    println!("\n  {} checks passed", c.paint(&summary, code));
    0
}

/// Start the MCP server as Claude Code would (the registered command and
/// args) and wait up to 10 s for its answer to `initialize`.
fn mcp_starts(entry: &serde_json::Value) -> Result<(), String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let cmd = entry
        .get("command")
        .and_then(|v| v.as_str())
        .ok_or("no command registered")?;
    let args: Vec<String> = entry
        .get("args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut c = Command::new(cmd);
    c.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::util::no_window(&mut c);
    let mut child = c.spawn().map_err(|e| format!("cannot start it: {e}"))?;
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"cc-telemetry-doctor","version":"1"}}}"#;
    // Kept open until the answer arrives: some servers exit on end of input.
    let mut stdin = child.stdin.take();
    if let Some(s) = stdin.as_mut() {
        let _ = writeln!(s, "{init}");
    }
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let answer = rx.recv_timeout(std::time::Duration::from_secs(10));
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    match answer {
        Ok(line) if line.contains("\"result\"") && line.contains("serverInfo") => Ok(()),
        Ok(line) if line.trim().is_empty() => Err("it exited without answering".into()),
        Ok(_) => Err("it answered with an error".into()),
        Err(_) => Err("no answer within 10 s".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(what: &'static str, kind: Kind, exe: &str) -> migrate::Ref {
        migrate::Ref {
            what,
            command: format!("{exe} x"),
            exe: exe.into(),
            kind,
        }
    }

    #[test]
    fn reference_check() {
        assert!(references_check(&[]).0);
        let me = crate::util::current_exe().to_string_lossy().into_owned();
        let (ok, detail, _) = references_check(&[
            r("hooks", Kind::Native, &me),
            r("service", Kind::Native, &me),
        ]);
        assert!(ok);
        assert_eq!(detail, "hooks, service");
        let (ok, _, hint) = references_check(&[
            r("hooks", Kind::Python, "python"),
            r("MCP server", Kind::Native, "/gone/cc-telemetry"),
        ]);
        assert!(!ok);
        assert!(
            hint.contains("hooks still run(s) the Python agent"),
            "{hint}"
        );
        assert!(
            hint.contains("MCP server point(s) at a copy that is gone"),
            "{hint}"
        );
        assert!(hint.ends_with("Run: cc-telemetry migrate"));
    }
}
