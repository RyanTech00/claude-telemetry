//! Small helpers shared by every command: argument parsing, ids, time,
//! machine facts and child processes that never open a console window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Parsed command-line flags of one subcommand.
#[derive(Debug, Default)]
pub struct Args {
    pub positional: Vec<String>,
    flags: HashMap<String, Option<String>>,
}

impl Args {
    /// `with_value` lists the flags that take a value (`--interval 15` or
    /// `--interval=15`). Short aliases are given as `"-v=--verbose"`.
    pub fn parse(
        args: &[String],
        with_value: &[&str],
        aliases: &[(&str, &str)],
    ) -> Result<Args, String> {
        let mut out = Args::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if !a.starts_with('-') || a == "-" {
                out.positional.push(a.clone());
                continue;
            }
            let (name, inline) = match a.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
                _ => (a.clone(), None),
            };
            let name = aliases
                .iter()
                .find(|(s, _)| *s == name)
                .map(|(_, l)| l.to_string())
                .unwrap_or(name);
            if with_value.contains(&name.as_str()) {
                let v = match inline {
                    Some(v) => v,
                    None => it.next().cloned().ok_or(format!("{name} needs a value"))?,
                };
                out.flags.insert(name, Some(v));
            } else {
                out.flags.insert(name, None);
            }
        }
        Ok(out)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags.get(name).and_then(|v| v.as_deref())
    }

    /// Flags that are not in `known` (to reject typos).
    pub fn unknown(&self, known: &[&str]) -> Vec<String> {
        self.flags
            .keys()
            .filter(|k| !known.contains(&k.as_str()))
            .cloned()
            .collect()
    }
}

/// UTC now as Python's `datetime.now(timezone.utc).isoformat()`.
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false)
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("OS random source");
    b
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A random UUID v4, as `str(uuid.uuid4())`.
pub fn uuid4() -> String {
    let mut b = random_bytes::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}

/// `platform.node()`.
pub fn hostname() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{
            ComputerNameDnsHostname, GetComputerNameExW,
        };
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        // SAFETY: buf and len describe a valid writable buffer.
        if unsafe { GetComputerNameExW(ComputerNameDnsHostname, buf.as_mut_ptr(), &mut len) } != 0 {
            return String::from_utf16_lossy(&buf[..len as usize]);
        }
        std::env::var("COMPUTERNAME").unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        if let Ok(s) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
            return s.trim().to_string();
        }
        output("hostname", &[]).unwrap_or_default()
    }
}

/// `config.detect_os()`: "Windows 10.0.26100", "macOS 15.1", "Linux 6.8.0".
pub fn detect_os() -> String {
    if cfg!(windows) {
        // "Microsoft Windows [Version 10.0.26100.1234]" -> "10.0.26100"
        let v = output("cmd", &["/c", "ver"]).unwrap_or_default();
        let ver = v
            .split("Version ")
            .nth(1)
            .map(|s| {
                s.trim_end_matches(']')
                    .split('.')
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .unwrap_or_default();
        format!("Windows {ver}")
    } else if cfg!(target_os = "macos") {
        format!(
            "macOS {}",
            output("sw_vers", &["-productVersion"]).unwrap_or_default()
        )
    } else {
        format!("Linux {}", output("uname", &["-r"]).unwrap_or_default())
    }
}

/// Run a program and return its trimmed stdout when it succeeds.
pub fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    no_window(&mut c);
    let o = c.output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Never flash a console window for a child process (Windows).
pub fn no_window(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Start `exe args` in the background, detached from this process and its
/// console, with no window; returns at once.
pub fn spawn_detached(exe: &std::path::Path, args: &[&str]) -> std::io::Result<()> {
    let mut c = Command::new(exe);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn().map(|_| ())
}

/// `create_dir_all`, owner-only (0700) on Unix for the folders it creates.
pub fn create_private_dir_all(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Write a new file that only the owner can read (0600 on Unix). Anything
/// already at `path` (a leftover temp file) is removed first, so the mode
/// always applies and a planted link is never followed.
pub fn write_new_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(data)
}

/// Best effort: on Unix, drop group/other permission bits from `path`
/// (`mode` is 0o600 for files, 0o700 for folders). Errors are ignored.
pub fn tighten_permissions(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let loose = std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o077 != 0);
        if loose {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

/// Point a Python child at a private working folder (the config folder), so
/// a `json.py` planted in whatever folder we were started from is never
/// imported (`python -c` and `-m` put the current folder on `sys.path`).
pub fn python_private_cwd(c: &mut Command) -> &mut Command {
    let dir = crate::config::config_dir();
    let _ = create_private_dir_all(&dir);
    c.current_dir(dir)
}

/// This program's path.
pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("cc-telemetry"))
}

/// The windowless twin (`cc-telemetryw.exe`) next to this program on Windows,
/// for the logon task and background runs; the program itself elsewhere.
pub fn background_exe() -> PathBuf {
    let exe = current_exe();
    if cfg!(windows) {
        let w = exe.with_file_name("cc-telemetryw.exe");
        if w.exists() {
            return w;
        }
    }
    exe
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_flags() {
        let a = Args::parse(
            &s(&["--interval", "5", "-v", "--name=pc", "x"]),
            &["--interval", "--name"],
            &[("-v", "--verbose")],
        )
        .unwrap();
        assert_eq!(a.value("--interval"), Some("5"));
        assert_eq!(a.value("--name"), Some("pc"));
        assert!(a.flag("--verbose"));
        assert_eq!(a.positional, vec!["x"]);
        assert!(a.unknown(&["--interval", "--name", "--verbose"]).is_empty());
    }

    #[test]
    fn uuid_shape() {
        let u = uuid4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }
}
