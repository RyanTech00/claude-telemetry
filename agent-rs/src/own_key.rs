//! Moving a machine from the project's service key to its own key (0.6).
//!
//! Agents before 0.6 kept the service key, which opens the whole database. Once
//! the dashboard can take the data itself (`POST /api/agent-db`, dashboard 0.6
//! with migration 011), the agent sends it there with the machine's own id and
//! key, and removes the service key from its config. It only switches after the
//! dashboard has confirmed the key; until then everything works as before.
//!
//! Turn it off with `"features": {"own_key": false}` in the agent config.

use crate::config::{self, Config};
use crate::logging;
use crate::supabase::{dashboard_origin, has_service_key, Supabase};
use serde_json::{json, Value};
use std::path::Path;

/// The dashboard knows this machine by this key.
pub fn confirm(db: &Supabase, machine_id: &str) -> Result<(), String> {
    check_hello(&db.hello()?, machine_id)
}

pub fn check_hello(answer: &Value, machine_id: &str) -> Result<(), String> {
    let id = answer
        .get("machine")
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str);
    match id {
        Some(id) if id.eq_ignore_ascii_case(machine_id) => Ok(()),
        Some(_) => Err("the key belongs to another machine".into()),
        None => Err("this isn't a dashboard on version 0.6 or newer".into()),
    }
}

/// Switch to the machine's own key when the dashboard is ready for it. True
/// when it switched. Never an error: the service key keeps working meanwhile.
pub fn move_over(config: &Config) -> bool {
    if !has_service_key(config) || !config.feature_on("own_key", true) {
        return false;
    }
    let Some(origin) = crate::alerts_check::dashboard_url(config)
        .as_deref()
        .and_then(dashboard_origin)
    else {
        logging::debug("Own key: no dashboard address yet");
        return false;
    };
    let (Ok(id), Some(key)) = (config.machine_id(), config.str("api_key")) else {
        return false;
    };
    let db = Supabase::through_dashboard(&origin, id, key);
    if let Err(e) = confirm(&db, id) {
        logging::debug(&format!("Own key: not yet ({e})"));
        return false;
    }
    match switch(&config::config_file(), &origin, id) {
        Ok(true) => {
            logging::info("This computer now uses its own key through the dashboard; the database key was removed from its config");
            true
        }
        Ok(false) => false,
        Err(e) => {
            logging::warn(&format!("Own key: could not save the config ({e})"));
            false
        }
    }
}

/// Change the config on disk, unless it was set up again meanwhile.
fn switch(path: &Path, origin: &str, machine_id: &str) -> Result<bool, String> {
    let mut c = Config::load(path)?;
    if c.str("machine_id") != Some(machine_id) || !has_service_key(&c) {
        return Ok(false);
    }
    c.set("dashboard_url", json!(origin));
    c.raw_mut().remove("supabase_service_key");
    c.raw_mut().remove("supabase_url");
    c.save(path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_must_name_this_machine() {
        assert!(check_hello(&json!({"ok": true, "machine": {"id": "AB"}}), "ab").is_ok());
        assert!(check_hello(&json!({"ok": true, "machine": {"id": "cd"}}), "ab").is_err());
        assert!(check_hello(&json!({"ok": true}), "ab").is_err());
        assert!(check_hello(&Value::Null, "ab").is_err());
    }

    #[test]
    fn switching_removes_the_service_key_and_keeps_the_rest() {
        let dir = std::env::temp_dir().join(format!("cc-own-key-{}", crate::util::uuid4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let text = r#"{"machine_id":"m","api_key":"ct","supabase_url":"https://x.supabase.co","supabase_service_key":"SECRET","last_sync":{"daily_usage":"2026-12-24"},"mine":1}"#;
        std::fs::write(&path, text).unwrap();
        assert!(
            !switch(&path, "https://d.pages.dev", "other").unwrap(),
            "set up again as another machine: left alone"
        );
        assert!(switch(&path, "https://d.pages.dev", "m").unwrap());
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("SECRET") && !saved.contains("supabase"));
        let c = Config::load(&path).unwrap();
        assert_eq!(c.last_sync("daily_usage"), Some("2026-12-24"));
        assert_eq!(c.get("mine"), Some(&json!(1)));
        assert!(Supabase::from_config(&c).unwrap().own_key());
        assert!(
            !switch(&path, "https://d.pages.dev", "m").unwrap(),
            "only once"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_to_move_without_a_service_key() {
        let c = Config::parse(
            r#"{"machine_id":"m","api_key":"k","dashboard_url":"https://d.pages.dev"}"#,
        )
        .unwrap();
        assert!(!move_over(&c));
    }
}
