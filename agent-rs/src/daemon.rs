//! The background sync loop (port of `daemon.py`) and `daemon --background`
//! (the old `cli._start_background_daemon`).
//!
//! `cc-telemetry daemon [--interval N] [N] [--verbose|-v] [--background]`;
//! the positional `N` is what `python -m claude_telemetry.daemon N` passed.
//!
//! Like the Python daemon there is no single-instance lock: the service runs
//! one, and the hook debounces itself (`hook_sync.rs`).

use crate::alerts_check::AlertsCheck;
use crate::config::{self, Config};
use crate::limits_watch::LimitsWatcher;
use crate::logging;
use crate::sync::{self, CycleOpts, CycleReport, Mode};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub const LOG_FILE: &str = "daemon.log";
pub const DEFAULT_INTERVAL: u64 = 15;
pub const UPDATE_CHECK_EVERY_S: f64 = 60.0;
pub const MAX_BACKOFF_S: u64 = 3600;

#[derive(Debug, PartialEq, Eq)]
pub struct DaemonArgs {
    pub interval: u64,
    pub verbose: bool,
    pub background: bool,
}

pub fn parse_args(args: &[String]) -> Result<DaemonArgs, String> {
    let a = crate::util::Args::parse(args, &["--interval"], &[("-v", "--verbose")])?;
    let bad = a.unknown(&["--interval", "--verbose", "--background"]);
    if !bad.is_empty() {
        return Err(format!("No such option: {}", bad.join(", ")));
    }
    if a.positional.len() > 1 {
        return Err(format!(
            "Got unexpected extra arguments ({})",
            a.positional[1..].join(" ")
        ));
    }
    let raw = a
        .value("--interval")
        .or(a.positional.first().map(String::as_str));
    let interval = match raw {
        None => DEFAULT_INTERVAL,
        Some(s) => match s.parse::<u64>() {
            Ok(n) if n > 0 => n,
            _ => {
                return Err(format!(
                    "Invalid interval: {s:?} is not a whole number of minutes (1 or more)."
                ))
            }
        },
    };
    Ok(DaemonArgs {
        interval,
        verbose: a.flag("--verbose"),
        background: a.flag("--background"),
    })
}

/// "k=v, k=v" and the total, as the Python log lines print them.
pub fn describe(report: &CycleReport) -> (usize, String) {
    let total = report.iter().map(|(_, n)| n).sum();
    let parts: Vec<String> = report.iter().map(|(k, v)| format!("{k}={v}")).collect();
    (total, parts.join(", "))
}

/// With the hooks syncing after every answer the daemon is a backup: at
/// least 60 minutes.
pub fn effective_interval(config: &Config, interval: u64) -> u64 {
    if config.feature_on("hooks_configured", false) {
        interval.max(60)
    } else {
        interval
    }
}

/// The first retries after a failed sync: most failures are a computer that
/// just woke up and has no network for a moment.
pub const QUICK_RETRIES_S: [u64; 3] = [60, 120, 300];

/// Seconds until the next try: the quick retries (never slower than the
/// normal interval), then `min(interval * 60 * 2^n, 3600)`.
pub fn backoff_seconds(interval: u64, failures: u32) -> u64 {
    let quick = QUICK_RETRIES_S.len() as u32;
    if let Some(s) = QUICK_RETRIES_S.get(failures.saturating_sub(1) as usize) {
        return (*s).min(interval.saturating_mul(60));
    }
    let factor = 1u64.checked_shl(failures - quick - 1).unwrap_or(u64::MAX);
    interval
        .saturating_mul(60)
        .saturating_mul(factor)
        .min(MAX_BACKOFF_S)
}

// ---------------------------------------------------------------------------
// The loop, written against a Host so tests can drive it with a fake clock.
// ---------------------------------------------------------------------------

pub trait Host {
    /// Monotonic seconds.
    fn now(&self) -> f64;
    fn sleep(&mut self, seconds: f64);
    fn stop_requested(&self) -> bool;
    fn load_config(&self) -> Result<Config, String>;
    fn sync(&mut self, config: &Config, interval: u64) -> Result<CycleReport, String>;
    /// A requested update was installed: restart.
    fn check_update(&mut self, config: &Config) -> bool;
    fn tick_limits(&mut self, config: &Config);
    /// Once a minute: ask the dashboard for its alert checks when it is time
    /// (every 15 minutes, see `alerts_check`).
    fn tick_alerts(&mut self, _config: &Config) {}
    /// Once a minute: leftovers of an update; true when this program was
    /// replaced on disk (by hand or by pip) and should restart on it.
    fn housekeeping(&mut self) -> bool {
        false
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    Stopped,
    Restart,
}

/// The main loop with exponential backoff on failures.
pub fn run_loop(host: &mut dyn Host, interval: u64) -> Exit {
    let mut failures: u32 = 0;
    while !host.stop_requested() {
        // Reload config each cycle (picks up changes).
        let result = host.load_config().and_then(|c| {
            logging::info("Starting sync cycle...");
            host.sync(&c, interval)
        });
        let wait_s = match result {
            Ok(report) => {
                let (total, parts) = describe(&report);
                logging::info(&format!("Sync complete: {total} records ({parts})"));
                failures = 0;
                logging::debug(&format!("Next sync in {interval}m"));
                interval * 60
            }
            Err(e) => {
                failures = failures.saturating_add(1);
                let backoff = backoff_seconds(interval, failures);
                logging::error(&format!(
                    "Sync failed (attempt {failures}): {e}. Retrying in {backoff}s"
                ));
                backoff
            }
        };
        if wait(host, wait_s as f64) == Some(Exit::Restart) {
            return Exit::Restart;
        }
    }
    Exit::Stopped
}

/// Sleep until the next sync. Once a minute: look for update requests, and
/// let the limits watcher check whether the plan limits moved.
pub fn wait(host: &mut dyn Host, seconds: f64) -> Option<Exit> {
    let end = host.now() + seconds;
    while !host.stop_requested() {
        match host.load_config() {
            Ok(c) => {
                if host.check_update(&c) {
                    logging::info("Restarting on the new version...");
                    return Some(Exit::Restart);
                }
                host.tick_limits(&c);
                host.tick_alerts(&c);
            }
            Err(e) => logging::debug(&format!("Update check skipped: {e}")),
        }
        if host.housekeeping() {
            logging::info("This program was updated on disk. Restarting on the new version...");
            return Some(Exit::Restart);
        }
        let left = end - host.now();
        if left <= 0.0 {
            return None;
        }
        sleep_interruptible(host, left.min(UPDATE_CHECK_EVERY_S));
    }
    None
}

/// Sleep in 1-second steps so a stop request is seen quickly.
fn sleep_interruptible(host: &mut dyn Host, seconds: f64) {
    let end = host.now() + seconds;
    while host.now() < end {
        if host.stop_requested() {
            break;
        }
        let step = (end - host.now()).min(1.0);
        if step > 0.0 {
            host.sleep(step);
        }
    }
}

// ---------------------------------------------------------------------------
// Stopping: Ctrl-C / console close on Windows, SIGINT / SIGTERM on Unix.
// ---------------------------------------------------------------------------

static STOP: AtomicBool = AtomicBool::new(false);
static SIGNAL: AtomicI32 = AtomicI32::new(0);
static STOPPED: AtomicBool = AtomicBool::new(false);

fn signal_name(code: i32) -> &'static str {
    if cfg!(windows) {
        match code {
            0 => "SIGINT",
            1 => "SIGBREAK",
            2 => "CTRL_CLOSE_EVENT",
            5 => "CTRL_LOGOFF_EVENT",
            6 => "CTRL_SHUTDOWN_EVENT",
            _ => "a stop request",
        }
    } else {
        match code {
            2 => "SIGINT",
            15 => "SIGTERM",
            _ => "a stop request",
        }
    }
}

#[cfg(windows)]
mod stop {
    use super::{SIGNAL, STOP, STOPPED};
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::{BOOL, TRUE};
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    unsafe extern "system" fn on_ctrl(ctrl: u32) -> BOOL {
        SIGNAL.store(ctrl as i32, Ordering::SeqCst);
        STOP.store(true, Ordering::SeqCst);
        // Closing the console, logoff and shutdown end the process as soon as
        // this returns: give the loop a moment to log that it stopped.
        if ctrl >= 2 {
            for _ in 0..40 {
                if STOPPED.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        TRUE
    }

    pub fn install() {
        // SAFETY: registers a handler with the right signature for the whole
        // process lifetime.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), TRUE);
        }
    }
}

#[cfg(unix)]
mod stop {
    use super::{SIGNAL, STOP};
    use std::sync::atomic::Ordering;

    extern "C" {
        // From the C library every Rust program on Unix links; BSD semantics
        // (the handler stays installed, interrupted calls restart).
        fn signal(signum: i32, handler: usize) -> usize;
    }

    extern "C" fn on_signal(sig: i32) {
        // Only atomic stores here: async-signal-safe.
        SIGNAL.store(sig, Ordering::SeqCst);
        STOP.store(true, Ordering::SeqCst);
    }

    pub fn install() {
        // SAFETY: on_signal only touches atomics.
        unsafe {
            signal(2, on_signal as extern "C" fn(i32) as usize); // SIGINT
            signal(15, on_signal as extern "C" fn(i32) as usize); // SIGTERM
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod stop {
    pub fn install() {}
}

// ---------------------------------------------------------------------------
// The real host
// ---------------------------------------------------------------------------

/// Notices when this program's file on disk is replaced: the same new
/// size and modification time two checks in a row (so a file still being
/// written is not started).
struct BinaryWatch {
    path: PathBuf,
    start: Option<(SystemTime, u64)>,
    seen: Option<(SystemTime, u64)>,
}

impl BinaryWatch {
    fn new(path: PathBuf) -> BinaryWatch {
        let start = Self::stamp(&path);
        BinaryWatch {
            path,
            start,
            seen: None,
        }
    }

    fn stamp(p: &std::path::Path) -> Option<(SystemTime, u64)> {
        let m = std::fs::metadata(p).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    fn replaced(&mut self) -> bool {
        let Some(start) = self.start else {
            return false;
        };
        let now = Self::stamp(&self.path);
        match now {
            Some(s) if s != start => {
                let stable = self.seen == Some(s);
                self.seen = Some(s);
                stable && crate::updater::install_looks_complete(&self.path)
            }
            _ => {
                self.seen = None;
                false
            }
        }
    }
}

struct RealHost {
    t0: Instant,
    watcher: LimitsWatcher,
    alerts: AlertsCheck,
    verbose: bool,
    announced: std::cell::Cell<bool>,
    cleaned: bool,
    binary: BinaryWatch,
}

impl Host for RealHost {
    fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    fn sleep(&mut self, seconds: f64) {
        std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
    }

    fn stop_requested(&self) -> bool {
        let stop = STOP.load(Ordering::SeqCst);
        if stop && !self.announced.replace(true) {
            let name = signal_name(SIGNAL.load(Ordering::SeqCst));
            logging::info(&format!("Received {name}, shutting down gracefully..."));
        }
        stop
    }

    fn load_config(&self) -> Result<Config, String> {
        config::load()
    }

    fn sync(&mut self, config: &Config, interval: u64) -> Result<CycleReport, String> {
        let mut opts = CycleOpts::new(Mode::Daemon);
        opts.interval_minutes = Some(interval);
        opts.verbose = self.verbose;
        let r = sync::run_cycle(config, &opts);
        if r.is_ok() {
            crate::own_key::move_over(config);
        }
        r
    }

    fn check_update(&mut self, config: &Config) -> bool {
        crate::updater::check_and_update(config)
    }

    fn tick_limits(&mut self, config: &Config) {
        let _ = self.watcher.tick(config);
    }

    fn tick_alerts(&mut self, config: &Config) {
        let now = self.now();
        self.alerts.tick(now, config, &mut crate::alerts_check::ask);
    }

    fn housekeeping(&mut self) -> bool {
        if !self.cleaned {
            self.cleaned = crate::updater::cleanup_old_binaries(&crate::updater::exe_dir());
        }
        self.binary.replaced()
    }
}

/// Print log lines to the console too, unless this is the windowless twin
/// (the Python daemon did the same unless it ran under pythonw.exe).
fn has_console() -> bool {
    let exe = crate::util::current_exe();
    let stem = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    !stem.starts_with("cc-telemetryw")
}

/// `run_daemon`. Returns the exit code (a restart never returns).
pub fn run_daemon(interval_minutes: u64, verbose: bool) -> i32 {
    logging::init(LOG_FILE, verbose, has_console());

    let config = match config::load() {
        Ok(c) => c,
        Err(e) => {
            logging::error(&format!("Cannot start: {e}"));
            return 1;
        }
    };
    let machine_name = config.str("machine_name").unwrap_or("unknown").to_string();

    let interval = effective_interval(&config, interval_minutes);
    if interval != interval_minutes {
        logging::info(&format!(
            "Hooks detected — using {interval}m backup interval (was {interval_minutes}m)"
        ));
    }
    logging::info(&format!(
        "Daemon starting: machine={machine_name} interval={interval}m"
    ));

    stop::install();
    let exe = crate::updater::exe_dir().join(
        crate::util::current_exe()
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default(),
    );
    let mut host = RealHost {
        t0: Instant::now(),
        watcher: LimitsWatcher::new(),
        alerts: AlertsCheck::new(),
        verbose,
        announced: std::cell::Cell::new(false),
        cleaned: false,
        binary: BinaryWatch::new(exe),
    };
    std::thread::spawn(crate::chat::run);
    match run_loop(&mut host, interval) {
        Exit::Stopped => {
            logging::info("Daemon stopped.");
            STOPPED.store(true, Ordering::SeqCst);
            0
        }
        Exit::Restart => crate::updater::restart_daemon(interval, verbose),
    }
}

/// Start the daemon detached in the background (the windowless twin on
/// Windows) and return.
pub fn start_background(interval: u64, verbose: bool) -> i32 {
    let exe = crate::util::background_exe();
    let n = interval.to_string();
    let mut args = vec!["daemon", "--interval", n.as_str()];
    if verbose {
        args.push("--verbose");
    }
    match crate::util::spawn_detached(&exe, &args) {
        Ok(()) => {
            println!("Daemon started in background (interval: {interval}m)");
            println!("Log: {}", logging::log_dir().join(LOG_FILE).display());
            0
        }
        Err(e) => {
            eprintln!("Error: could not start the daemon: {e}");
            1
        }
    }
}

pub fn cmd_daemon(args: &[String]) -> i32 {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!(
                "Error: {e}\nUsage: cc-telemetry daemon [--interval N] [--verbose] [--background]"
            );
            return 2;
        }
    };
    if a.background {
        return start_background(a.interval, a.verbose);
    }
    run_daemon(a.interval, a.verbose)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        let d = |v: &[&str]| parse_args(&s(v)).unwrap();
        assert_eq!(d(&[]).interval, 15);
        assert_eq!(
            d(&["30"]).interval,
            30,
            "python -m claude_telemetry.daemon 30"
        );
        assert_eq!(d(&["--interval", "5"]).interval, 5);
        assert_eq!(
            d(&["--interval=7", "-v"]),
            DaemonArgs {
                interval: 7,
                verbose: true,
                background: false
            }
        );
        assert!(d(&["--background", "--verbose"]).background);
        assert!(parse_args(&s(&["--interval", "0"])).is_err());
        assert!(parse_args(&s(&["abc"])).is_err());
        assert!(parse_args(&s(&["--nope"])).is_err());
        assert!(parse_args(&s(&["1", "2"])).is_err());
    }

    #[test]
    fn hooks_make_it_a_backup() {
        let on = Config::parse(r#"{"features": {"hooks_configured": true}}"#).unwrap();
        let off = Config::parse(r#"{}"#).unwrap();
        assert_eq!(effective_interval(&on, 15), 60);
        assert_eq!(effective_interval(&on, 90), 90);
        assert_eq!(effective_interval(&off, 15), 15);
    }

    #[test]
    fn backoff() {
        // A computer that just woke up: soon, whatever the interval.
        for interval in [15, 60] {
            assert_eq!(backoff_seconds(interval, 1), 60);
            assert_eq!(backoff_seconds(interval, 2), 120);
            assert_eq!(backoff_seconds(interval, 3), 300);
        }
        // Still failing: slower and slower, an hour at most.
        assert_eq!(backoff_seconds(15, 4), 900);
        assert_eq!(backoff_seconds(15, 5), 1800);
        assert_eq!(backoff_seconds(15, 6), 3600);
        assert_eq!(backoff_seconds(15, 9), 3600);
        assert_eq!(backoff_seconds(60, 4), 3600);
        assert_eq!(backoff_seconds(1, 200), 3600);
        assert_eq!(backoff_seconds(1, 3), 60, "never slower than the interval");
    }

    #[test]
    fn describes_results() {
        let r = vec![("daily_usage".to_string(), 3), ("sessions".to_string(), 2)];
        assert_eq!(describe(&r), (5, "daily_usage=3, sessions=2".to_string()));
    }

    /// A virtual clock and scripted results.
    struct Fake {
        t: f64,
        stop_at: f64,
        syncs: VecDeque<Result<CycleReport, String>>,
        sync_times: Vec<f64>,
        update_checks: Vec<f64>,
        ticks: usize,
        update_at: Option<f64>,
        replaced_at: Option<f64>,
        config_ok: bool,
    }

    impl Fake {
        fn new(stop_at: f64) -> Fake {
            Fake {
                t: 0.0,
                stop_at,
                syncs: VecDeque::new(),
                sync_times: vec![],
                update_checks: vec![],
                ticks: 0,
                update_at: None,
                replaced_at: None,
                config_ok: true,
            }
        }
    }

    impl Host for Fake {
        fn now(&self) -> f64 {
            self.t
        }
        fn sleep(&mut self, seconds: f64) {
            assert!(seconds <= 1.0 + 1e-9, "sleeps in 1 s steps");
            self.t += seconds;
        }
        fn stop_requested(&self) -> bool {
            self.t >= self.stop_at
        }
        fn load_config(&self) -> Result<Config, String> {
            if self.config_ok {
                Ok(Config::default())
            } else {
                Err("Config not found".into())
            }
        }
        fn sync(&mut self, _c: &Config, _i: u64) -> Result<CycleReport, String> {
            self.sync_times.push(self.t);
            self.syncs.pop_front().unwrap_or(Ok(vec![]))
        }
        fn check_update(&mut self, _c: &Config) -> bool {
            self.update_checks.push(self.t);
            self.update_at.is_some_and(|u| self.t >= u)
        }
        fn tick_limits(&mut self, _c: &Config) {
            self.ticks += 1;
        }
        fn housekeeping(&mut self) -> bool {
            self.replaced_at.is_some_and(|u| self.t >= u)
        }
    }

    #[test]
    fn syncs_every_interval_and_checks_updates_every_minute() {
        let mut f = Fake::new(30.0 * 60.0 + 0.5);
        assert_eq!(run_loop(&mut f, 15), Exit::Stopped);
        assert_eq!(f.sync_times, vec![0.0, 900.0, 1800.0]);
        // At 0, 60, ..., 840 then again after the second sync.
        assert_eq!(f.update_checks[..3], [0.0, 60.0, 120.0]);
        assert!(f.update_checks.contains(&900.0));
        assert_eq!(f.ticks, f.update_checks.len());
    }

    #[test]
    fn failures_back_off_and_reset() {
        let mut f = Fake::new(10_000.0);
        f.syncs = VecDeque::from(vec![
            Err("offline".into()),
            Err("offline".into()),
            Ok(vec![]),
            Err("offline".into()),
        ]);
        run_loop(&mut f, 15);
        assert_eq!(f.sync_times[..5], [0.0, 60.0, 180.0, 1080.0, 1140.0]);
    }

    #[test]
    fn missing_config_counts_as_a_failure() {
        let mut f = Fake::new(1000.0);
        f.config_ok = false;
        run_loop(&mut f, 1);
        assert!(f.sync_times.is_empty());
        assert!(f.update_checks.is_empty(), "no config, no update check");
    }

    #[test]
    fn an_installed_update_restarts() {
        let mut f = Fake::new(10_000.0);
        f.update_at = Some(125.0);
        assert_eq!(run_loop(&mut f, 15), Exit::Restart);
        assert_eq!(f.t, 180.0);
        assert_eq!(f.sync_times.len(), 1);
    }

    #[test]
    fn a_binary_replaced_on_disk_restarts() {
        let mut f = Fake::new(10_000.0);
        f.replaced_at = Some(61.0);
        assert_eq!(run_loop(&mut f, 15), Exit::Restart);
        assert_eq!(f.t, 120.0);
    }

    #[test]
    fn stop_is_seen_within_a_second() {
        let mut f = Fake::new(42.3);
        assert_eq!(run_loop(&mut f, 15), Exit::Stopped);
        assert!(f.t >= 42.3 && f.t < 43.4, "{}", f.t);
    }

    #[test]
    fn binary_watch_waits_for_a_stable_new_file() {
        let dir = std::env::temp_dir().join(format!(
            "cc-telemetry-test-watch-{}",
            crate::util::hex(&crate::util::random_bytes::<6>())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("cc-telemetry-bin");
        std::fs::write(&p, "old").unwrap();
        let mut w = BinaryWatch::new(p.clone());
        assert!(!w.replaced());
        std::fs::write(&p, "newer contents").unwrap();
        assert!(!w.replaced(), "first sight of the change: wait");
        assert!(w.replaced(), "same new file a minute later: restart");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
