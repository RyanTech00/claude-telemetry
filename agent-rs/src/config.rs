//! `~/.claude-telemetry/config.json`, shared with the Python agent.
//!
//! The file is read as a JSON value and written back with only the keys this
//! agent owns changed, so keys added by either agent survive.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    home_dir().join(".claude-telemetry")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    raw: Map<String, Value>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            format!(
                "Config not found at {}: {e}. Run 'cc-telemetry setup' first.",
                path.display()
            )
        })?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(raw)) => Ok(Config { raw }),
            Ok(_) => Err("config.json is not a JSON object".into()),
            Err(e) => Err(format!("config.json is not valid JSON: {e}")),
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.raw.get(key).and_then(Value::as_str)
    }

    /// The Claude Code data folder (`claude_data_dir`, default `~/.claude`).
    pub fn claude_data_dir(&self) -> PathBuf {
        self.str("claude_data_dir")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".claude"))
    }

    /// `features.<name>`, with the Python agent's defaults applied by the caller.
    pub fn feature(&self, name: &str) -> Option<&Value> {
        self.raw.get("features").and_then(|f| f.get(name))
    }

    pub fn feature_on(&self, name: &str, default: bool) -> bool {
        match self.feature(name) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Null) | None => default,
            Some(_) => true,
        }
    }

    pub fn last_sync(&self, source: &str) -> Option<&str> {
        self.raw.get("last_sync")?.get(source)?.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_python_config() {
        let c = Config::parse(
            r#"{"machine_id":"m","claude_data_dir":"/home/testuser/.claude",
                "last_sync":{"daily_usage":"2026-01-02T03:04:05+00:00","sessions":null},
                "features":{"hooks_configured":true,"remote_update":false}}"#,
        )
        .unwrap();
        assert_eq!(c.claude_data_dir(), PathBuf::from("/home/testuser/.claude"));
        assert_eq!(
            c.last_sync("daily_usage"),
            Some("2026-01-02T03:04:05+00:00")
        );
        assert_eq!(c.last_sync("sessions"), None);
        assert!(c.feature_on("hooks_configured", false));
        assert!(!c.feature_on("remote_update", true));
        assert!(c.feature_on("plan_usage", true));
    }
}
