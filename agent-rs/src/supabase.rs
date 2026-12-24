//! The database, the subset the agent uses, reached in one of two ways:
//!
//! - through the dashboard (`POST /api/agent-db`) with this machine's own key,
//!   which only opens this machine's data. The dashboard allows a fixed list
//!   of operations, so each call here is turned into one of them (`gateway_op`);
//! - straight to Supabase's PostgREST (`/rest/v1`) with the project's service
//!   key, as every agent did before 0.6. `own_key` moves machines off it.

use crate::config::Config;
use crate::http::{self, encode};
use serde_json::{json, Map, Value};

/// Rows sent to the dashboard in one request.
const GATEWAY_ROWS: usize = 500;

/// The service key is never sent over plain HTTP to another machine.
pub const NOT_HTTPS: &str = "supabase_url must start with https:// (http:// only for localhost)";

enum Access {
    /// PostgREST with the service key.
    Service { key: String },
    /// The dashboard with the machine's own key.
    Machine { id: String, key: String },
}

pub struct Supabase {
    base: String,
    access: Access,
}

fn filled<'a>(c: &'a Config, key: &str) -> Option<&'a str> {
    c.str(key).filter(|s| !s.trim().is_empty())
}

/// Whether the config still holds the project's service key.
pub fn has_service_key(c: &Config) -> bool {
    filled(c, "supabase_url").is_some() && filled(c, "supabase_service_key").is_some()
}

/// Whether the config says how to reach the database, one way or the other.
pub fn is_configured(c: &Config) -> bool {
    filled(c, "machine_id").is_some()
        && (has_service_key(c)
            || (filled(c, "dashboard_url").is_some() && filled(c, "api_key").is_some()))
}

/// `https://host[:port]` (http only for localhost) for a dashboard address, or
/// None unless it is a bare origin (no path, query or credentials).
pub fn dashboard_origin(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let (_, host) = url.split_once("://")?;
    let bad =
        |c: char| matches!(c, '/' | '?' | '#' | '@' | '\\') || c.is_whitespace() || c.is_control();
    if host.is_empty() || host.chars().any(bad) || !http::is_secure_base_url(url) {
        return None;
    }
    Some(url.to_string())
}

/// A PostgREST filter: `("machine_id", "eq.<id>")`, `("block_start", "not.in.(...)")`.
pub type Filter<'a> = (&'a str, String);

pub fn eq(v: &str) -> String {
    format!("eq.{v}")
}

/// `not.in.("a","b")`, values quoted so commas, colons and `+` survive.
pub fn not_in(values: &[String]) -> String {
    let quoted: Vec<String> = values
        .iter()
        .map(|v| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    format!("not.in.({})", quoted.join(","))
}

impl Supabase {
    pub fn new(url: &str, key: &str) -> Supabase {
        Supabase {
            base: format!("{}/rest/v1", url.trim_end_matches('/')),
            access: Access::Service {
                key: key.to_string(),
            },
        }
    }

    /// Through the dashboard at `origin`, as the machine `id` with its key.
    pub fn through_dashboard(origin: &str, id: &str, key: &str) -> Supabase {
        Supabase {
            base: format!("{}/api/agent-db", origin.trim_end_matches('/')),
            access: Access::Machine {
                id: id.to_string(),
                key: key.to_string(),
            },
        }
    }

    /// The machine uses its own key (the service key isn't here).
    pub fn own_key(&self) -> bool {
        matches!(self.access, Access::Machine { .. })
    }

    pub fn from_config(c: &Config) -> Result<Supabase, String> {
        if !has_service_key(c) {
            if let Some(url) = filled(c, "dashboard_url") {
                let origin = dashboard_origin(url)
                    .ok_or("dashboard_url must be a bare https:// address, like https://my-dashboard.pages.dev")?;
                let key = filled(c, "api_key").ok_or("api_key is not set in the config")?;
                return Ok(Supabase::through_dashboard(&origin, c.machine_id()?, key));
            }
        }
        let url = c
            .str("supabase_url")
            .filter(|s| !s.is_empty())
            .ok_or("supabase_url is not set in the config")?;
        if !http::is_secure_base_url(url) {
            return Err(NOT_HTTPS.into());
        }
        let key = c
            .str("supabase_service_key")
            .filter(|s| !s.is_empty())
            .ok_or("supabase_service_key is not set in the config")?;
        Ok(Supabase::new(url, key))
    }

    fn url(&self, table: &str, query: &[Filter]) -> String {
        let mut u = format!("{}/{}", self.base, table);
        for (i, (k, v)) in query.iter().enumerate() {
            u.push(if i == 0 { '?' } else { '&' });
            u.push_str(&encode(k));
            u.push('=');
            u.push_str(&encode(v));
        }
        u
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        prefer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<http::Response, String> {
        let Access::Service { key } = &self.access else {
            return Err("not available with the machine's own key".into());
        };
        let bearer = format!("Bearer {key}");
        let mut headers = vec![("apikey", key.as_str()), ("Authorization", bearer.as_str())];
        if let Some(p) = prefer {
            headers.push(("Prefer", p));
        }
        let r = http::request(method, url, &headers, body)?;
        if r.ok() {
            Ok(r)
        } else {
            Err(api_error(&r))
        }
    }

    /// One operation through the dashboard: the rows it answers with.
    fn ask(&self, op: &Value) -> Result<Value, String> {
        let r = self.post_op(op)?;
        Ok(r.get("rows").cloned().unwrap_or(Value::Null))
    }

    fn post_op(&self, op: &Value) -> Result<Value, String> {
        let Access::Machine { id, key } = &self.access else {
            return Err("only available with the machine's own key".into());
        };
        let r = http::request(
            "POST",
            &self.base,
            &[("X-Machine-Id", id), ("X-Api-Key", key)],
            Some(op),
        )?;
        let answer = r.json();
        if r.ok() {
            // A page instead of an answer: not a dashboard that knows agents.
            return answer.ok_or_else(|| "the dashboard's answer isn't JSON".to_string());
        }
        let why = answer
            .as_ref()
            .and_then(|a| a.get("error"))
            .and_then(Value::as_str)
            .map(|e| e.chars().take(300).collect::<String>());
        Err(match (r.status, why) {
            (401, _) => "HTTP 401: the dashboard doesn't accept this machine's key. Give it a new one in Settings → Machines & versions".into(),
            (s, Some(w)) => format!("HTTP {s}: {w}"),
            (s, None) => format!("HTTP {s} from the dashboard"),
        })
    }

    /// Ask the dashboard who this key belongs to: the answer, or why not.
    pub fn hello(&self) -> Result<Value, String> {
        self.post_op(&json!({"op": "hello"}))
    }

    /// `table.upsert(rows, on_conflict=...)`.
    pub fn upsert(&self, table: &str, rows: &Value, on_conflict: &str) -> Result<(), String> {
        if self.own_key() {
            if table == "machines" {
                // The machine exists (its key does); only what it says of itself changes.
                let mut patch = rows.as_object().cloned().unwrap_or_default();
                patch.remove("id");
                patch.remove("api_key");
                return self
                    .ask(&json!({"op": "update", "table": table, "patch": patch}))
                    .map(|_| ());
            }
            let one = std::slice::from_ref(rows);
            let all = rows.as_array().map_or(one, Vec::as_slice);
            for chunk in all.chunks(GATEWAY_ROWS) {
                self.ask(&json!({"op": "upsert", "table": table, "rows": chunk}))?;
            }
            return Ok(());
        }
        let url = self.url(table, &[("on_conflict", on_conflict.to_string())]);
        self.send(
            "POST",
            &url,
            Some("resolution=merge-duplicates,return=minimal"),
            Some(rows),
        )
        .map(|_| ())
    }

    pub fn insert(&self, table: &str, rows: &Value) -> Result<(), String> {
        if self.own_key() {
            if table != "sync_log" {
                return Err(format!("{table}: not available with the machine's own key"));
            }
            return self.ask(&json!({"op": "log", "rows": rows})).map(|_| ());
        }
        let url = self.url(table, &[]);
        self.send("POST", &url, Some("return=minimal"), Some(rows))
            .map(|_| ())
    }

    /// `table.update(patch).eq(...)...`; returns the updated rows.
    pub fn update(&self, table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String> {
        if self.own_key() {
            return self.ask(&update_op(table, patch, filters)?);
        }
        let url = self.url(table, filters);
        let r = self.send("PATCH", &url, Some("return=representation"), Some(patch))?;
        Ok(r.json().unwrap_or(Value::Null))
    }

    /// `table.select(columns).<filters>`; `query` holds `select`, filters,
    /// `order` and `limit` as PostgREST query parameters.
    pub fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
        if self.own_key() {
            return match read_op(table, query)? {
                Some(op) => self.ask(&op),
                None => Ok(json!([])),
            };
        }
        let url = self.url(table, query);
        let r = self.send("GET", &url, None, None)?;
        r.json()
            .ok_or_else(|| "invalid JSON from Supabase".to_string())
    }

    pub fn delete(&self, table: &str, filters: &[Filter]) -> Result<(), String> {
        let url = self.url(table, filters);
        self.send("DELETE", &url, Some("return=minimal"), None)
            .map(|_| ())
    }

    pub fn rpc(&self, function: &str, args: &Value) -> Result<Value, String> {
        if self.own_key() {
            return self.ask(&json!({"op": "rpc", "name": function, "args": args}));
        }
        let url = format!("{}/rpc/{}", self.base, function);
        let r = self.send("POST", &url, None, Some(args))?;
        Ok(r.json().unwrap_or(Value::Null))
    }
}

/// The value of an `eq.` filter.
fn eq_value<'a>(filters: &'a [Filter], key: &str) -> Option<&'a str> {
    filters
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| v.strip_prefix("eq."))
}

/// The values of a `not_in()` filter.
fn not_in_values(filter: &str) -> Vec<String> {
    let list = filter
        .strip_prefix("not.in.(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or("");
    serde_json::from_str(&format!("[{list}]")).unwrap_or_default()
}

/// An `update` as the dashboard's operation. Which machine is never said: it
/// is always the one whose key this is.
fn update_op(table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String> {
    let mut wh = Map::new();
    match table {
        "machines" => {}
        "blocks" => {
            if let Some((_, f)) = filters.iter().find(|(k, _)| *k == "block_start") {
                wh.insert("not_starting_at".into(), json!(not_in_values(f)));
            }
        }
        "rate_limits" => {
            let t = eq_value(filters, "timestamp").ok_or("rate_limits: which reading?")?;
            wh.insert("timestamp".into(), json!(t));
        }
        "agent_updates" => {
            let id = eq_value(filters, "id").ok_or("agent_updates: which request?")?;
            wh.insert("id".into(), json!(id));
            if let Some(s) = eq_value(filters, "status") {
                wh.insert("status".into(), json!(s));
            }
        }
        _ => return Err(format!("{table}: not available with the machine's own key")),
    }
    let mut op = json!({"op": "update", "table": table, "patch": patch});
    if !wh.is_empty() {
        op["where"] = Value::Object(wh);
    }
    Ok(op)
}

/// A `select` as one of the dashboard's named reads. None: nothing this
/// machine may see, so no rows.
fn read_op(table: &str, query: &[Filter]) -> Result<Option<Value>, String> {
    let columns = query
        .iter()
        .find(|(k, _)| *k == "select")
        .map_or("", |(_, v)| v.as_str());
    let op = match table {
        "agent_updates" => json!({"op": "read", "name": "pending_update"}),
        "machines" => json!({"op": "read", "name": "machines"}),
        "blocks" => json!({"op": "read", "name": "active_blocks"}),
        "rate_limits" => {
            json!({"op": "read", "name": "latest_limits", "machine_id": eq_value(query, "machine_id")})
        }
        "user_preferences" if columns == "plan_cost,plan_name" => {
            json!({"op": "read", "name": "plan"})
        }
        // The Telegram bot's token stays with the dashboard, which answers there itself.
        "user_preferences" => return Ok(None),
        _ => return Err(format!("{table}: not available with the machine's own key")),
    };
    Ok(Some(op))
}

/// PostgREST's error JSON (`code`, `message`, `details`, `hint`), as the
/// Python client's `APIError` printed it. Never includes the key.
fn api_error(r: &http::Response) -> String {
    match r.json() {
        Some(Value::Object(m)) => {
            let mut parts = vec![format!("HTTP {}", r.status)];
            for k in ["code", "message", "details", "hint"] {
                if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
                    parts.push(format!(
                        "{k}: {}",
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string())
                    ));
                }
            }
            parts.join(", ")
        }
        _ => format!(
            "HTTP {}: {}",
            r.status,
            r.body.chars().take(300).collect::<String>()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_urls() {
        let s = Supabase::new("https://x.supabase.co/", "k");
        assert_eq!(
            s.url("blocks", &[("machine_id", eq("m")), ("block_start", not_in(&["2026-01-01T00:00:00.000Z".into()]))]),
            "https://x.supabase.co/rest/v1/blocks?machine_id=eq.m&block_start=not.in.%28%222026-01-01T00%3A00%3A00.000Z%22%29"
        );
    }

    #[test]
    fn own_key_only_without_the_service_key() {
        let c = |t: &str| Config::parse(t).unwrap();
        let own = r#""machine_id":"m","api_key":"ct_k","dashboard_url":"https://d.pages.dev/""#;
        let s = Supabase::from_config(&c(&format!("{{{own}}}"))).unwrap();
        assert!(s.own_key());
        assert_eq!(s.base, "https://d.pages.dev/api/agent-db");
        let both = c(&format!(
            r#"{{{own},"supabase_url":"https://x.supabase.co","supabase_service_key":"k"}}"#
        ));
        assert!(
            !Supabase::from_config(&both).unwrap().own_key(),
            "not moved yet"
        );
        assert!(is_configured(&both) && has_service_key(&both));
        let moved = c(&format!(
            r#"{{{own},"supabase_url":"https://x.supabase.co"}}"#
        ));
        assert!(Supabase::from_config(&moved).unwrap().own_key());
        assert!(is_configured(&moved) && !has_service_key(&moved));
        for bad in [
            r#"{"machine_id":"m","dashboard_url":"https://d.pages.dev"}"#,
            r#"{"machine_id":"m","api_key":"k","dashboard_url":"http://d.pages.dev"}"#,
            r#"{"machine_id":"m","api_key":"k"}"#,
        ] {
            assert!(Supabase::from_config(&c(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn dashboard_origins() {
        assert_eq!(
            dashboard_origin(" https://d.pages.dev/ ").as_deref(),
            Some("https://d.pages.dev")
        );
        assert!(dashboard_origin("http://127.0.0.1:8788").is_some());
        for bad in [
            "http://d.pages.dev",
            "https://d.pages.dev/x",
            "https://u@d.pages.dev",
            "d.pages.dev",
            "https://",
            "",
        ] {
            assert_eq!(dashboard_origin(bad), None, "{bad}");
        }
    }

    #[test]
    fn calls_become_the_dashboards_operations() {
        let starts = ["2026-01-01T00:00:00.000Z".to_string()];
        assert_eq!(
            update_op(
                "blocks",
                &json!({"is_active": false}),
                &[
                    ("machine_id", eq("m")),
                    ("is_active", eq("true")),
                    ("block_start", not_in(&starts))
                ]
            )
            .unwrap(),
            json!({"op": "update", "table": "blocks", "patch": {"is_active": false}, "where": {"not_starting_at": starts}})
        );
        assert_eq!(
            update_op("machines", &json!({"os": "x"}), &[("id", eq("m"))]).unwrap(),
            json!({"op": "update", "table": "machines", "patch": {"os": "x"}})
        );
        assert_eq!(
            update_op(
                "agent_updates",
                &json!({"status": "running"}),
                &[("id", eq("7")), ("status", eq("pending"))]
            )
            .unwrap()["where"],
            json!({"id": "7", "status": "pending"})
        );
        assert!(update_op("user_preferences", &json!({}), &[]).is_err());
        assert_eq!(
            read_op("rate_limits", &[("machine_id", eq("m2"))]).unwrap(),
            Some(json!({"op": "read", "name": "latest_limits", "machine_id": "m2"}))
        );
        assert_eq!(
            read_op("user_preferences", &[("select", "telegram".into())]).unwrap(),
            None,
            "never the bot's token"
        );
        assert!(read_op("app_settings", &[]).is_err());
    }

    #[test]
    fn from_config_refuses_plain_http() {
        let c = |url: &str| {
            Config::parse(&format!(
                r#"{{"supabase_url":"{url}","supabase_service_key":"k"}}"#
            ))
            .unwrap()
        };
        assert!(Supabase::from_config(&c("https://x.supabase.co")).is_ok());
        assert!(Supabase::from_config(&c("http://127.0.0.1:54321")).is_ok());
        assert_eq!(
            Supabase::from_config(&c("http://x.supabase.co"))
                .err()
                .as_deref(),
            Some(NOT_HTTPS)
        );
    }
}
