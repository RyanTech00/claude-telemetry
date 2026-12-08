//! The logon service: Task Scheduler, launchd, systemd (port of `cli.py`).
//!
//! Same names as the Python agent (task `ClaudeUsageTracker`, LaunchAgent
//! `com.cc-telemetry`, systemd user unit `cc-telemetry`), so installing here
//! replaces the Python agent's service instead of adding a second one. The
//! service now runs `<this program> daemon --interval N` (on Windows the
//! windowless `cc-telemetryw.exe`, which `pythonw.exe` was before).

use crate::claude_settings::Kind;
use crate::config;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const TASK_NAME: &str = "ClaudeUsageTracker";
pub const LAUNCHD_LABEL: &str = "com.cc-telemetry";
pub const SYSTEMD_UNIT: &str = "cc-telemetry";
pub const DEFAULT_INTERVAL: u64 = 15;

/// The installed service, as far as it can be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The command line it runs (program and arguments).
    pub command: String,
}

impl Installed {
    pub fn kind(&self) -> Option<Kind> {
        kind(&self.command)
    }

    /// Still `python -m claude_telemetry.daemon` (the Python agent).
    pub fn points_at_python(&self) -> bool {
        self.kind() == Some(Kind::Python)
    }

    /// The sync interval it runs with, if it can be read.
    pub fn interval(&self) -> Option<u64> {
        interval_of(&self.command)
    }
}

/// Who a service command runs: this program, the Python agent, or neither.
pub fn kind(command: &str) -> Option<Kind> {
    if command.contains("claude_telemetry") || command.contains("claude_tracker") {
        Some(Kind::Python)
    } else if command.to_ascii_lowercase().contains("cc-telemetry")
        && command.split_whitespace().any(|t| t == "daemon")
    {
        Some(Kind::Native)
    } else {
        None
    }
}

/// `-m claude_telemetry.daemon 15` or `daemon --interval 15` -> 15.
pub fn interval_of(command: &str) -> Option<u64> {
    let words: Vec<&str> = command.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if let Some(v) = w.strip_prefix("--interval=") {
            return v.parse().ok();
        }
        let next = words.get(i + 1).and_then(|v| v.parse().ok());
        if *w == "--interval" || w.ends_with(".daemon") {
            return next;
        }
    }
    None
}

fn run_capture(program: &str, args: &[&str]) -> Option<std::process::Output> {
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null());
    crate::util::no_window(&mut c);
    c.output().ok()
}

fn run_quiet(program: &str, args: &[&str]) -> bool {
    run_capture(program, args).is_some_and(|o| o.status.success())
}

/// The executable the service runs.
pub fn service_exe() -> PathBuf {
    crate::util::background_exe()
}

// ---------------------------------------------------------------------------
// What gets written (pure, tested)
// ---------------------------------------------------------------------------

/// `/TR` of the scheduled task.
pub fn windows_task_command(exe: &Path, interval: u64) -> String {
    format!("\"{}\" daemon --interval {interval}", exe.display())
}

/// The scheduled task, for `schtasks /Create /XML`. The logon trigger names
/// the user, which lets a standard (non-admin) account create it; `/SC
/// ONLOGON` asks for admin rights. Unlike the schtasks defaults, it keeps
/// running on battery and has no 72-hour time limit.
pub fn windows_task_xml(exe: &Path, interval: u64, user: Option<&str>) -> String {
    let user = user
        .map(|u| format!("<UserId>{}</UserId>", xml_escape(u)))
        .unwrap_or_default();
    let exe = xml_escape(&exe.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Claude Code usage tracker (cc-telemetry daemon)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      {user}
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      {user}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>daemon --interval {interval}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// `DOMAIN\user` of the current account, for the task's logon trigger.
fn windows_user() -> Option<String> {
    let name = std::env::var("USERNAME").ok().filter(|s| !s.is_empty())?;
    Some(
        match std::env::var("USERDOMAIN").ok().filter(|s| !s.is_empty()) {
            Some(d) => format!("{d}\\{name}"),
            None => name,
        },
    )
}

/// UTF-16 LE with a byte-order mark, the encoding the XML declares.
fn utf16_bom(s: &str) -> Vec<u8> {
    let mut b = vec![0xff, 0xfe];
    for u in s.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// `~/Library/LaunchAgents/com.cc-telemetry.plist`.
pub fn launchd_plist(exe: &Path, interval: u64, log: &Path) -> String {
    let exe = xml_escape(&exe.to_string_lossy());
    let log = xml_escape(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LAUNCHD_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>daemon</string>
        <string>--interval</string>
        <string>{interval}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#
    )
}

/// `~/.config/systemd/user/cc-telemetry.service`.
pub fn systemd_unit(exe: &Path, interval: u64) -> String {
    let mut e = exe.to_string_lossy().replace('%', "%%");
    if e.contains(' ') {
        e = format!("\"{}\"", e.replace('\\', "\\\\").replace('"', "\\\""));
    }
    format!(
        "[Unit]
Description=Claude Usage Tracker Daemon
After=network-online.target

[Service]
Type=simple
ExecStart={e} daemon --interval {interval}
Restart=on-failure
RestartSec=30

[Install]
WantedBy=default.target
"
    )
}

/// `<Command>` and `<Arguments>` of `schtasks /Query /XML` output.
pub fn parse_task_xml(xml: &str) -> Option<String> {
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let start = xml.find(&open)? + open.len();
        let end = xml[start..].find(&close)? + start;
        Some(xml_unescape(xml[start..end].trim()))
    };
    let command = tag("Command")?;
    Some(match tag("Arguments") {
        Some(a) if !a.is_empty() => format!("{command} {a}"),
        _ => command,
    })
}

/// The `ProgramArguments` strings of a plist, joined by spaces.
pub fn parse_plist_args(plist: &str) -> Option<String> {
    let start = plist.find("<key>ProgramArguments</key>")?;
    let rest = &plist[start..];
    let arr_end = rest.find("</array>")?;
    let arr = &rest[..arr_end];
    let mut out = Vec::new();
    let mut s = arr;
    while let Some(i) = s.find("<string>") {
        let after = &s[i + 8..];
        let j = after.find("</string>")?;
        out.push(xml_unescape(&after[..j]));
        s = &after[j..];
    }
    Some(out.join(" "))
}

/// The `ExecStart=` of a systemd unit.
pub fn parse_unit_exec(unit: &str) -> Option<String> {
    unit.lines()
        .find_map(|l| l.trim().strip_prefix("ExecStart="))
        .map(|s| s.trim().to_string())
}

// ---------------------------------------------------------------------------
// Per OS
// ---------------------------------------------------------------------------

fn plist_path() -> PathBuf {
    config::home_dir()
        .join("Library/LaunchAgents")
        .join(format!("{LAUNCHD_LABEL}.plist"))
}

fn unit_path() -> PathBuf {
    config::home_dir()
        .join(".config/systemd/user")
        .join(format!("{SYSTEMD_UNIT}.service"))
}

/// The installed service and what it runs; None when it is not installed.
pub fn installed() -> Option<Installed> {
    if cfg!(windows) {
        let o = run_capture("schtasks", &["/Query", "/TN", TASK_NAME, "/XML"])?;
        if !o.status.success() {
            return None;
        }
        let xml = decode_console(&o.stdout);
        Some(Installed {
            command: parse_task_xml(&xml).unwrap_or_default(),
        })
    } else if cfg!(target_os = "macos") {
        let text = std::fs::read_to_string(plist_path()).ok()?;
        Some(Installed {
            command: parse_plist_args(&text).unwrap_or_default(),
        })
    } else {
        let text = std::fs::read_to_string(unit_path()).ok()?;
        Some(Installed {
            command: parse_unit_exec(&text).unwrap_or_default(),
        })
    }
}

/// schtasks writes in the console code page or UTF-16, depending on the build.
fn decode_console(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && (bytes[0] == 0xff && bytes[1] == 0xfe || bytes.get(1) == Some(&0)) {
        let b = &bytes[if bytes[0] == 0xff { 2 } else { 0 }..];
        let wide: Vec<u16> = (0..b.len() / 2)
            .map(|i| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]))
            .collect();
        return String::from_utf16_lossy(&wide);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn is_installed() -> bool {
    installed().is_some()
}

/// The "Daemon running" check of `doctor`, as the Python agent did it:
/// the task exists (Windows), the plist exists (macOS), the unit is active (Linux).
pub fn daemon_running() -> bool {
    if cfg!(windows) {
        run_quiet("schtasks", &["/Query", "/TN", TASK_NAME, "/FO", "LIST"])
    } else if cfg!(target_os = "macos") {
        plist_path().exists()
    } else {
        run_capture("systemctl", &["--user", "is-active", SYSTEMD_UNIT])
            .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "active")
    }
}

/// Install (or replace) the service and start it. Returns the lines to print.
///
/// `restart`: stop a running instance first so the new command takes over
/// now. Off when called from a process the service itself started (the
/// Python shim's first-run migration), which stopping would kill; the new
/// command then takes over at the next logon.
pub fn install(interval: u64, restart: bool) -> Result<Vec<String>, String> {
    let exe = service_exe();
    let mut out = Vec::new();
    if cfg!(windows) {
        let existed = is_installed();
        let xml = windows_task_xml(&exe, interval, windows_user().as_deref());
        let dir = config::config_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!("task.{}.xml", std::process::id()));
        std::fs::write(&file, utf16_bom(&xml)).map_err(|e| format!("{}: {e}", file.display()))?;
        let o = run_capture(
            "schtasks",
            &[
                "/Create",
                "/TN",
                TASK_NAME,
                "/XML",
                &file.to_string_lossy(),
                "/F",
            ],
        );
        let _ = std::fs::remove_file(&file);
        let o = o.ok_or("could not run schtasks")?;
        if !o.status.success() {
            let msg = decode_console(&o.stderr).trim().to_string();
            return Err(if existed {
                format!(
                    "{msg} (the {TASK_NAME} task was probably created from an administrator \
                     prompt: run this once from one, or delete the task there with \
                     schtasks /Delete /TN {TASK_NAME} /F)"
                )
            } else {
                msg
            });
        }
        out.push(format!("Windows Task Scheduler task created: {TASK_NAME}"));
        out.push("The daemon will start automatically on login.".into());
        if existed && restart {
            run_quiet("schtasks", &["/End", "/TN", TASK_NAME]);
        }
        if run_quiet("schtasks", &["/Run", "/TN", TASK_NAME]) {
            out.push("Daemon started.".into());
        }
    } else if cfg!(target_os = "macos") {
        let path = plist_path();
        let existed = path.exists();
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        if existed && restart {
            run_quiet("launchctl", &["unload", &path.to_string_lossy()]);
        }
        let log = config::config_dir().join("daemon.log");
        std::fs::write(&path, launchd_plist(&exe, interval, &log))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        out.push(format!("LaunchAgent installed: {}", path.display()));
        if !existed || restart {
            run_quiet("launchctl", &["load", &path.to_string_lossy()]);
            out.push("Daemon started and will auto-start on login.".into());
        } else {
            out.push("It takes over at the next login.".into());
        }
    } else {
        let path = unit_path();
        let existed = path.exists();
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&path, systemd_unit(&exe, interval))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        run_quiet("systemctl", &["--user", "daemon-reload"]);
        run_quiet("systemctl", &["--user", "enable", "--now", SYSTEMD_UNIT]);
        if existed && restart {
            run_quiet("systemctl", &["--user", "restart", SYSTEMD_UNIT]);
        }
        out.push(format!("systemd service installed: {}", path.display()));
        out.push("Daemon started and enabled on login.".into());
    }
    Ok(out)
}

/// Stop and remove the service. Returns the lines to print.
pub fn uninstall() -> Vec<String> {
    if cfg!(windows) {
        run_quiet("schtasks", &["/End", "/TN", TASK_NAME]);
        run_quiet("schtasks", &["/Delete", "/TN", TASK_NAME, "/F"]);
        vec!["Windows Task Scheduler task removed.".into()]
    } else if cfg!(target_os = "macos") {
        let path = plist_path();
        if path.exists() {
            run_quiet("launchctl", &["unload", &path.to_string_lossy()]);
            let _ = std::fs::remove_file(&path);
            vec!["LaunchAgent removed.".into()]
        } else {
            vec!["LaunchAgent not found.".into()]
        }
    } else {
        run_quiet("systemctl", &["--user", "disable", "--now", SYSTEMD_UNIT]);
        let path = unit_path();
        if path.exists() {
            let _ = std::fs::remove_file(&path);
            run_quiet("systemctl", &["--user", "daemon-reload"]);
        }
        vec!["systemd service removed.".into()]
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn no_args(args: &[String]) -> Option<i32> {
    args.first().map(|a| {
        eprintln!("Error: No such option: {a}");
        2
    })
}

/// `cc-telemetry install-service`.
pub fn cmd_install_service(args: &[String]) -> i32 {
    if let Some(c) = no_args(args) {
        return c;
    }
    match install(DEFAULT_INTERVAL, true) {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            println!("ERROR: {e}");
            1
        }
    }
}

/// `cc-telemetry uninstall-service`.
pub fn cmd_uninstall_service(args: &[String]) -> i32 {
    if let Some(c) = no_args(args) {
        return c;
    }
    for l in uninstall() {
        println!("{l}");
    }
    0
}

/// `cc-telemetry service-status`.
pub fn cmd_service_status(args: &[String]) -> i32 {
    if let Some(c) = no_args(args) {
        return c;
    }
    if cfg!(windows) {
        match run_capture("schtasks", &["/Query", "/TN", TASK_NAME, "/FO", "LIST"]) {
            Some(o) if o.status.success() => {
                println!("Service: INSTALLED (Windows Task Scheduler)");
                println!("{}", decode_console(&o.stdout));
            }
            _ => println!("Service: NOT INSTALLED"),
        }
    } else if cfg!(target_os = "macos") {
        if plist_path().exists() {
            match run_capture("launchctl", &["list", LAUNCHD_LABEL]) {
                Some(o) if o.status.success() => {
                    println!("Service: RUNNING (launchd)");
                    println!("{}", String::from_utf8_lossy(&o.stdout));
                }
                _ => println!("Service: INSTALLED but NOT RUNNING"),
            }
        } else {
            println!("Service: NOT INSTALLED");
        }
    } else {
        let status = run_capture("systemctl", &["--user", "is-active", SYSTEMD_UNIT])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        println!("Service: {} (systemd)", status.to_uppercase());
        if status == "active" {
            let _ = Command::new("systemctl")
                .args(["--user", "status", SYSTEMD_UNIT, "--no-pager"])
                .status();
        }
    }
    if let Some(i) = installed() {
        if i.points_at_python() {
            println!("It still runs the old Python agent. Run: cc-telemetry migrate");
        }
    }

    match config::load() {
        Ok(c) => {
            println!(
                "\nMachine: {}",
                crate::setup::py_str(c.get("machine_name"), "None")
            );
            crate::setup::print_last_sync(&c);
            let log = crate::logging::log_dir().join("daemon.log");
            if log.exists() {
                println!("\nLog file: {}", log.display());
            }
        }
        Err(_) => println!("\nNot configured. Run 'cc-telemetry setup' first."),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_command() {
        let exe = Path::new(r"C:\Users\TestUser\AppData\Local\cc-telemetry\cc-telemetryw.exe");
        assert_eq!(
            windows_task_command(exe, 15),
            r#""C:\Users\TestUser\AppData\Local\cc-telemetry\cc-telemetryw.exe" daemon --interval 15"#
        );
    }

    #[test]
    fn task_xml_round_trip() {
        let exe = Path::new(r"C:\Users\TestUser\.claude-telemetry\bin\cc-telemetryw.exe");
        let xml = windows_task_xml(exe, 15, Some(r"PC&CO\TestUser"));
        assert_eq!(parse_task_xml(&xml).unwrap(), windows_task_command(exe, 15));
        assert_eq!(
            xml.matches(r"<UserId>PC&amp;CO\TestUser</UserId>").count(),
            2
        );
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(!windows_task_xml(exe, 15, None).contains("UserId"));
        let b = utf16_bom("<a>");
        assert_eq!(b, [0xff, 0xfe, b'<', 0, b'a', 0, b'>', 0]);
    }

    #[test]
    fn reads_python_task_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Actions Context="Author">
    <Exec>
      <Command>"C:\Python313\pythonw.exe"</Command>
      <Arguments>-m claude_telemetry.daemon 15</Arguments>
    </Exec>
  </Actions>
</Task>"#;
        let i = Installed {
            command: parse_task_xml(xml).unwrap(),
        };
        assert_eq!(
            i.command,
            r#""C:\Python313\pythonw.exe" -m claude_telemetry.daemon 15"#
        );
        assert!(i.points_at_python());
        assert_eq!(i.interval(), Some(15));

        let native = Installed {
            command: windows_task_command(Path::new(r"C:\Tools\cc-telemetryw.exe"), 30),
        };
        assert_eq!(native.kind(), Some(Kind::Native));
        assert_eq!(native.interval(), Some(30));
        assert_eq!(
            crate::claude_settings::command_exe(&native.command),
            r"C:\Tools\cc-telemetryw.exe"
        );
    }

    #[test]
    fn plist_round_trip() {
        let p = launchd_plist(
            Path::new("/Users/TestUser/.claude-telemetry/bin/cc-telemetry"),
            15,
            Path::new("/Users/TestUser/.claude-telemetry/daemon.log"),
        );
        assert!(p.contains("<string>com.cc-telemetry</string>"));
        assert_eq!(
            parse_plist_args(&p).unwrap(),
            "/Users/TestUser/.claude-telemetry/bin/cc-telemetry daemon --interval 15"
        );
        let old = "<key>ProgramArguments</key>\n<array>\n<string>/usr/bin/python3</string>\n<string>-m</string>\n<string>claude_telemetry.daemon</string>\n<string>15</string>\n</array>";
        let cmd = parse_plist_args(old).unwrap();
        assert_eq!(kind(&cmd), Some(Kind::Python));
        assert_eq!(interval_of(&cmd), Some(15));
        assert!(
            launchd_plist(Path::new("/a&b/cc-telemetry"), 15, Path::new("/l"))
                .contains("/a&amp;b/")
        );
    }

    #[test]
    fn unit_round_trip() {
        let u = systemd_unit(Path::new("/home/testuser/.local/bin/cc-telemetry"), 15);
        assert!(
            u.contains("ExecStart=/home/testuser/.local/bin/cc-telemetry daemon --interval 15\n")
        );
        assert_eq!(kind(&parse_unit_exec(&u).unwrap()), Some(Kind::Native));
        let spaced = systemd_unit(Path::new("/opt/my tools/cc-telemetry"), 5);
        assert!(spaced.contains("ExecStart=\"/opt/my tools/cc-telemetry\" daemon --interval 5"));
        let old = "[Service]\nExecStart=/usr/bin/python3 -m claude_telemetry.daemon 15\n";
        assert_eq!(kind(&parse_unit_exec(old).unwrap()), Some(Kind::Python));
    }

    #[test]
    fn decodes_utf16() {
        let s: Vec<u8> = "<Command>x</Command>"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(parse_task_xml(&decode_console(&s)).unwrap(), "x");
    }
}
