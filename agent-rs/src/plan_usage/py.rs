//! The few Python behaviours the shared files and the status line depend on:
//! `json.dumps` (ASCII-only output, Python float repr), `str()`, truthiness,
//! `round(x, 1)`, and `datetime.fromisoformat` / `isoformat`.
//!
//! The Python agent hashes `json.dumps(...)` output and writes files the Rust
//! agent reads back (and the other way round), so these must match byte for
//! byte on the values the agents produce.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use serde_json::{Map, Value};

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `isinstance(v, (int, float))` (bools are ints in Python) as a float.
pub fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// `x or {}` for a value used as a dict: Some(map) when it is one (or falsy),
/// None when Python would fail with AttributeError.
pub fn dict_or_empty(v: Option<&Value>) -> Option<Map<String, Value>> {
    match v {
        Some(Value::Object(m)) => Some(m.clone()),
        None => Some(Map::new()),
        Some(v) if !truthy(v) => Some(Map::new()),
        Some(_) => None,
    }
}

/// `repr(float)`: the shortest round-trip digits, in Python's layout
/// (`12.0`, `1e-05`, `1e+16`, `1.2345678901234568e+17`).
pub fn float_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let e_form = format!("{:e}", v.abs()); // "1.5e-5", "0e0"
    let (mant, exp) = e_form.split_once('e').expect("LowerExp has an exponent");
    let exp: i32 = exp.parse().expect("LowerExp exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let n = digits.len() as i32;
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let decpt = exp + 1;
    if -4 < decpt && decpt <= 16 {
        let body = if decpt <= 0 {
            format!("0.{}{}", "0".repeat((-decpt) as usize), digits)
        } else if decpt < n {
            format!(
                "{}.{}",
                &digits[..decpt as usize],
                &digits[decpt as usize..]
            )
        } else {
            format!("{}{}.0", digits, "0".repeat((decpt - n) as usize))
        };
        format!("{sign}{body}")
    } else {
        let rest = if n > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let es = if exp < 0 { '-' } else { '+' };
        format!("{sign}{}{rest}e{es}{:02}", &digits[..1], exp.abs())
    }
}

/// `round(x, 1)`: correctly rounded, ties to even on the exact binary value.
pub fn round1(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    format!("{v:.1}").parse().unwrap_or(v)
}

fn number_text(n: &serde_json::Number) -> String {
    if n.is_f64() {
        float_repr(n.as_f64().unwrap_or(0.0))
    } else {
        n.to_string()
    }
}

/// `str(v)` of a value as `json.loads` would have produced it.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// `repr(v)`.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => number_text(n),
        Value::String(s) => str_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", str_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let n = c as u32;
                out.push_str(&if n < 0x100 {
                    format!("\\x{n:02x}")
                } else if n < 0x10000 {
                    format!("\\u{n:04x}")
                } else {
                    format!("\\U{n:08x}")
                })
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `str.isprintable()` for the characters that matter here: controls,
/// separators other than space, format characters and private use are not.
/// (Unassigned code points, which Python also escapes, are not tracked.)
fn printable(c: char) -> bool {
    !matches!(c as u32,
        0x00..=0x1f | 0x7f..=0xa0 | 0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f
        | 0x1680 | 0x180e | 0x2000..=0x200f | 0x2028..=0x202f | 0x205f..=0x2064
        | 0x2066..=0x206f | 0x3000 | 0xd800..=0xf8ff | 0xfeff | 0xfff9..=0xfffb
        | 0xe0001 | 0xe0020..=0xe007f | 0xf0000..=0x10ffff)
}

/// `json.dumps(v)` (`compact`: `separators=(",", ":")`), `ensure_ascii=True`.
pub fn dumps(v: &Value, sort_keys: bool, compact: bool) -> String {
    let mut out = String::new();
    write_json(&mut out, v, sort_keys, compact);
    out
}

fn write_json(out: &mut String, v: &Value, sort_keys: bool, compact: bool) {
    let (item, key) = if compact { (",", ":") } else { (", ", ": ") };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number_text(n)),
        Value::String(s) => write_str(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(item);
                }
                write_json(out, x, sort_keys, compact);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            let mut entries: Vec<(&String, &Value)> = o.iter().collect();
            if sort_keys {
                entries.sort_by(|a, b| a.0.cmp(b.0));
            }
            for (i, (k, x)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(item);
                }
                write_str(out, k);
                out.push_str(key);
                write_json(out, x, sort_keys, compact);
            }
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// A Python `datetime`: naive, or aware with a UTC offset in microseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PyDateTime {
    pub naive: NaiveDateTime,
    pub offset_us: Option<i64>,
}

impl PyDateTime {
    pub fn utc(naive: NaiveDateTime) -> PyDateTime {
        PyDateTime {
            naive,
            offset_us: Some(0),
        }
    }

    /// `isoformat()`.
    pub fn isoformat(&self) -> String {
        let t = &self.naive;
        let mut s = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            t.year(),
            t.month(),
            t.day(),
            t.hour(),
            t.minute(),
            t.second()
        );
        let us = t.nanosecond() / 1000;
        if us != 0 {
            s.push_str(&format!(".{us:06}"));
        }
        if let Some(off) = self.offset_us {
            let (sign, off) = if off < 0 { ('-', -off) } else { ('+', off) };
            let (hh, rest) = (off / 3_600_000_000, off % 3_600_000_000);
            let (mm, rest) = (rest / 60_000_000, rest % 60_000_000);
            s.push_str(&format!("{sign}{hh:02}:{mm:02}"));
            if rest != 0 {
                s.push_str(&format!(":{:02}", rest / 1_000_000));
                if rest % 1_000_000 != 0 {
                    s.push_str(&format!(".{:06}", rest % 1_000_000));
                }
            }
        }
        s
    }

    /// The UTC instant; a naive time is taken as local time (`astimezone`).
    pub fn to_utc(&self) -> Option<NaiveDateTime> {
        match self.offset_us {
            Some(off) => self.naive.checked_sub_signed(Duration::microseconds(off)),
            None => {
                let local = chrono::Local.from_local_datetime(&self.naive);
                local
                    .earliest()
                    .or_else(|| local.latest())
                    .map(|t| t.naive_utc())
            }
        }
    }

    /// `astimezone(timezone.utc)`.
    pub fn astimezone_utc(&self) -> Option<PyDateTime> {
        self.to_utc().map(PyDateTime::utc)
    }
}

fn digits(c: &[char], pos: usize, n: usize) -> Option<u32> {
    let s = c.get(pos..pos + n)?;
    if !s.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.iter().collect::<String>().parse().ok()
}

fn find_separator(c: &[char]) -> Option<usize> {
    let n = c.len();
    if n == 7 {
        return Some(7);
    }
    if c[4] == '-' {
        if c[5] == 'W' {
            if n > 8 && c[8] == '-' {
                if n == 9 {
                    return None;
                }
                if n > 10 && c[10].is_ascii_digit() {
                    return Some(8);
                }
                return Some(10);
            }
            return Some(8);
        }
        return Some(10);
    }
    if c[4] == 'W' {
        let mut idx = 7;
        while idx < n && c[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx < 9 {
            return Some(idx);
        }
        return Some(if idx % 2 == 0 { 7 } else { 8 });
    }
    Some(8)
}

fn parse_date(d: &[char]) -> Option<NaiveDate> {
    if ![7, 8, 10].contains(&d.len()) {
        return None;
    }
    let year = digits(d, 0, 4)? as i32;
    if year < 1 {
        return None;
    }
    let has_sep = d[4] == '-';
    let mut pos = 4 + has_sep as usize;
    if d.get(pos) == Some(&'W') {
        pos += 1;
        let week = digits(d, pos, 2)?;
        pos += 2;
        let mut day = 1;
        if d.len() > pos {
            if (d[pos] == '-') != has_sep {
                return None;
            }
            pos += has_sep as usize;
            day = digits(d, pos, 1)?;
        }
        let wd = match day {
            1 => chrono::Weekday::Mon,
            2 => chrono::Weekday::Tue,
            3 => chrono::Weekday::Wed,
            4 => chrono::Weekday::Thu,
            5 => chrono::Weekday::Fri,
            6 => chrono::Weekday::Sat,
            7 => chrono::Weekday::Sun,
            _ => return None,
        };
        return NaiveDate::from_isoywd_opt(year, week, wd);
    }
    let month = digits(d, pos, 2)?;
    pos += 2;
    if (d.get(pos) == Some(&'-')) != has_sep {
        return None;
    }
    pos += has_sep as usize;
    let day = digits(d, pos, 2)?;
    NaiveDate::from_ymd_opt(year, month, day)
}

// The time part follows CPython's C parser (`_datetimemodule.c`, the one
// `datetime.fromisoformat` really runs), quirks included: like the C code on
// its NUL-terminated string, it may look one character past a component.

/// The char at `i`, or NUL past the end.
fn at(s: &[char], i: usize) -> char {
    s.get(i).copied().unwrap_or('\0')
}

fn digits_at(s: &[char], p: usize, n: usize) -> Option<u32> {
    let mut v = 0;
    for k in 0..n {
        let c = at(s, p + k);
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + c as u32 - '0' as u32;
    }
    Some(v)
}

/// C `parse_hh_mm_ss_ff` over `s[start..end]`: [h, m, s, us], and whether
/// something follows (the C return value 1).
#[allow(clippy::needless_range_loop)] // mirrors the C loop
fn parse_hh_mm_ss_ff(s: &[char], start: usize, end: usize) -> Option<([u32; 4], bool)> {
    let mut vals = [0u32; 4];
    let mut p = start;
    let mut has_sep = true;
    for i in 0..3 {
        vals[i] = digits_at(s, p, 2)?;
        p += 2;
        let c = at(s, p);
        p += 1;
        if i == 0 {
            has_sep = c == ':';
        }
        if p >= end {
            return Some((vals, c != '\0'));
        } else if has_sep && c == ':' {
            if i == 2 {
                return None; // malformed microsecond separator
            }
        } else if c == '.' || c == ',' {
            // CPython 3.13 takes a fraction after the hour or minute too
            // ("03:50.5" is 03:50:00.5).
            break;
        } else if !has_sep {
            p -= 1;
        } else {
            return None; // malformed time separator
        }
    }
    let to_parse = end.saturating_sub(p).min(6);
    let mut us = digits_at(s, p, to_parse)?;
    for _ in to_parse..6 {
        us *= 10;
    }
    vals[3] = us;
    p += to_parse;
    while at(s, p).is_ascii_digit() {
        p += 1; // skip truncated digits
    }
    Some((vals, at(s, p) != '\0'))
}

/// C `parse_isoformat_time`: (h, m, s, us, UTC offset in µs or None).
fn parse_time(t: &[char]) -> Option<(u32, u32, u32, u32, Option<i64>)> {
    let end = t.len();
    let tz = t
        .iter()
        .position(|c| matches!(c, 'Z' | '+' | '-'))
        .unwrap_or(end);
    let ([h, m, s, us], rest) = parse_hh_mm_ss_ff(t, 0, tz)?;
    if tz >= end {
        // No time zone: anything left at the end is an error.
        return (!rest).then_some((h, m, s, us, None));
    }
    if t[tz] == 'Z' {
        return (at(t, tz + 1) == '\0').then_some((h, m, s, us, Some(0)));
    }
    let sign = if t[tz] == '-' { -1 } else { 1 };
    let ([th, tm, ts, tus], rest) = parse_hh_mm_ss_ff(t, tz + 1, end)?;
    if rest {
        return None;
    }
    let total = ((th as i64 * 60 + tm as i64) * 60 + ts as i64) * 1_000_000 + tus as i64;
    if total >= 86_400_000_000 {
        return None; // timezone() refuses a day or more
    }
    Some((h, m, s, us, Some(sign * total)))
}

/// `datetime.fromisoformat(s)` (CPython 3.11+), None for a ValueError.
pub fn fromisoformat(s: &str) -> Option<PyDateTime> {
    let c: Vec<char> = s.chars().collect();
    if c.len() < 7 {
        return None;
    }
    let sep = find_separator(&c)?;
    let date = parse_date(c.get(..sep)?)?;
    // A separator means a time must follow (an empty one is an error).
    let (h, m, sec, us, offset) = if c.len() > sep {
        parse_time(&c[sep + 1..])?
    } else {
        (0, 0, 0, 0, None)
    };
    let naive = date.and_hms_micro_opt(h, m, sec, us)?;
    Some(PyDateTime {
        naive,
        offset_us: offset,
    })
}

/// `datetime.fromtimestamp(ts, tz=timezone.utc)`, microseconds rounded half
/// to even as CPython does.
pub fn from_timestamp_utc(ts: f64) -> Option<PyDateTime> {
    if !ts.is_finite() {
        return None;
    }
    let mut int = ts.trunc();
    let mut frac = ((ts - int) * 1e6).round_ties_even();
    if frac >= 1e6 {
        frac -= 1e6;
        int += 1.0;
    } else if frac < 0.0 {
        frac += 1e6;
        int -= 1.0;
    }
    let t = chrono::DateTime::from_timestamp(int as i64, (frac as u32) * 1000)?;
    if !(1..=9999).contains(&t.year()) {
        return None;
    }
    Some(PyDateTime::utc(t.naive_utc()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn float_repr_like_python() {
        for (v, s) in [
            (12.0, "12.0"),
            (51.6, "51.6"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (1.5e-5, "1.5e-05"),
            (0.0001, "0.0001"),
            (1e-5, "1e-05"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (-2.5, "-2.5"),
            (1796000000.0, "1796000000.0"),
        ] {
            assert_eq!(float_repr(v), s, "{v:e}");
        }
    }

    #[test]
    fn rounding_like_python() {
        // f"{v:.0f}", f"{v:.2f}", round(v, 1), as printed by CPython 3.13.
        for (v, f0, f2, r1) in [
            (12.5, "12", "12.50", 12.5),
            (13.5, "14", "13.50", 13.5),
            (0.5, "0", "0.50", 0.5),
            (-0.4, "-0", "-0.40", -0.4),
            (2.675, "3", "2.67", 2.7),
            (0.125, "0", "0.12", 0.1),
            (0.25, "0", "0.25", 0.2),
            (0.35, "0", "0.35", 0.3),
            (1.5e-5, "0", "0.00", 0.0),
        ] {
            assert_eq!(format!("{v:.0}"), f0);
            assert_eq!(format!("{v:.2}"), f2);
            assert_eq!(round1(v), r1, "{v}");
        }
        assert_eq!(format!("{:.0}", 1e16), "10000000000000000");
    }

    #[test]
    fn dumps_like_python() {
        // The escapes are spelled out with a placeholder so no editor turns
        // them into the characters themselves.
        let esc = |s: &str| s.replace('|', "\\");
        let v = json!({"b": [1, 2.0, null, true], "a": "\u{e9}\u{1F600}\"\n\u{7f}", "c": {}});
        assert_eq!(
            dumps(&v, false, false),
            esc(r#"{"b": [1, 2.0, null, true], "a": "|u00e9|ud83d|ude00|"|n|u007f", "c": {}}"#)
        );
        assert_eq!(
            dumps(&v, true, true),
            esc(r#"{"a":"|u00e9|ud83d|ude00|"|n|u007f","b":[1,2.0,null,true],"c":{}}"#)
        );
    }

    #[test]
    fn str_like_python() {
        assert_eq!(py_str(&json!(null)), "None");
        assert_eq!(py_str(&json!(5)), "5");
        assert_eq!(py_str(&json!(5.0)), "5.0");
        assert_eq!(py_str(&json!("x")), "x");
        assert_eq!(
            py_str(&json!(["a", null, {"k": "it's"}])),
            "['a', None, {'k': \"it's\"}]"
        );
    }

    #[test]
    fn isoformat_like_python() {
        // Inputs and outputs from CPython 3.13's datetime.fromisoformat(s).isoformat().
        for (s, want) in [
            (
                "2026-12-04T03:50:00.536494+00:00",
                Some("2026-12-04T03:50:00.536494+00:00"),
            ),
            (
                "2026-12-04T03:50:00.5364941234+00:00",
                Some("2026-12-04T03:50:00.536494+00:00"),
            ),
            (
                "2026-12-04T03:50:00.5+01:00",
                Some("2026-12-04T03:50:00.500000+01:00"),
            ),
            ("2026-12-04 03:50", Some("2026-12-04T03:50:00")),
            ("2026-12-04", Some("2026-12-04T00:00:00")),
            ("2026-12-04T03", Some("2026-12-04T03:00:00")),
            (
                "2026-12-04T03:50:00,5+00:00",
                Some("2026-12-04T03:50:00.500000+00:00"),
            ),
            (
                "2026-12-04T03:50:00+0100",
                Some("2026-12-04T03:50:00+01:00"),
            ),
            ("2026-12-04T03:50:00+01", Some("2026-12-04T03:50:00+01:00")),
            (
                "2026-12-04T03:50:00+01:00:30",
                Some("2026-12-04T03:50:00+01:00:30"),
            ),
            ("20261204T035000", Some("2026-12-04T03:50:00")),
            ("2026-12-04T03:50:00.12", Some("2026-12-04T03:50:00.120000")),
            ("2026-12-04T03:50:00Z", Some("2026-12-04T03:50:00+00:00")),
            (
                "2026-12-04T03:50:00-00:00",
                Some("2026-12-04T03:50:00+00:00"),
            ),
            (
                "2026-12-04T03:50:00-05:30",
                Some("2026-12-04T03:50:00-05:30"),
            ),
            ("None", None),
            ("2026-13-04", None),
            ("2026-12-04T25:00", None),
            ("x", None),
        ] {
            assert_eq!(
                fromisoformat(s).map(|t| t.isoformat()).as_deref(),
                want,
                "{s}"
            );
        }
        let t = fromisoformat("2026-12-04T03:50:00-05:30").unwrap();
        assert_eq!(
            t.astimezone_utc().unwrap().isoformat(),
            "2026-12-04T09:20:00+00:00"
        );
    }

    #[test]
    fn timestamps_like_python() {
        assert_eq!(
            from_timestamp_utc(1796000000.0).unwrap().isoformat(),
            "2026-11-30T00:53:20+00:00"
        );
        assert_eq!(
            from_timestamp_utc(1796000000.25).unwrap().isoformat(),
            "2026-11-30T00:53:20.250000+00:00"
        );
    }
}
