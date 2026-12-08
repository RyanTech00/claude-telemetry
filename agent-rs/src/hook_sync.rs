//! The Claude Code hook's sync (port of `hook_sync.py`).
//!
//! `cc-telemetry hook-sync` runs one sync cycle and exits;
//! `cc-telemetry hook-sync --detach` (what the Stop / SessionEnd hooks run)
//! starts that in the background and returns at once. A lock file debounces
//! both: nothing happens if the last hook sync started less than
//! `MIN_INTERVAL_S` seconds ago. Same lock file and log file as the Python
//! agent, so both agents share the debounce during the switch.

use crate::config;
use crate::logging;
use crate::sync::{self, CycleOpts, Mode};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const LOCK_NAME: &str = ".hook_lock";
/// Minimum gap between hook syncs.
pub const MIN_INTERVAL_S: u64 = 120;
pub const LOG_FILE: &str = "hooks.log";

pub fn lock_file() -> PathBuf {
    config::config_dir().join(LOCK_NAME)
}

/// False if a sync happened less than `MIN_INTERVAL_S` ago (a lock touched
/// in the future counts as recent, as `time.time() - mtime < 120` does).
pub fn should_sync(lock: &Path, now: SystemTime) -> bool {
    let Ok(mtime) = std::fs::metadata(lock).and_then(|m| m.modified()) else {
        return true;
    };
    match now.duration_since(mtime) {
        Ok(age) => age >= Duration::from_secs(MIN_INTERVAL_S),
        Err(_) => false,
    }
}

/// `Path.touch()`: create the lock, or set its modification time to now.
pub fn touch_lock(lock: &Path) -> std::io::Result<()> {
    if let Some(dir) = lock.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(lock)?;
    f.set_modified(SystemTime::now())
}

/// Re-run this program as `hook-sync` in the background, outliving the hook.
/// No stdin/stdout/stderr are inherited, so the shell that runs the hook
/// (Git Bash, cmd, the VS Code extension) is not kept waiting on a pipe; the
/// working folder is the home folder, so the project folder is not held.
fn spawn_detached() -> std::io::Result<()> {
    let _ = std::env::set_current_dir(config::home_dir());
    crate::util::spawn_detached(&crate::util::background_exe(), &["hook-sync"])
}

/// One sync cycle; the line to log.
fn run_hook_sync(config: &config::Config) -> Result<String, String> {
    let report = sync::run_cycle(config, &CycleOpts::new(Mode::Hook))?;
    let (total, parts) = crate::daemon::describe(&report);
    Ok(format!("Hook sync complete: {total} records ({parts})"))
}

pub fn cmd_hook_sync(args: &[String]) -> i32 {
    let detach = args.iter().any(|a| a == "--detach");
    logging::init(LOG_FILE, false, false);
    let lock = lock_file();

    if detach {
        // Cheap debounce check first, so a burst of Stop events does not
        // spawn a burst of processes.
        if !should_sync(&lock, SystemTime::now()) {
            return 0;
        }
        if let Err(e) = spawn_detached() {
            logging::error(&format!("Could not start background hook sync: {e}"));
        }
        return 0;
    }

    if !should_sync(&lock, SystemTime::now()) {
        logging::debug(&format!(
            "Skipping — last hook sync < {MIN_INTERVAL_S}s ago"
        ));
        return 0;
    }
    if let Err(e) = touch_lock(&lock) {
        logging::warn(&format!("Could not touch {}: {e}", lock.display()));
    }
    crate::updater::cleanup_old_binaries(&crate::updater::exe_dir());

    let path = config::config_file();
    if !path.exists() {
        logging::warn("Config not found — run 'cc-telemetry setup' first");
        return 0;
    }
    let result = config::Config::load(&path).and_then(|c| run_hook_sync(&c));
    match result {
        Ok(line) => logging::info(&line),
        Err(e) => logging::error(&format!("Hook sync failed: {e}")),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "cc-telemetry-test-hook-{}",
            crate::util::hex(&crate::util::random_bytes::<6>())
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn debounce() {
        let d = temp();
        let lock = d.join("sub").join(LOCK_NAME);
        let now = SystemTime::now();
        assert!(should_sync(&lock, now), "no lock yet");
        touch_lock(&lock).unwrap();
        assert!(!should_sync(&lock, now + Duration::from_secs(5)));
        assert!(!should_sync(&lock, now + Duration::from_secs(119)));
        assert!(should_sync(&lock, now + Duration::from_secs(121)));
        assert!(
            !should_sync(&lock, now - Duration::from_secs(3600)),
            "lock in the future"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn touch_moves_an_old_lock_forward() {
        let d = temp();
        let lock = d.join(LOCK_NAME);
        touch_lock(&lock).unwrap();
        let f = std::fs::OpenOptions::new()
            .append(true)
            .open(&lock)
            .unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(600))
            .unwrap();
        drop(f);
        assert!(should_sync(&lock, SystemTime::now()));
        touch_lock(&lock).unwrap();
        assert!(!should_sync(&lock, SystemTime::now()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
