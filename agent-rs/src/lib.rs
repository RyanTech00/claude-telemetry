//! cc-telemetry agent, Rust edition. See PLAN.md.

pub mod config;
pub mod dedupe;
pub mod parse;
pub mod pricing;
pub mod project;
pub mod report;
pub mod scan;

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
