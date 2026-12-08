//! Command dispatch. Same commands and flags as the Python `cc-telemetry`,
//! plus the entry points its `python -m claude_telemetry.<module>` commands had.

use crate::{collect as collect_all, report, scan};
use std::time::Instant;

pub const USAGE: &str = "\
cc-telemetry - Claude Code usage tracker agent

USAGE: cc-telemetry <command> [options]

Setup:
  setup              Configure this machine (Supabase, hooks, status line, MCP, service)
  setup-hooks        Sync after every Claude Code answer (Stop/SessionEnd hooks)
  setup-statusline   Show usage and plan limits in Claude Code's status line
  setup-mcp          Register the MCP server in Claude Code
  install-service    Start the daemon at logon (Task Scheduler / launchd / systemd)
  uninstall-service  Remove that service
  migrate            Point hooks, status line, MCP and service at this program
  uninstall          Remove everything this tool set up

Use:
  sync               Collect usage and send it to Supabase now
  daemon             Sync every N minutes (--interval, --background)
  status             Machine and last sync times
  local              Local usage tables (--daily, --sessions, --projects)
  doctor             Check the installation
  hook-status        Show the hooks state
  service-status     Show the service state
  update             Update this program (--check, --version X)
  collect            Print the collected records as JSON (debugging)

Called by Claude Code and the service:
  hook-sync          The hook (--detach returns at once)
  statusline         The status line command (reads JSON on stdin)
  mcp                The MCP server (stdio)

  --version          Print the version
";

/// Commands not ported yet answer this way.
pub fn not_ported(name: &str) -> i32 {
    eprintln!("{name}: not available in this build yet");
    3
}

pub fn main(args: Vec<String>) -> i32 {
    let rest = if args.is_empty() {
        &args[..]
    } else {
        &args[1..]
    };
    crate::setup::before_command(args.first().map(String::as_str));
    match args.first().map(String::as_str) {
        Some("--version" | "-V" | "version") => {
            println!("cc-telemetry, version {}", crate::util::VERSION);
            0
        }
        Some("--help" | "-h" | "help") | None => {
            print!("{USAGE}");
            0
        }
        Some("collect") => collect(rest),
        Some("sync") => crate::sync::cmd_sync(rest),
        Some("daemon") => crate::daemon::cmd_daemon(rest),
        Some("hook-sync") => crate::hook_sync::cmd_hook_sync(rest),
        Some("statusline") => crate::statusline::cmd_statusline(rest),
        Some("mcp") => crate::mcp::cmd_mcp(rest),
        Some("update") => crate::updater::cmd_update(rest),
        Some("setup") => crate::setup::cmd_setup(rest),
        Some("uninstall") => crate::setup::cmd_uninstall(rest),
        Some("status") => crate::setup::cmd_status(rest),
        Some("local") => crate::setup::cmd_local(rest),
        Some("setup-hooks") => crate::claude_settings::cmd_setup_hooks(rest),
        Some("setup-statusline") => crate::claude_settings::cmd_setup_statusline(rest),
        Some("setup-mcp") => crate::claude_settings::cmd_setup_mcp(rest),
        Some("hook-status") => crate::claude_settings::cmd_hook_status(rest),
        Some("install-service") => crate::service::cmd_install_service(rest),
        Some("uninstall-service") => crate::service::cmd_uninstall_service(rest),
        Some("service-status") => crate::service::cmd_service_status(rest),
        Some("doctor") => crate::doctor::cmd_doctor(rest),
        Some("migrate") => crate::migrate::cmd_migrate(rest),
        Some(other) => {
            eprintln!("Error: No such command '{other}'.\n\n{USAGE}");
            2
        }
    }
}

fn collect(args: &[String]) -> i32 {
    let mut since = None;
    let mut only = None;
    let mut timings = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--since" => since = it.next().cloned(),
            "--only" => only = it.next().cloned(),
            "--timings" => timings = true,
            other => {
                eprintln!("unknown option: {other}");
                return 2;
            }
        }
    }
    let want = |k: &str| only.as_deref().is_none_or(|o| o == k);

    let t0 = Instant::now();
    let roots = scan::project_roots();
    let c = collect_all(&roots);
    let (files, priced) = (&c.files, &c.priced);
    let t_read = t0.elapsed();

    let now = chrono::Utc::now().timestamp_millis();
    let mut out = serde_json::Map::new();
    if want("daily") {
        out.insert(
            "daily".into(),
            serde_json::to_value(report::daily(priced, files, since.as_deref())).unwrap(),
        );
    }
    if want("sessions") {
        out.insert(
            "sessions".into(),
            serde_json::to_value(report::sessions(priced, files)).unwrap(),
        );
    }
    if want("blocks") {
        out.insert(
            "blocks".into(),
            serde_json::to_value(report::blocks(priced, now)).unwrap(),
        );
    }
    let t_report = t0.elapsed();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::Value::Object(out)).unwrap()
    );
    if timings {
        eprintln!(
            "files={} entries={} unique={} | read+dedupe+price {:?}, reports {:?}",
            files.len(),
            c.entries_read,
            priced.len(),
            t_read,
            t_report - t_read
        );
    }
    0
}
