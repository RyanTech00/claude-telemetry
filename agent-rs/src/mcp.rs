//! The MCP server (port of `mcp_server.py`): `cc-telemetry mcp`.
//!
//! MCP over stdio is newline-delimited JSON-RPC 2.0: one message per line on
//! stdin, one response per line on stdout. Nothing else is written to stdout;
//! diagnostics go to stderr. The tools only read Supabase (RPCs and SELECTs).

pub mod pyfmt;
pub mod tools;

use crate::supabase::{Filter, Supabase};
use chrono::NaiveDate;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::io::{BufRead, Write};

/// Protocol versions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const SERVER_NAME: &str = "cc-telemetry";

/// Where the tools read their data. The live one is Supabase; tests use a fake.
pub trait Data {
    /// Called first by every tool, like `_get_client()` in Python: loads the
    /// config so a missing one is reported as the tool's error.
    fn connect(&self) -> Result<(), String> {
        Ok(())
    }
    /// `client.rpc(function, args)`: the returned rows.
    fn rpc(&self, function: &str, args: &Value) -> Result<Value, String>;
    /// `client.table(table).select(...)`, the query as PostgREST parameters.
    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String>;
    /// `date.today()` (local).
    fn today(&self) -> NaiveDate {
        chrono::Local::now().date_naive()
    }
    /// The current time, for how old a reading is.
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::Utc::now()
    }
}

/// Supabase from `~/.claude-telemetry/config.json`, re-read on every tool
/// call as the Python server did.
#[derive(Default)]
pub struct Live {
    client: RefCell<Option<Supabase>>,
}

impl Live {
    fn with<T>(&self, f: impl FnOnce(&Supabase) -> Result<T, String>) -> Result<T, String> {
        if self.client.borrow().is_none() {
            self.connect()?;
        }
        let c = self.client.borrow();
        f(c.as_ref().expect("connected"))
    }
}

impl Data for Live {
    fn connect(&self) -> Result<(), String> {
        let path = crate::config::config_file();
        if !path.exists() {
            return Err(format!(
                "Config not found at {}. Run 'cc-telemetry setup' first.",
                path.display()
            ));
        }
        let cfg = crate::config::Config::load(&path)?;
        *self.client.borrow_mut() = Some(Supabase::from_config(&cfg)?);
        Ok(())
    }

    fn rpc(&self, function: &str, args: &Value) -> Result<Value, String> {
        self.with(|c| c.rpc(function, args))
    }

    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
        self.with(|c| c.select(table, query))
    }
}

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// One tool's result as FastMCP shapes it: text content, the same text as
/// `structuredContent.result` on success, `isError: true` on failure.
pub fn call_tool(data: &dyn Data, name: &str, args: &Map<String, Value>) -> Value {
    let Some(tool) = tools::find(name) else {
        return json!({
            "content": [{"type": "text", "text": format!("Unknown tool: {name}")}],
            "isError": true
        });
    };
    match tool.call(data, args) {
        Ok(text) => json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": {"result": text},
            "isError": false
        }),
        Err(e) => json!({
            "content": [{"type": "text", "text": format!("Error executing tool {name}: {e}")}],
            "isError": true
        }),
    }
}

fn initialize(params: &Value) -> Result<Value, String> {
    let asked = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .ok_or("protocolVersion is required")?;
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|v| **v == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    Ok(json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": SERVER_NAME, "version": crate::util::VERSION}
    }))
}

/// Handle one decoded message; `None` when nothing is to be sent back
/// (notifications, and responses from the client).
pub fn handle(data: &dyn Data, msg: &Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request"));
    };
    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(Value::as_str);
    let Some(method) = method else {
        // A response (result/error) from the client: nothing to answer.
        if obj.contains_key("result") || obj.contains_key("error") {
            return None;
        }
        return Some(error(
            id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "Invalid Request",
        ));
    };
    let Some(id) = id else {
        // Notifications (initialized, cancelled, ...): no reply, ever.
        return None;
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || !(id.is_string() || id.is_i64() || id.is_u64())
    {
        return Some(error(id, INVALID_REQUEST, "Invalid Request"));
    }
    let empty = Value::Object(Map::new());
    let params = match obj.get("params") {
        None | Some(Value::Null) => &empty,
        Some(p @ Value::Object(_)) => p,
        Some(_) => {
            return Some(error(
                id,
                INVALID_PARAMS,
                "Invalid params: params must be an object",
            ))
        }
    };
    Some(match method {
        "initialize" => match initialize(params) {
            Ok(r) => result(id, r),
            Err(e) => error(id, INVALID_PARAMS, &format!("Invalid params: {e}")),
        },
        "ping" => result(id, json!({})),
        "tools/list" => result(
            id,
            json!({"tools": tools::TOOLS.iter().map(tools::Tool::describe).collect::<Vec<_>>()}),
        ),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(
                    id,
                    INVALID_PARAMS,
                    "Invalid params: name is required",
                ));
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(m)) => m.clone(),
                Some(_) => {
                    return Some(error(
                        id,
                        INVALID_PARAMS,
                        "Invalid params: arguments must be an object",
                    ))
                }
            };
            result(id, call_tool(data, name, &args))
        }
        _ => error(id, METHOD_NOT_FOUND, &format!("Method not found: {method}")),
    })
}

/// Handle one line from stdin.
pub fn handle_line(data: &dyn Data, line: &str) -> Option<Value> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(line) {
        Err(_) => Some(error(Value::Null, PARSE_ERROR, "Parse error")),
        // JSON-RPC batch (allowed by 2025-03-26): answer as an array.
        Ok(Value::Array(batch)) => {
            if batch.is_empty() {
                return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request"));
            }
            let out: Vec<Value> = batch.iter().filter_map(|m| handle(data, m)).collect();
            (!out.is_empty()).then_some(Value::Array(out))
        }
        Ok(msg) => handle(data, &msg),
    }
}

/// The server loop: read lines until EOF, answer each on its own line.
pub fn serve(data: &dyn Data, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut input = input;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(resp) = handle_line(data, &line) {
            let mut s = resp.to_string();
            s.push('\n');
            output.write_all(s.as_bytes())?;
            output.flush()?;
        }
    }
}

pub fn cmd_mcp(args: &[String]) -> i32 {
    if let Some(a) = args.first() {
        if a == "--help" || a == "-h" {
            eprintln!("Usage: cc-telemetry mcp\n\nThe MCP server for Claude Code (stdio).");
            return 0;
        }
        eprintln!("unknown option: {a}");
        return 2;
    }
    let data = Live::default();
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match serve(&data, stdin.lock(), stdout.lock()) {
        Ok(()) => 0,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            crate::logging::error(&format!("mcp: {e}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    /// Canned rows per RPC function / table, and a fixed "today".
    struct Fake {
        rpc: Vec<(&'static str, Value)>,
        tables: Vec<(&'static str, Value)>,
        calls: RefCell<Vec<String>>,
    }

    impl Data for Fake {
        fn rpc(&self, function: &str, args: &Value) -> Result<Value, String> {
            self.calls
                .borrow_mut()
                .push(format!("rpc {function} {args}"));
            Ok(self
                .rpc
                .iter()
                .find(|(f, _)| *f == function)
                .map(|(_, v)| v.clone())
                .unwrap_or(json!([])))
        }
        fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
            let q: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
            self.calls
                .borrow_mut()
                .push(format!("select {table} {}", q.join("&")));
            let rows = self
                .tables
                .iter()
                .find(|(t, _)| *t == table)
                .map(|(_, v)| v.clone())
                .unwrap_or(json!([]));
            // `eq.` filters and `limit`, as PostgREST applies them.
            let mut rows: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
            for (k, v) in query {
                if let Some(want) = v.strip_prefix("eq.") {
                    rows.retain(|r| match r.get(*k) {
                        Some(Value::String(s)) => s == want,
                        Some(Value::Bool(b)) => want.eq_ignore_ascii_case(&b.to_string()),
                        Some(other) => *other == *want,
                        None => false,
                    });
                }
            }
            if let Some((_, n)) = query.iter().find(|(k, _)| *k == "limit") {
                rows.truncate(n.parse().unwrap_or(usize::MAX));
            }
            Ok(Value::Array(rows))
        }
        fn today(&self) -> NaiveDate {
            NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()
        }
    }

    fn fake() -> Fake {
        Fake {
            rpc: vec![
                (
                    "get_usage_summary",
                    json!([
                        {"date": "2026-12-04", "total_cost": 189.7212, "total_tokens": 513540344,
                         "opus_cost": 175.87, "sonnet_cost": 0, "haiku_cost": 0.0123, "machine_count": 1},
                        {"date": "2026-12-05", "total_cost": 10.19, "total_tokens": 28187081,
                         "opus_cost": 10.19, "sonnet_cost": 0, "haiku_cost": 0, "machine_count": 1},
                        {"date": "2026-12-08", "total_cost": 40.58, "total_tokens": 86440837,
                         "opus_cost": 40.58, "sonnet_cost": null, "haiku_cost": 0, "machine_count": 2}
                    ]),
                ),
                (
                    "get_project_costs",
                    json!([
                        {"project": "my-project", "total_cost": 120.5, "total_tokens": 1000,
                         "primary_model": "claude-opus-5", "machines_used": 2},
                        {"project": "other", "total_cost": 3.25, "total_tokens": 20,
                         "primary_model": null, "machines_used": 1}
                    ]),
                ),
            ],
            tables: vec![
                (
                    "machines",
                    json!([
                        {"id": "0123456789abcdef", "is_active": true},
                        {"id": "fedcba9876543210", "is_active": true},
                        {"id": "aaaaaaaaaaaaaaaa", "is_active": false}
                    ]),
                ),
                (
                    "rate_limits",
                    json!([
                        {"machine_id": "0123456789abcdef", "window_5h_percent": 85.25,
                         "window_1w_percent": null, "machines": {"name": "TestUser-PC"}},
                        {"machine_id": "0123456789abcdef", "window_5h_percent": 10, "machines": {"name": "TestUser-PC"}},
                        {"machine_id": "fedcba9876543210", "window_5h_percent": 12.0,
                         "window_1w_percent": 40.04, "machines": null},
                        {"machine_id": "aaaaaaaaaaaaaaaa", "window_5h_percent": 99.0, "machines": {"name": "old-pc"}}
                    ]),
                ),
            ],
            calls: RefCell::new(Vec::new()),
        }
    }

    fn run(data: &dyn Data, input: &str) -> Vec<Value> {
        let mut out = Vec::new();
        serve(data, input.as_bytes(), &mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).expect("every stdout line is JSON"))
            .collect()
    }

    fn text(v: &Value) -> &str {
        v["result"]["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn protocol_over_in_memory_streams() {
        let d = fake();
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\r\n",
            r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/whatever"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{}}"#,
            "\n",
            "not json\n",
            r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_daily_usage","arguments":{"days":"3"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"get_daily_usage","arguments":{"days":2.5,"machine_id":5}}}"#,
            "\n",
        );
        let r = run(&d, input);
        assert_eq!(r.len(), 10, "{r:#?}");

        assert_eq!(r[0]["id"], 1);
        assert_eq!(r[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "cc-telemetry");
        assert_eq!(
            r[0]["result"]["serverInfo"]["version"],
            crate::util::VERSION
        );
        assert_eq!(
            r[0]["result"]["capabilities"]["tools"]["listChanged"],
            false
        );

        let tools = r[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 12);
        let cp = tools
            .iter()
            .find(|t| t["name"] == "compare_projects")
            .unwrap();
        assert_eq!(
            cp["inputSchema"],
            json!({"properties": {"project_a": {"title": "Project A", "type": "string"},
                                  "project_b": {"title": "Project B", "type": "string"},
                                  "days": {"default": 30, "title": "Days", "type": "integer"}},
                   "required": ["project_a", "project_b"],
                   "title": "compare_projectsArguments", "type": "object"})
        );
        let da = tools
            .iter()
            .find(|t| t["name"] == "detect_anomalies")
            .unwrap();
        assert_eq!(
            da["inputSchema"]["properties"]["threshold_std"]["default"],
            2.0
        );

        assert_eq!(r[2], json!({"jsonrpc": "2.0", "id": "p", "result": {}}));
        assert_eq!(r[3]["error"]["code"], -32601);
        assert_eq!(text(&r[4]), "Unknown tool: nope");
        assert_eq!(r[4]["result"]["isError"], true);
        assert_eq!(r[5]["error"]["code"], -32602);
        assert_eq!(r[6]["error"]["code"], -32700);
        assert_eq!(r[6]["id"], Value::Null);
        assert_eq!(r[7]["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);

        let daily = text(&r[8]);
        assert_eq!(r[8]["result"]["isError"], false);
        assert_eq!(r[8]["result"]["structuredContent"]["result"], daily);
        assert_eq!(
            daily,
            "Daily usage — last 3 days (total: $240.49, 628,168,262 tokens)\n\n\
             Date               Cost         Tokens       Opus     Sonnet      Haiku\n\
             ----------------------------------------------------------------------\n\
             2026-12-04   $   189.72   513,540,344 $   175.87 $     0.00 $     0.01\n\
             2026-12-05   $    10.19    28,187,081 $    10.19 $     0.00 $     0.00\n\
             2026-12-08   $    40.58    86,440,837 $    40.58 $     0.00 $     0.00"
        );
        assert!(d.calls.borrow()[0].contains(r#""p_start_date":"2026-12-05""#));

        assert_eq!(r[9]["result"]["isError"], true);
        assert_eq!(
            text(&r[9]),
            "Error executing tool get_daily_usage: 2 validation errors for get_daily_usageArguments\n\
             days\n  Input should be a valid integer, got a number with a fractional part [type=int_from_float, input_value=2.5, input_type=float]\n\
             machine_id\n  Input should be a valid string [type=string_type, input_value=5, input_type=int]"
        );
    }

    fn call(d: &dyn Data, name: &str, args: Value) -> String {
        let v = call_tool(d, name, args.as_object().unwrap());
        v["content"][0]["text"].as_str().unwrap().to_string()
    }

    #[test]
    fn tool_texts() {
        let d = fake();
        assert_eq!(
            call(&d, "get_rate_limits", json!({})),
            "Rate limit status\n\nTestUser-PC: 5h=85.2%, weekly=— ⚠\nfedcba98: 5h=12.0%, weekly=40.0%"
        );
        assert_eq!(
            call(&d, "get_projects", json!({"limit": 1})),
            "Top 1 projects — last 30 days (total: $120.50)\n\n\
             #   Project                              Cost         Tokens Model           Machines\n\
             -------------------------------------------------------------------------------------\n\
             1   my-project                     $   120.50         1,000 claude-opus-5          2"
        );
        let cp = call(
            &d,
            "compare_projects",
            json!({"project_a": "my-project", "project_b": "other"}),
        );
        assert!(cp.ends_with("\nother is cheaper by $117.25"), "{cp}");
        assert_eq!(
            call(&d, "compare_periods", json!({"period_a": "bogus"})),
            "Error executing tool compare_periods: Unknown period 'bogus'. Use: today, yesterday, this_week, last_week, this_month, last_month"
        );
        assert_eq!(
            call(&d, "get_active_blocks", json!({})),
            "No active billing blocks right now."
        );
        assert_eq!(
            call(&d, "get_plan_savings", json!({})),
            "No plan configured. Set your plan in Dashboard → Settings → Your Plan."
        );
        let f = call(&d, "get_cost_forecast", json!({"days_ahead": 2}));
        assert!(
            f.starts_with("Cost forecast — next 2 days (based on last 3 days)\n"),
            "{f}"
        );
        assert!(f.ends_with("2     2026-12-10   $     0.00"), "{f}");
        let a = call(&d, "detect_anomalies", json!({"threshold_std": 1}));
        assert!(a.contains("threshold: 1.0x StdDev"), "{a}");
        // One query per active machine (v0.4.1), not the newest 20 overall.
        let calls = d.calls.borrow();
        assert!(calls
            .iter()
            .any(|c| c == "select machines select=id&is_active=eq.True"));
        assert!(calls.iter().any(|c| c
            == "select rate_limits select=*,machines(name)&machine_id=eq.fedcba9876543210&order=timestamp.desc&limit=1"));
        assert!(!calls.iter().any(|c| c.contains("aaaaaaaaaaaaaaaa")));
    }
}
