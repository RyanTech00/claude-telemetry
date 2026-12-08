//! Remote updates requested from the dashboard (port of `updater.py`). STUB.

use crate::config::Config;
use crate::supabase::Supabase;

/// Tell the dashboard which agent version runs here (migration 009).
pub fn report_version(db: &Supabase, machine_id: &str) {
    let _ = db.update(
        "machines",
        &serde_json::json!({"agent_version": crate::util::VERSION}),
        &[("id", crate::supabase::eq(machine_id))],
    );
}

/// Handle a pending update request; true when the daemon must restart.
pub fn check_and_update(_config: &Config) -> bool {
    false
}

pub fn cmd_update(_args: &[String]) -> i32 {
    crate::cli::not_ported("cmd_update")
}
