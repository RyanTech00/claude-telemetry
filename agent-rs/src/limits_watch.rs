//! Watching the plan limits between syncs (port of `limits_watch.py`). STUB.

use crate::config::Config;

pub struct LimitsWatcher {}

impl LimitsWatcher {
    pub fn new() -> LimitsWatcher {
        LimitsWatcher {}
    }

    /// Check once if it is time; returns what happened. Never panics.
    pub fn tick(&mut self, _config: &Config) -> &'static str {
        "off"
    }
}

impl Default for LimitsWatcher {
    fn default() -> Self {
        Self::new()
    }
}
