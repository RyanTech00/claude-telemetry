//! The MCP tools against the Python server's texts.
//!
//! `fixtures/mcp/cases.json` holds what `mcp_server.py` (FastMCP, through
//! its own argument validation) answered for each call on the fake data in
//! `fixtures/mcp/data.json`. Only pydantic's "For further information visit
//! <url>" lines are left out of the expected validation errors.

use cc_telemetry::mcp::{call_tool, serve, Data};
use cc_telemetry::supabase::Filter;
use chrono::NaiveDate;
use serde_json::{json, Value};

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mcp")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Same matching as the generator's fake client: the first RPC entry for the
/// function whose `args` (if any) equal the call's; tables filtered by their
/// `eq.` filters and cut at `limit`.
struct Fake {
    ds: Value,
    today: NaiveDate,
}

impl Data for Fake {
    fn rpc(&self, function: &str, args: &Value) -> Result<Value, String> {
        Ok(self.ds["rpc"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["fn"] == function && e.get("args").is_none_or(|a| a == args))
            .map(|e| e["rows"].clone())
            .unwrap_or(json!([])))
    }

    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
        let rows = self.ds["tables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["table"] == table)
            .map(|e| e["rows"].as_array().unwrap().clone())
            .unwrap_or_default();
        let mut rows: Vec<Value> = rows
            .into_iter()
            .filter(|r| {
                query
                    .iter()
                    .all(|(k, v)| match (*k, v.strip_prefix("eq.")) {
                        ("select" | "order" | "limit", _) => true,
                        (col, Some(want)) => match &r[col] {
                            Value::Bool(b) => want.eq_ignore_ascii_case(&b.to_string()),
                            Value::String(s) => s == want,
                            _ => false,
                        },
                        _ => true,
                    })
            })
            .collect();
        if let Some((_, n)) = query.iter().find(|(k, _)| *k == "limit") {
            rows.truncate(n.parse().unwrap());
        }
        Ok(Value::Array(rows))
    }

    fn today(&self) -> NaiveDate {
        self.today
    }
}

fn fake(data: &Value, name: &str) -> Fake {
    Fake {
        ds: data["datasets"][name].clone(),
        today: NaiveDate::parse_from_str(data["today"].as_str().unwrap(), "%Y-%m-%d").unwrap(),
    }
}

/// `compare_periods` sorts its "Top movers" by |change| over a Python set,
/// so the order of equal changes depends on the hash seed there (the Rust
/// server keeps first-seen order). Compare those lines as a set, and check
/// the Rust order is by |change|.
fn same_movers(python: &str, rust: &str) -> bool {
    const SEP: &str = "\nTop movers:\n";
    let (Some((ph, pm)), Some((rh, rm))) = (python.split_once(SEP), rust.split_once(SEP)) else {
        return python == rust;
    };
    let mut p: Vec<&str> = pm.lines().collect();
    let r: Vec<&str> = rm.lines().collect();
    let change = |l: &str| -> f64 {
        let inner = l.rsplit_once('(').unwrap().1.trim_end_matches(')');
        inner
            .replace(['+', '$', ','], "")
            .parse::<f64>()
            .unwrap()
            .abs()
    };
    let ordered = r.windows(2).all(|w| change(w[0]) >= change(w[1]));
    let mut r_sorted = r.clone();
    p.sort();
    r_sorted.sort();
    ph == rh && p == r_sorted && ordered
}

#[test]
fn same_text_as_the_python_server() {
    let data = fixture("data.json");
    let cases = fixture("cases.json");
    let cases = cases.as_array().unwrap();
    assert!(cases.len() > 80);
    let mut failures = Vec::new();
    for c in cases {
        let d = fake(&data, c["data"].as_str().unwrap());
        let tool = c["tool"].as_str().unwrap();
        let r = call_tool(&d, tool, c["arguments"].as_object().unwrap());
        let text = r["content"][0]["text"].as_str().unwrap();
        // The age of a reading is new in the Rust server.
        let without_age: Vec<&str> = text
            .lines()
            .map(|l| l.split(" (read ").next().unwrap())
            .collect();
        let without_age = without_age.join("\n");
        let expected = c["text"].as_str().unwrap();
        let same = if tool == "compare_periods" {
            same_movers(expected, text)
        } else {
            text == expected || (tool == "get_rate_limits" && without_age == expected)
        };
        if !same || r["isError"] != c["isError"] {
            failures.push(format!(
                "{} {} {}\n--- python (isError={})\n{}\n--- rust (isError={})\n{}\n",
                c["data"],
                tool,
                c["arguments"],
                c["isError"],
                c["text"].as_str().unwrap(),
                r["isError"],
                text
            ));
        }
        if r["isError"] == false {
            assert_eq!(r["structuredContent"]["result"], text);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

#[test]
fn stdio_loop_with_fake_data() {
    let data = fixture("data.json");
    let d = fake(&data, "main");
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_rate_limits","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_daily_usage","arguments":{"days":"x"}}}"#,
        "\n",
    );
    let mut out = Vec::new();
    serve(&d, input.as_bytes(), &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert_eq!(lines[0]["result"]["protocolVersion"], "2024-11-05");
    let rl = lines[1]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        rl.starts_with("Rate limit status\n\nTestUser-PC: 5h=42.2%, weekly=61.0% (read "),
        "{rl}"
    );
    assert_eq!(lines[2]["result"]["isError"], true);
}
