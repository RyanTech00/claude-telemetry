//! cc-telemetry agent, Rust edition. See PLAN.md.

pub mod cli;
pub mod config;
pub mod dedupe;
pub mod http;
pub mod logging;
pub mod models;
pub mod parse;
pub mod pricing;
pub mod project;
pub mod report;
pub mod scan;
pub mod supabase;
pub mod sync;
pub mod util;

// Ports of the rest of the Python agent.
pub mod alerts_check;
pub mod chat;
pub mod claude_settings;
pub mod daemon;
pub mod doctor;
pub mod effort;
pub mod hook_sync;
pub mod limits_watch;
pub mod mcp;
pub mod migrate;
pub mod own_key;
pub mod plan_usage;
pub mod service;
pub mod setup;
pub mod stats;
pub mod statusline;
pub mod updater;

/// Everything the agent derives from the local logs in one pass.
pub struct Collected {
    pub files: Vec<scan::FileInfo>,
    pub entries_read: usize,
    pub priced: Vec<report::Priced>,
}

/// Read every transcript under `roots`, dedupe and price the responses.
pub fn collect(roots: &[std::path::PathBuf]) -> Collected {
    let files = scan::discover(roots);
    let entries = scan::read_all(&files);
    let entries_read = entries.len();
    let priced = report::price(dedupe::dedupe(entries));
    Collected {
        files,
        entries_read,
        priced,
    }
}
