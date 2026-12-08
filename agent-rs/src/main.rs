//! cc-telemetry agent, Rust edition (milestone 1: local collection only).
//!
//!     cc-telemetry-rs collect [--since YYYYMMDD] [--only daily|sessions|blocks] [--timings]
//!
//! Prints `{"daily": [...], "sessions": [...], "blocks": [...]}` with the same
//! records the Python agent sends to Supabase.

use cc_telemetry::{collect as collect_all, report, scan};

use std::time::Instant;

const USAGE: &str = "\
cc-telemetry-rs (milestone 1)

USAGE:
  cc-telemetry-rs collect [--since YYYYMMDD] [--only daily|sessions|blocks] [--timings]
  cc-telemetry-rs --version

collect   Read Claude Code's local logs and print the daily usage, session and
          block records the agent syncs, as JSON.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("collect") => std::process::exit(collect(&args[1..])),
        Some("--version" | "-V") => println!("cc-telemetry-rs {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") | None => print!("{USAGE}"),
        Some(other) => {
            eprintln!("unknown command: {other}\n\n{USAGE}");
            std::process::exit(2);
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
