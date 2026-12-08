//! The bits of Python the MCP tools' text depends on: `format()` specs
//! (`{x:>9,.2f}`, `{n:>13,}`, `{v:>5}`), `str()`/`repr()` of JSON values,
//! `float(x or 0)` / `int(x or 0)`, `sum()` of floats (compensated since
//! Python 3.12) and `statistics.mean`/`stdev`.

use serde_json::{Map, Value};

/// `format(x, "[+][,].{prec}f")` without width.
pub fn fixed(x: f64, prec: usize, comma: bool, plus: bool) -> String {
    if x.is_nan() {
        return if plus { "+nan".into() } else { "nan".into() };
    }
    let neg = x.is_sign_negative();
    let body = if x.is_infinite() {
        "inf".to_string()
    } else {
        let s = format!("{:.*}", prec, x.abs());
        if comma {
            match s.split_once('.') {
                Some((int, frac)) => format!("{}.{frac}", group(int)),
                None => group(&s),
            }
        } else {
            s
        }
    };
    if neg {
        format!("-{body}")
    } else if plus {
        format!("+{body}")
    } else {
        body
    }
}

/// `format(n, ",")`.
pub fn int_comma(n: i128) -> String {
    let g = group(&n.unsigned_abs().to_string());
    if n < 0 {
        format!("-{g}")
    } else {
        g
    }
}

fn group(digits: &str) -> String {
    let b = digits.as_bytes();
    let mut out = String::with_capacity(b.len() + b.len() / 3);
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*c as char);
    }
    out
}

/// `format(s, ">w")` (Python counts code points, as Rust's `{:>w}` does).
pub fn rjust(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}

pub fn ljust(s: &str, w: usize) -> String {
    format!("{s:<w$}")
}

/// `repr(float)` / `str(float)`: shortest round trip, `1.0`, `1e-05`, `1e+16`.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let sci = format!("{x:e}"); // "-1.2345e3", "1e16", "0e0"
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mant) = match mant.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mant),
    };
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    if (-4..16).contains(&exp) {
        let point = exp + 1;
        let s = if point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            let (a, b) = digits.split_at(point as usize);
            format!("{a}.{b}")
        };
        format!("{sign}{s}")
    } else {
        let (first, rest) = digits.split_at(1);
        let m = if rest.is_empty() {
            first.to_string()
        } else {
            format!("{first}.{rest}")
        };
        let es = if exp < 0 { "-" } else { "+" };
        format!("{sign}{m}e{es}{:02}", exp.abs())
    }
}

fn number_str(n: &serde_json::Number) -> String {
    if n.is_i64() || n.is_u64() {
        n.to_string()
    } else {
        float_repr(n.as_f64().unwrap_or(0.0))
    }
}

/// `str(v)` of a value decoded from JSON.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// `repr(v)` of a value decoded from JSON.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => number_str(n),
        Value::String(s) => str_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{}: {}", str_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn str_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// The Python type name of a JSON value, for error messages.
pub fn py_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `format(v, "<w")` / `format(v, ">w")` for a JSON value (str, int, float;
/// `None` raises like Python does).
pub fn spec(v: &Value, w: usize, right: bool) -> Result<String, String> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => number_str(n),
        // bool is an int: format(True, ">5") == "    1"
        Value::Bool(b) => (*b as u8).to_string(),
        other => {
            return Err(format!(
                "unsupported format string passed to {}.__format__",
                py_type(other)
            ))
        }
    };
    Ok(if right { rjust(&s, w) } else { ljust(&s, w) })
}

/// `format(v, "<ws")`: only strings take the `s` code.
pub fn spec_s(v: &Value, w: usize, right: bool) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(if right { rjust(s, w) } else { ljust(s, w) }),
        Value::Null | Value::Array(_) | Value::Object(_) => Err(format!(
            "unsupported format string passed to {}.__format__",
            py_type(v)
        )),
        other => Err(format!(
            "Unknown format code 's' for object of type '{}'",
            py_type(other)
        )),
    }
}

/// Python truthiness.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// `r.get(key, default)`.
pub fn get<'a>(r: &'a Map<String, Value>, key: &str, default: &'a Value) -> &'a Value {
    r.get(key).unwrap_or(default)
}

/// `r[key]` (a missing key is a `KeyError`, shown as `'key'`).
pub fn idx<'a>(r: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    r.get(key).ok_or_else(|| format!("'{key}'"))
}

/// `r.get(key) or default`.
pub fn or<'a>(r: &'a Map<String, Value>, key: &str, default: &'a Value) -> &'a Value {
    match r.get(key) {
        Some(v) if truthy(v) => v,
        _ => default,
    }
}

/// `float(r.get(key, 0) or 0)`.
pub fn float_of(r: &Map<String, Value>, key: &str) -> Result<f64, String> {
    match r.get(key) {
        Some(v) if truthy(v) => to_float(v),
        _ => Ok(0.0),
    }
}

/// `int(r.get(key, 0) or 0)`.
pub fn int_of(r: &Map<String, Value>, key: &str) -> Result<i128, String> {
    match r.get(key) {
        Some(v) if truthy(v) => to_int(v),
        _ => Ok(0),
    }
}

/// `float(v)`.
pub fn to_float(v: &Value) -> Result<f64, String> {
    match v {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::Bool(b) => Ok(*b as u8 as f64),
        Value::String(s) => parse_py_float(s)
            .ok_or_else(|| format!("could not convert string to float: {}", str_repr(s))),
        other => Err(format!(
            "float() argument must be a string or a real number, not '{}'",
            py_type(other)
        )),
    }
}

pub fn parse_py_float(s: &str) -> Option<f64> {
    let t = s.trim().replace('_', "");
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok()
}

/// `int(v)`.
pub fn to_int(v: &Value) -> Result<i128, String> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i as i128)
            } else if let Some(u) = n.as_u64() {
                Ok(u as i128)
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.is_finite() {
                    Ok(f.trunc() as i128)
                } else {
                    Err("cannot convert float infinity to integer".into())
                }
            }
        }
        Value::Bool(b) => Ok(*b as i128),
        Value::String(s) => s
            .trim()
            .replace('_', "")
            .parse::<i128>()
            .map_err(|_| format!("invalid literal for int() with base 10: {}", str_repr(s))),
        other => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            py_type(other)
        )),
    }
}

/// `sum(floats)` as CPython 3.12+ does it (Neumaier compensation).
pub fn sum(xs: impl IntoIterator<Item = f64>) -> f64 {
    let mut s = 0.0f64;
    let mut c = 0.0f64;
    for x in xs {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    if c != 0.0 && c.is_finite() {
        s += c;
    }
    s
}

/// `math.fsum`: the correctly rounded sum (Shewchuk's partials), returned
/// as the partials so callers can keep the exact value.
fn partials(xs: &[f64]) -> Vec<f64> {
    let mut p: Vec<f64> = Vec::new();
    for &x0 in xs {
        let mut x = x0;
        let mut i = 0;
        for j in 0..p.len() {
            let mut y = p[j];
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0.0 {
                p[i] = lo;
                i += 1;
            }
            x = hi;
        }
        p.truncate(i);
        p.push(x);
    }
    p
}

/// Exact sum as a double-double (hi + lo).
fn exact_sum(xs: &[f64]) -> (f64, f64) {
    let p = partials(xs);
    let mut hi = 0.0;
    let mut lo = 0.0;
    for &v in p.iter().rev() {
        let s = hi + v;
        let e = v - (s - hi);
        hi = s;
        lo += e;
    }
    let s = hi + lo;
    (s, lo - (s - hi))
}

/// `statistics.mean` (exact in Python; here the double-double sum divided
/// once, which matches it to the last bit outside of pathological cases).
pub fn mean(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    if xs.iter().all(|x| *x == xs[0]) {
        return xs[0];
    }
    let n = xs.len() as f64;
    let (hi, lo) = exact_sum(xs);
    let q = hi / n;
    // remainder of hi / n, then correct q with it and lo
    let r = q.mul_add(-n, hi) + lo;
    q + r / n
}

/// `statistics.stdev` (sample standard deviation).
pub fn stdev(xs: &[f64]) -> f64 {
    if xs.len() < 2 || xs.iter().all(|x| *x == xs[0]) {
        return 0.0;
    }
    let m = mean(xs);
    let sq: Vec<f64> = xs.iter().map(|x| (x - m) * (x - m)).collect();
    let (hi, lo) = exact_sum(&sq);
    ((hi + lo) / (xs.len() - 1) as f64).sqrt()
}

/// `_pct_change(old, new)` from the Python server.
pub fn pct_change(old: f64, new: f64) -> String {
    if old == 0.0 {
        return if new > 0.0 { "+100%" } else { "0%" }.into();
    }
    format!("{}%", fixed((new - old) / old * 100.0, 1, false, true))
}

/// `seq[:n]` length for a list of `len` items.
pub fn head_len(len: usize, n: i64) -> usize {
    if n >= 0 {
        (n as usize).min(len)
    } else {
        len.saturating_sub(n.unsigned_abs() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_like_python() {
        assert_eq!(fixed(1234567.891, 2, true, false), "1,234,567.89");
        assert_eq!(fixed(-1234.5, 2, true, false), "-1,234.50");
        assert_eq!(fixed(0.125, 2, false, false), "0.12");
        assert_eq!(fixed(2.5, 0, true, false), "2");
        assert_eq!(fixed(-0.0, 2, false, false), "-0.00");
        assert_eq!(fixed(0.0123, 4, false, true), "+0.0123");
        assert_eq!(fixed(999.995, 2, true, false), "1,000.00");
        assert_eq!(int_comma(-1234567), "-1,234,567");
        assert_eq!(int_comma(999), "999");
        assert_eq!(float_repr(2.0), "2.0");
        assert_eq!(float_repr(0.1), "0.1");
        assert_eq!(float_repr(1e16), "1e+16");
        assert_eq!(float_repr(1.5e-5), "1.5e-05");
        assert_eq!(float_repr(0.0001), "0.0001");
        assert_eq!(float_repr(123456.789), "123456.789");
        assert_eq!(float_repr(-0.0), "-0.0");
        assert_eq!(
            py_repr(&json!({"a": [1, 2.5, null, true], "b": "it's"})),
            "{'a': [1, 2.5, None, True], 'b': \"it's\"}"
        );
        assert_eq!(spec(&json!(3), 5, true).unwrap(), "    3");
        assert_eq!(spec(&json!(true), 5, true).unwrap(), "    1");
        assert!(spec(&Value::Null, 5, true).is_err());
        assert_eq!(head_len(5, -1), 4);
        assert_eq!(head_len(5, -9), 0);
        assert_eq!(head_len(5, 9), 5);
    }

    #[test]
    fn sums_and_stats_like_python() {
        // sum([0.1] * 10) == 1.0 on Python 3.12+ (was 0.9999999999999999)
        assert_eq!(sum(vec![0.1; 10]), 1.0);
        assert_eq!(mean(&[0.1, 0.1, 0.1]), 0.1);
        assert_eq!(stdev(&[0.3, 0.3, 0.3]), 0.0);
        // statistics.mean([1.0, 2.0, 4.0]) / stdev
        assert_eq!(mean(&[1.0, 2.0, 4.0]), 7.0 / 3.0);
        assert_eq!(stdev(&[1.0, 2.0, 4.0]), 1.5275252316519468);
        assert_eq!(pct_change(0.0, 1.0), "+100%");
        assert_eq!(pct_change(0.0, 0.0), "0%");
        assert_eq!(pct_change(2.0, 1.0), "-50.0%");
    }
}
