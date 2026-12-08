//! Ask the dashboard to run its alert checks (POST /api/agent-check).
//!
//! Alerts, release notices and the daily retention run live in the dashboard,
//! and something has to ask for them every 15 minutes: Cloudflare Pages has
//! no scheduler of its own. The daemon runs all the time anyway, so it asks.
//! Where to ask comes from Supabase (`app_settings.dashboard_url`, migration
//! 010), written by the dashboard whenever it is opened; the request carries
//! this machine's id and api_key, nothing else. The dashboard runs the checks
//! at most once every 10 minutes, however many agents ask.
//!
//! Quiet by design: no dashboard address yet (an older database, a dashboard
//! never opened) or a failed request only shows in the debug log, and the
//! daemon tries again later. Turn it off with
//! `"features": {"alerts_check": false}` in the agent config.

use crate::config::Config;
use crate::supabase::{eq, Supabase};
use crate::{http, logging};
use serde_json::Value;

/// How often to ask.
pub const EVERY_S: f64 = 15.0 * 60.0;
/// The first time, a minute after the daemon starts (the first sync is done by then).
pub const FIRST_S: f64 = 60.0;
/// With no dashboard address to ask, look again in an hour.
pub const NO_DASHBOARD_S: f64 = 60.0 * 60.0;

pub fn enabled(config: &Config) -> bool {
    config.feature_on("alerts_check", true)
}

/// `https://host[:port]/api/agent-check` for a stored dashboard address, or
/// None unless it is a bare https origin (no path, query or credentials).
pub fn endpoint(url: &str) -> Option<String> {
    let rest = url.trim().trim_end_matches('/').strip_prefix("https://")?;
    let bad =
        |c: char| matches!(c, '/' | '?' | '#' | '@' | '\\') || c.is_whitespace() || c.is_control();
    if rest.is_empty() || rest.chars().any(bad) {
        return None;
    }
    Some(format!("https://{rest}/api/agent-check"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The dashboard took the request.
    Asked,
    /// Nowhere to ask (no address yet, no migration 010, no machine key).
    NoDashboard,
    /// The request failed; try again at the usual time.
    Failed,
}

/// When to ask next, on the daemon's monotonic clock.
#[derive(Debug, Default)]
pub struct AlertsCheck {
    next_at: Option<f64>,
}

impl AlertsCheck {
    pub fn new() -> AlertsCheck {
        AlertsCheck::default()
    }

    /// Called about once a minute. Asks (through `ask`) when it is time;
    /// returns whether it asked.
    pub fn tick(
        &mut self,
        now: f64,
        config: &Config,
        ask: &mut dyn FnMut(&Config) -> Outcome,
    ) -> bool {
        if !enabled(config) {
            return false;
        }
        let due = *self.next_at.get_or_insert(now + FIRST_S);
        if now < due {
            return false;
        }
        let wait = match ask(config) {
            Outcome::NoDashboard => NO_DASHBOARD_S,
            Outcome::Asked | Outcome::Failed => EVERY_S,
        };
        self.next_at = Some(now + wait);
        true
    }
}

/// The dashboard address stored in Supabase, if any.
fn dashboard_url(config: &Config) -> Option<String> {
    let sb = Supabase::from_config(config).ok()?;
    let rows = sb
        .select(
            "app_settings",
            &[
                ("select", "value".to_string()),
                ("key", eq("dashboard_url")),
            ],
        )
        .map_err(|e| logging::debug(&format!("Alert checks: no dashboard address ({e})")))
        .ok()?;
    rows.get(0)?
        .get("value")?
        .get("url")?
        .as_str()
        .map(str::to_string)
}

/// The real request.
pub fn ask(config: &Config) -> Outcome {
    let (Some(id), Some(key)) = (config.str("machine_id"), config.str("api_key")) else {
        return Outcome::NoDashboard;
    };
    let Some(url) = dashboard_url(config).as_deref().and_then(endpoint) else {
        return Outcome::NoDashboard;
    };
    match http::request(
        "POST",
        &url,
        &[("X-Machine-Id", id), ("X-Api-Key", key)],
        None,
    ) {
        Ok(r) if r.ok() => {
            let ran = r.json().and_then(|v| v.get("ran").and_then(Value::as_bool));
            logging::debug(&format!(
                "Alert checks: asked the dashboard ({})",
                if ran == Some(true) {
                    "they ran"
                } else {
                    "they ran a moment ago"
                }
            ));
            Outcome::Asked
        }
        Ok(r) => {
            logging::debug(&format!(
                "Alert checks: the dashboard answered HTTP {}",
                r.status
            ));
            Outcome::Failed
        }
        Err(e) => {
            logging::debug(&format!("Alert checks: {e}"));
            Outcome::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(features: &str) -> Config {
        Config::parse(&format!(
            r#"{{"machine_id":"aaaaaaaa-0000-4000-8000-000000000001","api_key":"k","features":{{{features}}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn endpoint_only_for_bare_https_origins() {
        assert_eq!(
            endpoint("https://my-dashboard.pages.dev").as_deref(),
            Some("https://my-dashboard.pages.dev/api/agent-check")
        );
        assert_eq!(
            endpoint(" https://usage.example.com:8443/ ").as_deref(),
            Some("https://usage.example.com:8443/api/agent-check")
        );
        for bad in [
            "http://usage.example.com",
            "https://",
            "https://usage.example.com/other",
            "https://usage.example.com?x=1",
            "https://user@usage.example.com",
            "https://usage.example.com#x",
            "https://usage example.com",
            "ftp://usage.example.com",
            "",
        ] {
            assert_eq!(endpoint(bad), None, "{bad}");
        }
    }

    #[test]
    fn asks_a_minute_after_start_then_every_15_minutes() {
        let c = config("");
        let mut w = AlertsCheck::new();
        let mut asked = Vec::new();
        let mut t = 0.0;
        while t <= 40.0 * 60.0 {
            let now = t;
            w.tick(now, &c, &mut |_| {
                asked.push(now);
                Outcome::Asked
            });
            t += 60.0;
        }
        assert_eq!(asked, vec![60.0, 960.0, 1860.0]);
    }

    #[test]
    fn failures_retry_at_the_usual_time_no_dashboard_waits_an_hour() {
        let c = config("");
        let mut w = AlertsCheck::new();
        assert!(!w.tick(0.0, &c, &mut |_| Outcome::Failed));
        assert!(w.tick(60.0, &c, &mut |_| Outcome::Failed));
        assert!(!w.tick(60.0 + EVERY_S - 1.0, &c, &mut |_| Outcome::Asked));
        assert!(w.tick(60.0 + EVERY_S, &c, &mut |_| Outcome::NoDashboard));
        assert!(!w.tick(60.0 + EVERY_S + EVERY_S, &c, &mut |_| Outcome::Asked));
        assert!(w.tick(60.0 + EVERY_S + NO_DASHBOARD_S, &c, &mut |_| Outcome::Asked));
    }

    #[test]
    fn can_be_turned_off() {
        let c = config(r#""alerts_check":false"#);
        let mut w = AlertsCheck::new();
        for i in 0..100 {
            assert!(!w.tick(i as f64 * 60.0, &c, &mut |_| panic!("must not ask")));
        }
    }

    #[test]
    fn no_machine_key_means_nowhere_to_ask() {
        let c = Config::parse(r#"{"machine_id":"m"}"#).unwrap();
        assert_eq!(ask(&c), Outcome::NoDashboard);
    }
}
