//! Rotating log files in `~/.claude-telemetry/logs/` (10 MB x 5, as before),
//! in the Python format `2026-01-02 03:04:05,678 [INFO] message`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 10 * 1024 * 1024;
const BACKUP_COUNT: u32 = 5;

struct Sink {
    path: PathBuf,
    file: File,
    verbose: bool,
    echo: bool,
}

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

pub fn log_dir() -> PathBuf {
    crate::config::config_dir().join("logs")
}

/// Send log lines to `logs/<name>`; `echo` also prints them to stderr.
pub fn init(name: &str, verbose: bool, echo: bool) {
    let dir = log_dir();
    let _ = crate::util::create_private_dir_all(&dir);
    crate::util::tighten_permissions(&dir, 0o700);
    let path = dir.join(name);
    if let Ok(file) = open_log(&path) {
        crate::util::tighten_permissions(&path, 0o600);
        *SINK.lock().unwrap() = Some(Sink {
            path,
            file,
            verbose,
            echo,
        });
    }
}

/// Append to a log; a new one is owner-only (0600) on Unix.
fn open_log(path: &std::path::Path) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

fn rotate(s: &mut Sink) {
    for i in (1..BACKUP_COUNT).rev() {
        let from = PathBuf::from(format!("{}.{i}", s.path.display()));
        if from.exists() {
            let _ = std::fs::rename(&from, format!("{}.{}", s.path.display(), i + 1));
        }
    }
    let _ = std::fs::rename(&s.path, format!("{}.1", s.path.display()));
    if let Ok(f) = open_log(&s.path) {
        s.file = f;
    }
}

pub fn write(level: &str, msg: &str) {
    let mut g = SINK.lock().unwrap();
    let Some(s) = g.as_mut() else {
        if level != "DEBUG" {
            eprintln!("[{level}] {msg}");
        }
        return;
    };
    if level == "DEBUG" && !s.verbose {
        return;
    }
    let now = chrono::Local::now();
    let line = format!(
        "{},{:03} [{level}] {msg}\n",
        now.format("%Y-%m-%d %H:%M:%S"),
        now.timestamp_subsec_millis()
    );
    if s.file
        .metadata()
        .map(|m| m.len() + line.len() as u64 > MAX_BYTES)
        .unwrap_or(false)
    {
        rotate(s);
    }
    let _ = s.file.write_all(line.as_bytes());
    if s.echo {
        eprint!("{line}");
    }
}

pub fn debug(msg: &str) {
    write("DEBUG", msg)
}
pub fn info(msg: &str) {
    write("INFO", msg)
}
pub fn warn(msg: &str) {
    write("WARNING", msg)
}
pub fn error(msg: &str) {
    write("ERROR", msg)
}
