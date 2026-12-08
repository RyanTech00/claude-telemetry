//! Supabase through PostgREST (`/rest/v1`), the subset the agent uses.
//! Same requests the Python `supabase` client sent, without the 30 MB of it.

use crate::config::Config;
use crate::http::{self, encode};
use serde_json::Value;

/// The service key is never sent over plain HTTP to another machine.
pub const NOT_HTTPS: &str = "supabase_url must start with https:// (http:// only for localhost)";

pub struct Supabase {
    base: String,
    key: String,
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
            key: key.to_string(),
        }
    }

    pub fn from_config(c: &Config) -> Result<Supabase, String> {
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
        let bearer = format!("Bearer {}", self.key);
        let mut headers = vec![
            ("apikey", self.key.as_str()),
            ("Authorization", bearer.as_str()),
        ];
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

    /// `table.upsert(rows, on_conflict=...)`.
    pub fn upsert(&self, table: &str, rows: &Value, on_conflict: &str) -> Result<(), String> {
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
        let url = self.url(table, &[]);
        self.send("POST", &url, Some("return=minimal"), Some(rows))
            .map(|_| ())
    }

    /// `table.update(patch).eq(...)...`; returns the updated rows.
    pub fn update(&self, table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String> {
        let url = self.url(table, filters);
        let r = self.send("PATCH", &url, Some("return=representation"), Some(patch))?;
        Ok(r.json().unwrap_or(Value::Null))
    }

    /// `table.select(columns).<filters>`; `query` holds `select`, filters,
    /// `order` and `limit` as PostgREST query parameters.
    pub fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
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
        let url = format!("{}/rpc/{}", self.base, function);
        let r = self.send("POST", &url, None, Some(args))?;
        Ok(r.json().unwrap_or(Value::Null))
    }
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
