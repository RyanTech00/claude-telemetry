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

/// `load_config()` from the default place.
pub fn load() -> Result<Config, String> {
    Config::load(&config_file())
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            format!(
                "Config not found at {}: {e}. Run 'cc-telemetry setup' first.",
                path.display()
            )
        })?;
        tighten(path);
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(raw)) => Ok(Config { raw }),
            Ok(_) => Err("config.json is not a JSON object".into()),
            Err(e) => Err(format!("config.json is not valid JSON: {e}")),
        }
    }

    /// Write the config back (2-space indent, like `json.dump(indent=2)`).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            crate::util::create_private_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&Value::Object(self.raw.clone()))
            .map_err(|e| e.to_string())?;
        // Write a temp file and swap it in, so a reader never sees half a file.
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
        // It holds the service key: owner-only (0600) on Unix from the start.
        crate::util::write_new_private(&tmp, text.as_bytes())
            .map_err(|e| format!("writing {}: {e}", tmp.display()))?;
        let mut attempt = 0;
        loop {
            match std::fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                // Windows: another process has the file open for a moment.
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 4 => {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50 * attempt));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(format!("writing {}: {e}", path.display()));
                }
            }
        }
    }

    pub fn raw(&self) -> &Map<String, Value> {
        &self.raw
    }

    pub fn raw_mut(&mut self) -> &mut Map<String, Value> {
        &mut self.raw
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.raw.get(key)
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.raw.insert(key.to_string(), value);
    }

    pub fn set_feature(&mut self, name: &str, value: Value) {
        let f = self
            .raw
            .entry("features")
            .or_insert_with(|| Value::Object(Map::new()));
        if !f.is_object() {
            *f = Value::Object(Map::new());
        }
        f.as_object_mut().unwrap().insert(name.to_string(), value);
    }

    pub fn machine_id(&self) -> Result<&str, String> {
        self.str("machine_id")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "machine_id is not set. Run 'cc-telemetry setup' first.".to_string())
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

    pub fn sync_interval_minutes(&self) -> u64 {
        self.raw
            .get("sync_interval_minutes")
            .and_then(Value::as_u64)
            .filter(|m| *m > 0)
            .unwrap_or(15)
    }
}

/// Best effort, Unix: a config written by an older version (or by hand) may
/// be readable by other users; make it 0600 and our folder 0700.
fn tighten(path: &Path) {
    crate::util::tighten_permissions(path, 0o600);
    if let Some(dir) = path
        .parent()
        .filter(|d| d.file_name().is_some_and(|n| n == ".claude-telemetry"))
    {
        crate::util::tighten_permissions(dir, 0o700);
    }
}

/// `update_last_sync(source, ts)`: re-read the file, change one key, save,
/// so a concurrent writer's other keys are kept.
pub fn update_last_sync(source: &str, timestamp: &str) -> Result<(), String> {
    let path = config_file();
    let mut c = Config::load(&path)?;
    let last = c
        .raw
        .entry("last_sync")
        .or_insert_with(|| Value::Object(Map::new()));
    if !last.is_object() {
        *last = Value::Object(Map::new());
    }
    last.as_object_mut()
        .unwrap()
        .insert(source.to_string(), Value::String(timestamp.to_string()));
    c.save(&path)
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

    #[test]
    fn save_writes_the_file() {
        let dir =
            std::env::temp_dir().join(format!("cc-telemetry-test-config-{}", crate::util::uuid4()));
        let path = dir.join(".claude-telemetry").join("config.json");
        let mut c = Config::default();
        c.set("machine_id", Value::String("m".into()));
        c.save(&path).unwrap();
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap().str("machine_id"), Some("m"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            Config::load(&path).unwrap();
            assert_eq!(mode(&path), 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
