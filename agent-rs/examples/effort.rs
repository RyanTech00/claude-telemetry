//! Print the effort records (or the transcript files, in reading order) as
//! JSON, for `scripts/compare.py`:
//!
//!     cargo run --release --example effort -- <claude_dir> [--since YYYY-MM-DD] [--files]
//!     cargo run --release --example effort -- --since-from-last-sync < timestamps.txt
//!
//! The last form prints `since_from_last_sync` of each stdin line, as a JSON list.

use cc_telemetry::effort;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut since = None;
    let mut files = false;
    if std::env::args().nth(1).as_deref() == Some("--since-from-last-sync") {
        let out: Vec<Option<String>> = std::io::stdin()
            .lines()
            .map_while(Result::ok)
            .map(|l| effort::since_from_last_sync(Some(&l)))
            .collect();
        println!("{}", serde_json::to_string(&out).unwrap());
        return;
    }
    while let Some(a) = args.next() {
        match a.as_str() {
            "--since" => since = args.next(),
            "--files" => files = true,
            _ => dir = Some(PathBuf::from(a)),
        }
    }
    let dir = dir.unwrap_or_else(|| cc_telemetry::config::home_dir().join(".claude"));
    let out = if files {
        let root = dir.join("projects");
        let list: Vec<String> = effort::glob_jsonl(&root)
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        serde_json::to_value(list).unwrap()
    } else {
        serde_json::to_value(effort::collect(&dir, since.as_deref())).unwrap()
    };
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
