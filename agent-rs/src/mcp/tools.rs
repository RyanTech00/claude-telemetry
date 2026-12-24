//! The twelve tools of `mcp_server.py`: same names, descriptions, argument
//! schemas (as FastMCP generates them from the Python signatures), argument
//! coercion (pydantic's lax mode) and result text.

use super::pyfmt::{self as py, fixed, int_comma, ljust, rjust};
use super::Data;
use chrono::{Datelike, Days, NaiveDate};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy)]
enum Kind {
    Int(i64),
    Float(f64),
    OptStr,
    Str,
}

struct Param {
    name: &'static str,
    kind: Kind,
}

type Run = fn(&dyn Data, &Args) -> Result<String, String>;

pub struct Tool {
    pub name: &'static str,
    description: &'static str,
    params: &'static [Param],
    run: Run,
}

const fn p(name: &'static str, kind: Kind) -> Param {
    Param { name, kind }
}

const MACHINE: Param = p("machine_id", Kind::OptStr);

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "get_daily_usage",
        description: "Get daily token usage and costs across all machines.\n\nReturns per-day breakdown with total cost, tokens, and model-level costs\n(Opus, Sonnet, Haiku). Useful for tracking spending trends.\n\nArgs:\n    days: Number of days to look back (default 7)\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[p("days", Kind::Int(7)), MACHINE],
        run: get_daily_usage,
    },
    Tool {
        name: "get_weekly_usage",
        description: "Get weekly usage summaries with cost projections.\n\nShows per-week cost, tokens, average daily cost, and projected weekly cost.\n\nArgs:\n    weeks: Number of weeks to show (default 4)\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[p("weeks", Kind::Int(4)), MACHINE],
        run: get_weekly_usage,
    },
    Tool {
        name: "get_active_blocks",
        description: "Get currently active 5-hour billing blocks across all machines.\n\nShows which machines have active blocks, their cost, duration, and\ntoken usage. Useful for checking real-time spending.\n",
        params: &[],
        run: get_active_blocks,
    },
    Tool {
        name: "get_rate_limits",
        description: "Get current rate limit status (5-hour and weekly windows).\n\nShows the latest rate limit percentages for each machine.\nHigh values (>80%) indicate approaching the limit.\n\nArgs:\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[MACHINE],
        run: get_rate_limits,
    },
    Tool {
        name: "get_machines",
        description: "List all registered machines with their usage stats.\n\nShows machine name, total cost, tokens, days active, last activity,\nand top project for each machine.\n",
        params: &[],
        run: get_machines,
    },
    Tool {
        name: "get_projects",
        description: "Get top projects ranked by cost.\n\nShows project name, total cost, tokens, primary model, and number\nof machines using it.\n\nArgs:\n    days: Look-back period in days (default 30)\n    limit: Max number of projects to return (default 10)\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[p("days", Kind::Int(30)), p("limit", Kind::Int(10)), MACHINE],
        run: get_projects,
    },
    Tool {
        name: "get_plan_savings",
        description: "Calculate plan savings vs API equivalent cost.\n\nCompares your Claude subscription cost against what the same usage\nwould cost via the API. Only works if a plan is configured in Settings.\n\nArgs:\n    days: Look-back period in days (default 30)\n",
        params: &[p("days", Kind::Int(30))],
        run: get_plan_savings,
    },
    Tool {
        name: "compare_periods",
        description: "Compare usage between two time periods.\n\nShows cost and token differences, percentage changes, and which\nprojects changed the most between periods.\n\nArgs:\n    period_a: First period (today, yesterday, this_week, last_week, this_month, last_month)\n    period_b: Second period (same options)\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[p("period_a", Kind::Str), p("period_b", Kind::Str), MACHINE],
        run: compare_periods,
    },
    Tool {
        name: "get_trends",
        description: "Analyze usage trends over time.\n\nCalculates trend direction (up/down/stable), average daily cost,\nand a 7-day projection based on recent patterns.\n\nArgs:\n    days: Number of days to analyze (default 30)\n    machine_id: Optional UUID to filter to a specific machine\n",
        params: &[p("days", Kind::Int(30)), MACHINE],
        run: get_trends,
    },
    Tool {
        name: "detect_anomalies",
        description: "Detect days with unusually high or low spending.\n\nFlags days where cost deviates more than N standard deviations\nfrom the mean. Useful for catching unexpected spikes.\n\nArgs:\n    days: Number of days to analyze (default 14)\n    threshold_std: Number of standard deviations to flag (default 2.0)\n",
        params: &[p("days", Kind::Int(14)), p("threshold_std", Kind::Float(2.0))],
        run: detect_anomalies,
    },
    Tool {
        name: "compare_projects",
        description: "Compare two projects side by side.\n\nShows cost, tokens, and percentage difference for each metric.\n\nArgs:\n    project_a: First project name\n    project_b: Second project name\n    days: Look-back period in days (default 30)\n",
        params: &[p("project_a", Kind::Str), p("project_b", Kind::Str), p("days", Kind::Int(30))],
        run: compare_projects,
    },
    Tool {
        name: "get_cost_forecast",
        description: "Forecast future costs based on recent usage patterns.\n\nUses a 14-day moving average with trend adjustment to project\ncosts for the next N days.\n\nArgs:\n    days_ahead: Number of days to forecast (default 7)\n",
        params: &[p("days_ahead", Kind::Int(7))],
        run: get_cost_forecast,
    },
];

/// The string defaults of `compare_periods` (its `Kind::Str` params have one).
fn str_default(tool: &str, name: &str) -> Option<&'static str> {
    match (tool, name) {
        ("compare_periods", "period_a") => Some("last_week"),
        ("compare_periods", "period_b") => Some("this_week"),
        _ => None,
    }
}

/// `"machine_id"` -> `"Machine Id"` (pydantic's field title).
fn title(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Tool {
    fn input_schema(&self) -> Value {
        let mut props = Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let t = title(p.name);
            let v = match p.kind {
                Kind::Int(d) => json!({"default": d, "title": t, "type": "integer"}),
                Kind::Float(d) => json!({"default": d, "title": t, "type": "number"}),
                Kind::OptStr => json!({
                    "anyOf": [{"type": "string"}, {"type": "null"}],
                    "default": null,
                    "title": t
                }),
                Kind::Str => match str_default(self.name, p.name) {
                    Some(d) => json!({"default": d, "title": t, "type": "string"}),
                    None => {
                        required.push(Value::String(p.name.into()));
                        json!({"title": t, "type": "string"})
                    }
                },
            };
            props.insert(p.name.into(), v);
        }
        let mut s = Map::new();
        s.insert("properties".into(), Value::Object(props));
        if !required.is_empty() {
            s.insert("required".into(), Value::Array(required));
        }
        s.insert("title".into(), format!("{}Arguments", self.name).into());
        s.insert("type".into(), "object".into());
        Value::Object(s)
    }

    pub fn describe(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema(),
            "outputSchema": {
                "properties": {"result": {"title": "Result", "type": "string"}},
                "required": ["result"],
                "title": format!("{}Output", self.name),
                "type": "object"
            }
        })
    }

    /// Validate `arguments` like FastMCP + pydantic (lax mode): numbers in
    /// strings are accepted, `true` is 1, extra keys are ignored.
    fn parse(&self, args: &Map<String, Value>) -> Result<Args, String> {
        let mut out = Args::default();
        let mut errors: Vec<String> = Vec::new();
        for p in self.params {
            let raw = args.get(p.name);
            // FastMCP's pre_parse_json: a JSON string for a non-`str` field is
            // decoded when it holds a list, object, bool or null.
            let pre;
            let raw = match (raw, p.kind) {
                (Some(Value::String(s)), Kind::Int(_) | Kind::Float(_) | Kind::OptStr) => {
                    match serde_json::from_str::<Value>(s) {
                        Ok(
                            v @ (Value::Array(_) | Value::Object(_) | Value::Bool(_) | Value::Null),
                        ) => {
                            pre = v;
                            Some(&pre)
                        }
                        _ => raw,
                    }
                }
                _ => raw,
            };
            let res = match (raw, p.kind) {
                (None, Kind::Int(d)) => Ok(Arg::Int(d)),
                (None, Kind::Float(d)) => Ok(Arg::Float(d)),
                (None, Kind::OptStr) => Ok(Arg::Str(None)),
                (None, Kind::Str) => match str_default(self.name, p.name) {
                    Some(d) => Ok(Arg::Str(Some(d.into()))),
                    None => Err(("Field required", "missing", Value::Object(args.clone()))),
                },
                (Some(v), Kind::Int(_)) => lax_int(v).map(Arg::Int),
                (Some(v), Kind::Float(_)) => lax_float(v).map(Arg::Float),
                (Some(Value::Null), Kind::OptStr) => Ok(Arg::Str(None)),
                (Some(Value::String(s)), Kind::OptStr | Kind::Str) => Ok(Arg::Str(Some(s.clone()))),
                (Some(v), Kind::OptStr | Kind::Str) => {
                    Err(("Input should be a valid string", "string_type", v.clone()))
                }
            };
            match res {
                Ok(a) => out.0.push((p.name, a)),
                Err((msg, typ, input)) => errors.push(format!(
                    "{}\n  {msg} [type={typ}, input_value={}, input_type={}]",
                    p.name,
                    py::py_repr(&input),
                    py::py_type(&input)
                )),
            }
        }
        if errors.is_empty() {
            Ok(out)
        } else {
            Err(format!(
                "{} validation error{} for {}Arguments\n{}",
                errors.len(),
                if errors.len() == 1 { "" } else { "s" },
                self.name,
                errors.join("\n")
            ))
        }
    }

    /// Run the tool: `Ok(text)` or `Err(message)` (an `isError` result).
    pub fn call(&self, data: &dyn Data, args: &Map<String, Value>) -> Result<String, String> {
        let a = self.parse(args)?;
        (self.run)(data, &a)
    }
}

type ArgError = (&'static str, &'static str, Value);

fn lax_int(v: &Value) -> Result<i64, ArgError> {
    match v {
        Value::Bool(b) => Ok(*b as i64),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else {
                let f = n.as_f64().unwrap_or(f64::NAN);
                if !f.is_finite() {
                    Err((
                        "Input should be a finite number",
                        "finite_number",
                        v.clone(),
                    ))
                } else if f.fract() != 0.0 {
                    Err((
                        "Input should be a valid integer, got a number with a fractional part",
                        "int_from_float",
                        v.clone(),
                    ))
                } else if f.abs() < 9.2e18 {
                    Ok(f as i64)
                } else {
                    Err(("Input should be a valid integer", "int_type", v.clone()))
                }
            }
        }
        Value::String(s) => {
            let t = s.trim();
            // "3", "+3", "3.0", "3.00"
            let t = match t.split_once('.') {
                Some((i, z)) if !z.is_empty() && z.bytes().all(|b| b == b'0') => i,
                _ => t,
            };
            t.parse::<i64>().map_err(|_| {
                (
                    "Input should be a valid integer, unable to parse string as an integer",
                    "int_parsing",
                    v.clone(),
                )
            })
        }
        other => Err(("Input should be a valid integer", "int_type", other.clone())),
    }
}

fn lax_float(v: &Value) -> Result<f64, ArgError> {
    match v {
        Value::Bool(b) => Ok(*b as u8 as f64),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => py::parse_py_float(s).ok_or((
            "Input should be a valid number, unable to parse string as a number",
            "float_parsing",
            v.clone(),
        )),
        other => Err((
            "Input should be a valid number",
            "float_type",
            other.clone(),
        )),
    }
}

enum Arg {
    Int(i64),
    Float(f64),
    Str(Option<String>),
}

#[derive(Default)]
pub struct Args(Vec<(&'static str, Arg)>);

impl Args {
    fn get(&self, name: &str) -> &Arg {
        &self
            .0
            .iter()
            .find(|(n, _)| *n == name)
            .expect("declared parameter")
            .1
    }
    fn int(&self, name: &str) -> i64 {
        match self.get(name) {
            Arg::Int(i) => *i,
            _ => 0,
        }
    }
    fn float(&self, name: &str) -> f64 {
        match self.get(name) {
            Arg::Float(f) => *f,
            _ => 0.0,
        }
    }
    fn opt_str(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Arg::Str(s) => s.as_deref(),
            _ => None,
        }
    }
    fn str(&self, name: &str) -> &str {
        self.opt_str(name).unwrap_or("")
    }
    /// `if machine_id:` (an empty string counts as not given).
    fn machine(&self) -> Option<&str> {
        self.opt_str("machine_id").filter(|s| !s.is_empty())
    }
}

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

type Row = Map<String, Value>;

/// `result.data or []`, each row a dict.
fn rows(v: Value) -> Vec<Row> {
    match v {
        Value::Array(a) => a
            .into_iter()
            .map(|r| match r {
                Value::Object(m) => m,
                _ => Map::new(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `date.today() + timedelta(days=delta)`, with Python's range errors.
fn shift(d: NaiveDate, delta: i64) -> Result<NaiveDate, String> {
    if i32::try_from(delta).is_err() {
        return Err("Python int too large to convert to C int".into());
    }
    if delta.unsigned_abs() > 999_999_999 {
        return Err(format!("days={delta}; must have magnitude <= 999999999"));
    }
    let r = if delta >= 0 {
        d.checked_add_days(Days::new(delta as u64))
    } else {
        d.checked_sub_days(Days::new(delta.unsigned_abs()))
    };
    r.filter(|d| (1..=9999).contains(&d.year()))
        .ok_or_else(|| "date value out of range".to_string())
}

fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// `{"p_start_date": today - days, "p_end_date": today}` (+ machine).
fn range_params(data: &dyn Data, days: i64, machine: Option<&str>) -> Result<Value, String> {
    let today = data.today();
    let start = shift(today, -days)?;
    Ok(dated(&iso(start), &iso(today), machine))
}

fn dated(start: &str, end: &str, machine: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("p_start_date".into(), start.into());
    m.insert("p_end_date".into(), end.into());
    if let Some(id) = machine {
        m.insert("p_machine_id".into(), id.into());
    }
    Value::Object(m)
}

fn money(x: f64, w: usize) -> String {
    rjust(&fixed(x, 2, true, false), w)
}

fn sum_float(rows: &[Row], key: &str) -> Result<f64, String> {
    Ok(py::sum(
        rows.iter()
            .map(|r| py::float_of(r, key))
            .collect::<Result<Vec<_>, _>>()?,
    ))
}

fn sum_int(rows: &[Row], key: &str) -> Result<i128, String> {
    rows.iter().map(|r| py::int_of(r, key)).sum()
}

/// `rows.sort(key=lambda r: float(r.get(key) or 0), reverse=True)` (stable).
fn sort_by_cost_desc(rows: &mut Vec<Row>, key: &str) -> Result<(), String> {
    let mut keyed = rows
        .drain(..)
        .map(|r| {
            let k = match r.get(key) {
                Some(v) if py::truthy(v) => py::to_float(v)?,
                _ => 0.0,
            };
            Ok((k, r))
        })
        .collect::<Result<Vec<_>, String>>()?;
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    rows.extend(keyed.into_iter().map(|(_, r)| r));
    Ok(())
}

const NONE: Value = Value::Null;
fn int0() -> Value {
    Value::from(0)
}

/// ISO-8601 timestamp -> local `YYYY-MM-DD HH:MM:SS` (`_fmt_local_ts`).
pub fn fmt_local_ts(v: &Value) -> Option<String> {
    if !py::truthy(v) {
        return None;
    }
    let s = py::py_str(v).replace('Z', "+00:00");
    let s = s.trim();
    const FMT: &str = "%Y-%m-%d %H:%M:%S";
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&chrono::Local).format(FMT).to_string());
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%z",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(s, f) {
            return Some(dt.with_timezone(&chrono::Local).format(FMT).to_string());
        }
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return Some(dt.format(FMT).to_string());
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .map(|d| format!("{} 00:00:00", iso(d)))
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

fn get_daily_usage(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let params = range_params(data, days, a.machine())?;
    let rows = rows(data.rpc("get_usage_summary", &params)?);
    if rows.is_empty() {
        return Ok(format!("No usage data found for the last {days} days."));
    }
    let total_cost = sum_float(&rows, "total_cost")?;
    let total_tokens = sum_int(&rows, "total_tokens")?;
    let mut lines = vec![
        format!(
            "Daily usage — last {days} days (total: ${}, {} tokens)\n",
            fixed(total_cost, 2, true, false),
            int_comma(total_tokens)
        ),
        format!(
            "{:<12} {:>10} {:>14} {:>10} {:>10} {:>10}",
            "Date", "Cost", "Tokens", "Opus", "Sonnet", "Haiku"
        ),
        "-".repeat(70),
    ];
    for r in &rows {
        lines.push(format!(
            "{} ${} {} ${} ${} ${}",
            py::spec(py::idx(r, "date")?, 12, false)?,
            money(py::float_of(r, "total_cost")?, 9),
            rjust(&int_comma(py::int_of(r, "total_tokens")?), 13),
            money(py::float_of(r, "opus_cost")?, 9),
            money(py::float_of(r, "sonnet_cost")?, 9),
            money(py::float_of(r, "haiku_cost")?, 9),
        ));
    }
    Ok(lines.join("\n"))
}

fn get_weekly_usage(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let mut params = Map::new();
    if let Some(id) = a.machine() {
        params.insert("p_machine_id".into(), id.into());
    }
    let mut rows = rows(data.rpc("get_weekly_rate_estimate", &Value::Object(params))?);
    // Most recent first (the SQL ORDER BY was a no-op before migration 007).
    let wk = |r: &Row| match r.get("week_start") {
        Some(v) if py::truthy(v) => py::py_str(v),
        _ => String::new(),
    };
    rows.sort_by_key(|r| std::cmp::Reverse(wk(r)));
    rows.truncate(py::head_len(rows.len(), a.int("weeks")));
    if rows.is_empty() {
        return Ok("No weekly usage data available.".into());
    }
    let mut lines = vec![
        "Weekly usage summary\n".to_string(),
        format!(
            "{:<12} {:>10} {:>14} {:>10} {:>10} {:>5}",
            "Week Start", "Cost", "Tokens", "Avg/Day", "Projected", "Days"
        ),
        "-".repeat(65),
    ];
    let zero = int0();
    for r in &rows {
        lines.push(format!(
            "{} ${} {} ${} ${} {}",
            py::spec(py::idx(r, "week_start")?, 12, false)?,
            money(py::float_of(r, "week_cost")?, 9),
            rjust(&int_comma(py::int_of(r, "week_tokens")?), 13),
            money(py::float_of(r, "avg_daily_cost")?, 9),
            money(py::float_of(r, "projected_weekly_cost")?, 9),
            py::spec(py::get(r, "days_active", &zero), 5, true)?,
        ));
    }
    Ok(lines.join("\n"))
}

/// `r.get("machines", {}).get("name", default) if r.get("machines") else default`
fn machine_name(r: &Row, default: &str) -> String {
    match r.get("machines") {
        Some(Value::Object(m)) if !m.is_empty() => m
            .get("name")
            .map(py::py_str)
            .unwrap_or_else(|| default.into()),
        _ => default.into(),
    }
}

fn get_active_blocks(data: &dyn Data, _a: &Args) -> Result<String, String> {
    data.connect()?;
    let rows = rows(data.select(
        "blocks",
        &[
            ("select", "*,machines(name)".into()),
            ("is_active", "eq.true".into()),
            ("order", "block_start.desc".into()),
        ],
    )?);
    if rows.is_empty() {
        return Ok("No active billing blocks right now.".into());
    }
    let mut lines = vec![format!("{} active block(s)\n", rows.len())];
    let zero = int0();
    let q = Value::from("?");
    let empty = Value::Array(Vec::new());
    for r in &rows {
        let name = machine_name(r, "unknown");
        let cost = py::float_of(r, "cost_usd")?;
        let duration = py::py_str(py::get(r, "duration_minutes", &zero));
        let tokens = py::int_of(r, "total_tokens")?;
        // `r.get("models") or []`
        let models = match py::get(r, "models", &empty) {
            Value::Null | Value::Bool(false) => String::new(),
            Value::String(s) if s.is_empty() => String::new(),
            Value::Array(a) => a
                .iter()
                .map(|m| match m {
                    Value::String(s) => Ok(s.clone()),
                    other => Err(format!(
                        "sequence item 0: expected str instance, {} found",
                        py::py_type(other)
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?
                .join(", "),
            Value::String(s) => s.chars().map(String::from).collect::<Vec<_>>().join(", "),
            _ => return Err("can only join an iterable".into()),
        };
        lines.push(format!(
            "Machine: {name}\n  Started: {}\n  Duration: {duration} min | Cost: ${} | Tokens: {}\n  Models: {}",
            py::py_str(py::get(r, "block_start", &q)),
            fixed(cost, 2, false, false),
            int_comma(tokens),
            if models.is_empty() { "—" } else { &models },
        ));
    }
    Ok(lines.join("\n"))
}

/// Readings older than this are marked: the agent asks Claude at least every
/// 15 minutes, up to an hour apart when Anthropic asks it to slow down.
const OLD_READING_MIN: i64 = 90;

/// " (read 5 min ago)", so an old reading isn't taken for the current one.
/// `details.checked_at` is when Claude last confirmed the same values.
fn reading_age(r: &Row, now: chrono::DateTime<chrono::Utc>) -> String {
    let time = |v: Option<&Value>| {
        chrono::DateTime::parse_from_rfc3339(v?.as_str()?)
            .ok()
            .map(|t| t.with_timezone(&chrono::Utc))
    };
    let details = r.get("details");
    let read = time(r.get("timestamp")).max(time(details.and_then(|d| d.get("checked_at"))));
    let mut notes = Vec::new();
    if let Some(t) = read {
        let min = (now - t).num_minutes().max(0);
        let ago = match min {
            0 => "just now".into(),
            1..=59 => format!("{min} min ago"),
            60..=2879 => format!("{} h ago", min / 60),
            _ => format!("{} days ago", min / 1440),
        };
        notes.push(format!("read {ago}"));
        if min > OLD_READING_MIN {
            notes.push("old reading, the current values may differ".into());
        }
    }
    if details
        .and_then(|d| d.get("login_error"))
        .is_some_and(|e| !e.is_null())
    {
        notes.push("the Claude login expired there: run `claude auth login`".into());
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join("; "))
    }
}

fn get_rate_limits(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    // One query per machine: the newest N rows overall can all come from one
    // busy machine and hide the others.
    let machine_ids: Vec<String> = match a.machine() {
        Some(id) => vec![id.to_string()],
        None => rows(data.select(
            "machines",
            &[("select", "id".into()), ("is_active", "eq.True".into())],
        )?)
        .iter()
        .map(|m| match m.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        })
        .collect(),
    };
    let mut rows_all: Vec<Row> = Vec::new();
    for mid in &machine_ids {
        let q: Vec<(&str, String)> = vec![
            ("select", "*,machines(name)".into()),
            ("machine_id", format!("eq.{mid}")),
            ("order", "timestamp.desc".into()),
            ("limit", "1".into()),
        ];
        rows_all.extend(rows(data.select("rate_limits", &q)?));
    }
    let rows = rows_all;
    if rows.is_empty() {
        return Ok("No rate limit data available. Run \"cc-telemetry setup-statusline\" so Claude Code reports your limits.".into());
    }
    // Latest row per machine, in first-seen order.
    let empty = Value::from("");
    let mut seen: Vec<(Value, &Row)> = Vec::new();
    for r in &rows {
        let mid = py::get(r, "machine_id", &empty).clone();
        if !seen.iter().any(|(m, _)| *m == mid) {
            seen.push((mid, r));
        }
    }
    let mut lines = vec!["Rate limit status\n".to_string()];
    for (mid, r) in seen {
        let short: String = match &mid {
            Value::String(s) => s.chars().take(8).collect(),
            other => {
                return Err(format!(
                    "'{}' object is not subscriptable",
                    py::py_type(other)
                ))
            }
        };
        let name = machine_name(r, &short);
        let pct = |k: &str| -> Result<(String, bool), String> {
            match r.get(k) {
                None | Some(Value::Null) => Ok(("—".into(), false)),
                Some(v @ Value::Number(_)) => {
                    let f = v.as_f64().unwrap_or(0.0);
                    Ok((
                        format!("{}%", fixed(f, 1, false, false)),
                        f != 0.0 && f > 80.0,
                    ))
                }
                Some(v) => Err(format!(
                    "Unknown format code 'f' for object of type '{}'",
                    py::py_type(v)
                )),
            }
        };
        let (w5h, hot5) = pct("window_5h_percent")?;
        let (w1w, hot1) = pct("window_1w_percent")?;
        let warning = if hot5 || hot1 { " ⚠" } else { "" };
        let age = reading_age(r, data.now());
        lines.push(format!("{name}: 5h={w5h}, weekly={w1w}{warning}{age}"));
    }
    Ok(lines.join("\n"))
}

fn get_machines(data: &dyn Data, _a: &Args) -> Result<String, String> {
    data.connect()?;
    let today = data.today();
    let mut rows = rows(data.rpc(
        "get_machine_summary",
        &json!({"p_start_date": "2020-01-01", "p_end_date": iso(today)}),
    )?);
    sort_by_cost_desc(&mut rows, "total_cost")?;
    if rows.is_empty() {
        return Ok("No machines registered. Deploy an agent first.".into());
    }
    let mut lines = vec![
        format!("{} machine(s)\n", rows.len()),
        format!(
            "{:<20} {:>10} {:>14} {:>5} {:<19} {}",
            "Name", "Cost", "Tokens", "Days", "Last Sync", "Top Project"
        ),
        "-".repeat(88),
    ];
    let zero = int0();
    let q = Value::from("?");
    let dash = Value::from("—");
    for r in &rows {
        let last = match fmt_local_ts(py::get(r, "last_sync_at", &NONE)) {
            Some(s) => s,
            None => py::py_str(py::or(r, "last_activity", &dash)),
        };
        lines.push(format!(
            "{} ${} {} {} {} {}",
            py::spec(py::or(r, "machine_name", &q), 20, false)?,
            money(py::float_of(r, "total_cost")?, 9),
            rjust(&int_comma(py::int_of(r, "total_tokens")?), 13),
            py::spec(py::get(r, "days_active", &zero), 5, true)?,
            ljust(&last, 19),
            py::py_str(py::or(r, "top_project", &dash)),
        ));
    }
    Ok(lines.join("\n"))
}

fn get_projects(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let params = range_params(data, days, a.machine())?;
    let mut rows = rows(data.rpc("get_project_costs", &params)?);
    sort_by_cost_desc(&mut rows, "total_cost")?;
    rows.truncate(py::head_len(rows.len(), a.int("limit")));
    if rows.is_empty() {
        return Ok(format!("No project data found for the last {days} days."));
    }
    let total = sum_float(&rows, "total_cost")?;
    let mut lines = vec![
        format!(
            "Top {} projects — last {days} days (total: ${})\n",
            rows.len(),
            fixed(total, 2, true, false)
        ),
        format!(
            "{:<3} {:<30} {:>10} {:>14} {:<15} {:>8}",
            "#", "Project", "Cost", "Tokens", "Model", "Machines"
        ),
        "-".repeat(85),
    ];
    let zero = int0();
    let q = Value::from("?");
    let dash = Value::from("—");
    for (i, r) in rows.iter().enumerate() {
        lines.push(format!(
            "{} {} ${} {} {} {}",
            ljust(&(i + 1).to_string(), 3),
            py::spec(py::or(r, "project", &q), 30, false)?,
            money(py::float_of(r, "total_cost")?, 9),
            rjust(&int_comma(py::int_of(r, "total_tokens")?), 13),
            py::spec(py::or(r, "primary_model", &dash), 15, false)?,
            py::spec(py::get(r, "machines_used", &zero), 8, true)?,
        ));
    }
    Ok(lines.join("\n"))
}

fn get_plan_savings(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let prefs = rows(data.select(
        "user_preferences",
        &[
            ("select", "plan_cost,plan_name".into()),
            ("limit", "1".into()),
        ],
    )?)
    .into_iter()
    .next()
    .unwrap_or_default();
    let plan_cost = prefs.get("plan_cost").cloned().unwrap_or(Value::Null);
    let unknown = Value::from("unknown");
    // "auto": the dashboard keeps plan_cost at the price of the plan Claude reports.
    let plan_name = match py::py_str(py::get(&prefs, "plan_name", &unknown)) {
        n if n == "auto" => "detected automatically".to_string(),
        n => n,
    };
    if !py::truthy(&plan_cost) {
        return Ok("No plan configured. Set your plan in Dashboard → Settings → Your Plan.".into());
    }
    let params = range_params(data, days, None)?;
    let rows = rows(data.rpc("get_usage_summary", &params)?);
    let api_cost = sum_float(&rows, "total_cost")?;
    let monthly = if days != 30 {
        if days == 0 {
            return Err("division by zero".into());
        }
        api_cost * (30.0 / days as f64)
    } else {
        api_cost
    };
    let plan = py::to_float(&plan_cost)?;
    let savings = monthly - plan;
    let roi = if plan > 0.0 {
        savings / plan * 100.0
    } else {
        0.0
    };
    let mut lines = vec![
        "Plan savings analysis\n".to_string(),
        format!(
            "Plan:              {plan_name} (${}/mo)",
            fixed(plan, 0, true, false)
        ),
        format!(
            "API equivalent:    ${}/mo (based on last {days} days)",
            fixed(monthly, 2, true, false)
        ),
        format!(
            "Savings:           ${}/mo ({}% ROI)",
            fixed(savings, 2, true, false),
            fixed(roi, 0, true, false)
        ),
    ];
    if savings > 0.0 {
        lines.push(format!(
            "\nYour plan saves you ${} per month vs API pricing.",
            fixed(savings, 2, true, false)
        ));
    } else {
        lines.push(format!(
            "\nYour usage (${}/mo) is below the plan cost. Consider downgrading.",
            fixed(monthly, 2, true, false)
        ));
    }
    Ok(lines.join("\n"))
}

// ---------------------------------------------------------------------------
// Analytics tools
// ---------------------------------------------------------------------------

const PERIODS: &str = "today, yesterday, this_week, last_week, this_month, last_month";

/// `_resolve_period(name)` -> (start, end, label).
fn resolve_period(today: NaiveDate, name: &str) -> Result<(String, String, &'static str), String> {
    let wd = today.weekday().num_days_from_monday() as i64;
    let first = today.with_day(1).unwrap_or(today);
    let back = |n: i64| shift(today, -n);
    let (s, e, label) = match name {
        "today" => (today, today, "Today"),
        "yesterday" => (back(1)?, back(1)?, "Yesterday"),
        "this_week" => (back(wd)?, today, "This week"),
        "last_week" => (back(wd + 7)?, back(wd + 1)?, "Last week"),
        "this_month" => (first, today, "This month"),
        "last_month" => {
            let end = shift(first, -1)?;
            (end.with_day(1).unwrap_or(end), end, "Last month")
        }
        _ => return Err(format!("Unknown period '{name}'. Use: {PERIODS}")),
    };
    Ok((iso(s), iso(e), label))
}

fn compare_periods(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let today = data.today();
    let (start_a, end_a, label_a) = resolve_period(today, a.str("period_a"))?;
    let (start_b, end_b, label_b) = resolve_period(today, a.str("period_b"))?;
    let m = a.machine();
    let rows_a = rows(data.rpc("get_usage_summary", &dated(&start_a, &end_a, m))?);
    let rows_b = rows(data.rpc("get_usage_summary", &dated(&start_b, &end_b, m))?);
    let (cost_a, tokens_a) = (
        sum_float(&rows_a, "total_cost")?,
        sum_int(&rows_a, "total_tokens")?,
    );
    let (cost_b, tokens_b) = (
        sum_float(&rows_b, "total_cost")?,
        sum_int(&rows_b, "total_tokens")?,
    );

    let mut lines = vec![
        format!("Period comparison: {label_a} vs {label_b}\n"),
        format!("{:20} {label_a:>14} {label_b:>14} {:>10}", "", "Change"),
        "-".repeat(62),
        format!(
            "{:<20} ${} ${} {:>10}",
            "Cost",
            money(cost_a, 13),
            money(cost_b, 13),
            py::pct_change(cost_a, cost_b)
        ),
        format!(
            "{:<20} {} {} {:>10}",
            "Tokens",
            rjust(&int_comma(tokens_a), 14),
            rjust(&int_comma(tokens_b), 14),
            py::pct_change(tokens_a as f64, tokens_b as f64)
        ),
    ];

    let projs_a = rows(data.rpc("get_project_costs", &dated(&start_a, &end_a, m))?);
    let projs_b = rows(data.rpc("get_project_costs", &dated(&start_b, &end_b, m))?);
    // {p["project"]: cost}, later rows overwriting earlier ones.
    let cost_map = |projs: &[Row]| -> Result<Vec<(Value, f64)>, String> {
        let mut out: Vec<(Value, f64)> = Vec::new();
        for p in projs {
            let k = py::idx(p, "project")?.clone();
            let c = py::float_of(p, "total_cost")?;
            match out.iter_mut().find(|(x, _)| *x == k) {
                Some(e) => e.1 = c,
                None => out.push((k, c)),
            }
        }
        Ok(out)
    };
    let map_a = cost_map(&projs_a)?;
    let map_b = cost_map(&projs_b)?;
    let lookup =
        |m: &[(Value, f64)], k: &Value| m.iter().find(|(x, _)| x == k).map_or(0.0, |e| e.1);
    let mut all: Vec<Value> = map_a.iter().map(|e| e.0.clone()).collect();
    for (k, _) in &map_b {
        if !all.contains(k) {
            all.push(k.clone());
        }
    }
    let mut movers: Vec<(Value, f64, f64, f64)> = all
        .into_iter()
        .map(|p| {
            let ca = lookup(&map_a, &p);
            let cb = lookup(&map_b, &p);
            (p, cb - ca, ca, cb)
        })
        .collect();
    movers.sort_by(|x, y| {
        y.1.abs()
            .partial_cmp(&x.1.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if !movers.is_empty() {
        lines.push("\nTop movers:".into());
        for (proj, diff, ca, cb) in movers.iter().take(5) {
            let arrow = if *diff >= 0.0 { "+" } else { "" };
            lines.push(format!(
                "  {} ${} -> ${} ({arrow}${})",
                py::spec_s(proj, 30, false)?,
                money(*ca, 8),
                money(*cb, 8),
                fixed(*diff, 2, true, false)
            ));
        }
    }
    Ok(lines.join("\n"))
}

/// Least-squares slope and intercept of `ys` over x = 0..n, as the Python
/// tools compute them.
fn regression(ys: &[f64], y_mean: f64) -> (f64, f64) {
    let n = ys.len();
    let x_mean = (n as f64 - 1.0) / 2.0; // statistics.mean(range(n)), exact
    let num = py::sum(
        ys.iter()
            .enumerate()
            .map(|(x, y)| (x as f64 - x_mean) * (y - y_mean)),
    );
    let den = py::sum((0..n).map(|x| (x as f64 - x_mean) * (x as f64 - x_mean)));
    let slope = if den != 0.0 { num / den } else { 0.0 };
    (slope, y_mean - slope * x_mean)
}

/// `max(0, v)`.
fn pos(v: f64) -> f64 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

fn get_trends(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let params = range_params(data, days, a.machine())?;
    let rows = rows(data.rpc("get_usage_summary", &params)?);
    if rows.len() < 3 {
        return Ok(format!(
            "Not enough data for trend analysis (need 3+ days, have {}).",
            rows.len()
        ));
    }
    let costs = rows
        .iter()
        .map(|r| py::float_of(r, "total_cost"))
        .collect::<Result<Vec<_>, _>>()?;
    let avg = py::mean(&costs);
    let stdev = py::stdev(&costs);
    let n = costs.len();
    let (slope, intercept) = regression(&costs, avg);
    let direction = if slope.abs() < avg * 0.02 {
        "STABLE"
    } else if slope > 0.0 {
        "UP"
    } else {
        "DOWN"
    };
    let proj_total = py::sum((0..7).map(|i| pos(slope * (n + i) as f64 + intercept)));
    let mid = n / 2;
    let first_half = if mid > 0 {
        py::mean(&costs[..mid])
    } else {
        0.0
    };
    let second_half = py::mean(&costs[mid..]);
    let lines = [
        format!("Usage trend — last {days} days\n"),
        format!(
            "Direction:       {direction} ({} $/day)",
            fixed(slope, 4, false, true)
        ),
        format!("Avg daily cost:  ${}", fixed(avg, 2, true, false)),
        format!("Std deviation:   ${}", fixed(stdev, 2, true, false)),
        format!(
            "First half avg:  ${}/day",
            fixed(first_half, 2, true, false)
        ),
        format!(
            "Second half avg: ${}/day ({})",
            fixed(second_half, 2, true, false),
            py::pct_change(first_half, second_half)
        ),
        format!(
            "\n7-day projection: ${} total (${}/day avg)",
            fixed(proj_total, 2, true, false),
            fixed(proj_total / 7.0, 2, true, false)
        ),
    ];
    Ok(lines.join("\n"))
}

fn detect_anomalies(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let threshold = a.float("threshold_std");
    let th = py::float_repr(threshold);
    let params = range_params(data, days, None)?;
    let rows = rows(data.rpc("get_usage_summary", &params)?);
    if rows.len() < 3 {
        return Ok(format!(
            "Not enough data (need 3+ days, have {}).",
            rows.len()
        ));
    }
    let q = Value::from("?");
    let daily = rows
        .iter()
        .map(|r| {
            Ok((
                py::get(r, "date", &q).clone(),
                py::float_of(r, "total_cost")?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let costs: Vec<f64> = daily.iter().map(|d| d.1).collect();
    let avg = py::mean(&costs);
    let stdev = py::stdev(&costs);
    if stdev == 0.0 {
        return Ok(format!(
            "No variation in daily costs over the last {days} days (avg: ${}/day).",
            fixed(avg, 2, true, false)
        ));
    }
    let anomalies: Vec<(&Value, f64, f64, f64)> = daily
        .iter()
        .filter_map(|(dt, cost)| {
            let z = (cost - avg) / stdev;
            (z.abs() >= threshold).then_some((dt, *cost, cost - avg, z))
        })
        .collect();
    if anomalies.is_empty() {
        return Ok(format!(
            "No anomalies detected in the last {days} days.\nAverage: ${}/day, StdDev: ${}, Threshold: {th}x",
            fixed(avg, 2, true, false),
            fixed(stdev, 2, true, false)
        ));
    }
    let mut lines = vec![
        format!(
            "Anomalies detected — last {days} days (avg: ${}/day, threshold: {th}x StdDev)\n",
            fixed(avg, 2, true, false)
        ),
        format!(
            "{:<12} {:>10} {:>10} {:>8}",
            "Date", "Cost", "vs Avg", "Z-score"
        ),
        "-".repeat(44),
    ];
    for (dt, cost, diff, z) in anomalies {
        let arrow = if diff >= 0.0 { "+" } else { "" };
        lines.push(format!(
            "{} ${} {arrow}${} {}",
            py::spec_s(dt, 12, false)?,
            money(cost, 9),
            money(diff, 8),
            rjust(&fixed(z, 1, false, true), 8)
        ));
    }
    Ok(lines.join("\n"))
}

fn compare_projects(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days = a.int("days");
    let (pa, pb) = (a.str("project_a"), a.str("project_b"));
    let params = range_params(data, days, None)?;
    let rows = rows(data.rpc("get_project_costs", &params)?);
    // {r["project"]: r}: the last row with that name wins.
    for r in &rows {
        py::idx(r, "project")?;
    }
    let find = |name: &str| {
        rows.iter()
            .rev()
            .find(|r| r.get("project").and_then(Value::as_str) == Some(name))
            .filter(|r| !r.is_empty())
    };
    let (ra, rb) = (find(pa), find(pb));
    let (ra, rb) = match (ra, rb) {
        (None, None) => {
            return Ok(format!(
                "Neither '{pa}' nor '{pb}' found in the last {days} days."
            ))
        }
        (None, Some(b)) => {
            return Ok(format!(
                "Project '{pa}' not found. '{pb}' cost: ${}",
                fixed(py::float_of(b, "total_cost")?, 2, true, false)
            ))
        }
        (Some(a), None) => {
            return Ok(format!(
                "Project '{pb}' not found. '{pa}' cost: ${}",
                fixed(py::float_of(a, "total_cost")?, 2, true, false)
            ))
        }
        (Some(a), Some(b)) => (a, b),
    };
    let cost_a = py::float_of(ra, "total_cost")?;
    let cost_b = py::float_of(rb, "total_cost")?;
    let tokens_a = py::int_of(ra, "total_tokens")?;
    let tokens_b = py::int_of(rb, "total_tokens")?;
    let dash = Value::from("—");
    let zero = int0();
    let mut lines = vec![
        format!("Project comparison — last {days} days\n"),
        format!("{:15} {pa:>20} {pb:>20} {:>10}", "", "Diff"),
        "-".repeat(68),
        format!(
            "{:<15} ${} ${} {:>10}",
            "Cost",
            money(cost_a, 19),
            money(cost_b, 19),
            py::pct_change(cost_a, cost_b)
        ),
        format!(
            "{:<15} {} {} {:>10}",
            "Tokens",
            rjust(&int_comma(tokens_a), 20),
            rjust(&int_comma(tokens_b), 20),
            py::pct_change(tokens_a as f64, tokens_b as f64)
        ),
        format!(
            "{:<15} {} {}",
            "Primary model",
            py::spec_s(py::or(ra, "primary_model", &dash), 20, true)?,
            py::spec_s(py::or(rb, "primary_model", &dash), 20, true)?
        ),
        format!(
            "{:<15} {} {}",
            "Machines",
            py::spec(py::get(ra, "machines_used", &zero), 20, true)?,
            py::spec(py::get(rb, "machines_used", &zero), 20, true)?
        ),
    ];
    if cost_a + cost_b > 0.0 {
        let winner = if cost_a < cost_b { pa } else { pb };
        lines.push(format!(
            "\n{winner} is cheaper by ${}",
            fixed((cost_b - cost_a).abs(), 2, true, false)
        ));
    }
    Ok(lines.join("\n"))
}

fn get_cost_forecast(data: &dyn Data, a: &Args) -> Result<String, String> {
    data.connect()?;
    let days_ahead = a.int("days_ahead");
    let today = data.today();
    let params = range_params(data, 14, None)?;
    let rows = rows(data.rpc("get_usage_summary", &params)?);
    if rows.len() < 3 {
        return Ok(format!(
            "Not enough data for forecast (need 3+ days, have {}).",
            rows.len()
        ));
    }
    let costs = rows
        .iter()
        .map(|r| py::float_of(r, "total_cost"))
        .collect::<Result<Vec<_>, _>>()?;
    let n = costs.len();
    let avg = py::mean(&costs);
    let stdev = py::stdev(&costs);
    let (slope, intercept) = regression(&costs, avg);
    let forecasts: Vec<f64> = (0..days_ahead.max(0))
        .map(|i| pos(slope * (n as i64 + i) as f64 + intercept))
        .collect();
    let total = py::sum(forecasts.iter().copied());
    let avg_forecast = if days_ahead > 0 {
        total / days_ahead as f64
    } else {
        0.0
    };
    let low = py::sum(forecasts.iter().map(|f| pos(f - stdev)));
    let high = py::sum(forecasts.iter().map(|f| f + stdev));
    let mut lines = vec![
        format!("Cost forecast — next {days_ahead} days (based on last {n} days)\n"),
        format!("Predicted total:  ${}", fixed(total, 2, true, false)),
        format!(
            "Daily average:    ${}/day",
            fixed(avg_forecast, 2, true, false)
        ),
        format!(
            "Confidence range: ${} — ${}",
            fixed(low, 2, true, false),
            fixed(high, 2, true, false)
        ),
        format!("Trend:            {} $/day", fixed(slope, 4, false, true)),
        format!(
            "\nRecent average:   ${}/day (last {n} days)",
            fixed(avg, 2, true, false)
        ),
        format!("\n{:<5} {:<12} {:>10}", "Day", "Date", "Predicted"),
        "-".repeat(30),
    ];
    for (i, cost) in forecasts.iter().enumerate() {
        let d = shift(today, i as i64 + 1)?;
        lines.push(format!("{:<5} {:<12} ${}", i + 1, iso(d), money(*cost, 9)));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods() {
        // 2026-12-08 is a Tuesday.
        let t = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let r = |n| resolve_period(t, n).unwrap();
        assert_eq!(
            r("this_week"),
            ("2026-12-07".into(), "2026-12-08".into(), "This week")
        );
        assert_eq!(
            r("last_week"),
            ("2026-11-30".into(), "2026-12-06".into(), "Last week")
        );
        assert_eq!(
            r("last_month"),
            ("2026-11-01".into(), "2026-11-30".into(), "Last month")
        );
        assert_eq!(r("yesterday").0, "2026-12-07");
        assert!(resolve_period(t, "x")
            .unwrap_err()
            .starts_with("Unknown period 'x'. Use: today,"));
    }

    #[test]
    fn titles() {
        assert_eq!(title("machine_id"), "Machine Id");
        assert_eq!(title("period_a"), "Period A");
    }
}

#[cfg(test)]
mod reading_age_tests {
    use super::*;

    fn age(row: Value) -> String {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-24T12:00:00Z").unwrap();
        reading_age(row.as_object().unwrap(), now.with_timezone(&chrono::Utc))
    }

    #[test]
    fn says_how_old_a_reading_is() {
        assert_eq!(age(json!({})), "");
        assert_eq!(
            age(json!({"timestamp": "2026-12-24T11:55:00+00:00", "details": null})),
            " (read 5 min ago)"
        );
        // Unchanged since the morning, but Claude confirmed it a moment ago.
        assert_eq!(
            age(json!({"timestamp": "2026-12-24T06:00:00+00:00",
                "details": {"checked_at": "2026-12-24T12:00:00+00:00", "login_error": null}})),
            " (read just now)"
        );
        assert_eq!(
            age(json!({"timestamp": "2026-12-24T09:00:00+00:00",
                "details": {"login_error": {"at": "2026-12-24T09:10:00+00:00"}}})),
            " (read 3 h ago; old reading, the current values may differ; \
             the Claude login expired there: run `claude auth login`)"
        );
        assert_eq!(
            age(json!({"timestamp": "2026-12-20T12:00:00+00:00"})),
            " (read 4 days ago; old reading, the current values may differ)"
        );
    }
}
