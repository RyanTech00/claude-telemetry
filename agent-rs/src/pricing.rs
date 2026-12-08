//! Claude model prices and the cost of one response.
//!
//! The rows are LiteLLM's (`model_prices_and_context_window.json`), the source
//! ccusage 20.1.2 prices with: every Claude row of the snapshot ccusage pins,
//! embedded from `data/litellm-claude.json` (made by `scripts/gen_prices.py`).
//! On top of them, the layers ccusage adds (`ccusage-core/src/pricing.rs:
//! complete_layers`): its built-in rows for models LiteLLM dropped, the curated
//! long-context tiers, the 4.6 models' 1M-beta schedule and the fast-mode
//! multipliers (`fast-multiplier-overrides.json`).
//!
//! Like ccusage's online mode, the rows can be refreshed from LiteLLM: at most
//! once per 24 hours, kept in `~/.claude-telemetry/prices.json` (Claude rows
//! only) and used instead of the embedded ones. Any failure falls back to the
//! last good copy, else the embedded rows, without a message. Off with
//! `CC_TELEMETRY_OFFLINE=1` or `features.price_refresh: false`.
//!
//! Model names: an exact row first; then the name without a provider prefix
//! (`anthropic/…`), then without a date suffix, each also case-insensitively.
//! Anything else costs 0, as in ccusage when no row matches.

use crate::parse::{Speed, Usage};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub write_5m: f64,
    pub write_1h: f64,
    pub read: f64,
}

/// Rates above a long-context threshold; a missing one falls back as in ccusage.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tier {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub write_5m: Option<f64>,
    pub write_1h: Option<f64>,
    pub read: Option<f64>,
}

impl Tier {
    const fn all(t: [f64; 5]) -> Tier {
        Tier {
            input: Some(t[0]),
            output: Some(t[1]),
            write_5m: Some(t[2]),
            write_1h: Some(t[3]),
            read: Some(t[4]),
        }
    }

    fn any(&self) -> bool {
        self.input.is_some()
            || self.output.is_some()
            || self.write_5m.is_some()
            || self.write_1h.is_some()
            || self.read.is_some()
    }
}

/// Cache rates as multiples of the input rate, for rows that lack them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CacheDefaults {
    pub write_x: f64,
    pub write_1h_x: f64,
    pub read_x: f64,
}

/// Anthropic: 1.25x five-minute writes, 2x one-hour writes, 0.1x reads.
const SURCHARGED: CacheDefaults = CacheDefaults {
    write_x: 1.25,
    write_1h_x: 2.0,
    read_x: 0.1,
};

/// The 1M-context beta of claude-opus-4-6 / claude-sonnet-4-6: a 200k
/// whole-request tier until 2026-03-13 (not for fast requests), flat after.
#[derive(Debug, PartialEq)]
pub struct Schedule {
    pub input: f64,
    pub output: f64,
    pub tier: Rates,
}

const OPUS_4_6_BETA: Schedule = Schedule {
    input: 5e-6,
    output: 25e-6,
    tier: r(10e-6, 37.5e-6, 12.5e-6, 20e-6, 1e-6),
};

const SONNET_4_6_BETA: Schedule = Schedule {
    input: 3e-6,
    output: 15e-6,
    tier: r(6e-6, 22.5e-6, 7.5e-6, 12e-6, 0.6e-6),
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LongContext {
    None,
    /// The whole request moves to `tier` when input + cache read + cache
    /// writes is strictly above `threshold`.
    WholeRequest {
        threshold: u64,
        tier: Tier,
    },
    /// Only the tokens of each bucket above `threshold` pay the tier.
    Marginal {
        threshold: u64,
        tier: Tier,
    },
    /// See [`Schedule`]. `base` already holds the scheduled rates.
    Schedule(&'static Schedule),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub base: Rates,
    pub fast_multiplier: f64,
    pub long: LongContext,
    pub defaults: CacheDefaults,
}

/// 2026-03-13T00:00:00Z: end of the long-context surcharge for the 4.6 models.
const SCHEDULE_CUTOFF_MS: i64 = 1_773_360_000_000;
const DEFAULT_THRESHOLD: u64 = 200_000;

const fn r(input: f64, output: f64, write_5m: f64, write_1h: f64, read: f64) -> Rates {
    Rates {
        input,
        output,
        write_5m,
        write_1h,
        read,
    }
}

// ---------------------------------------------------------------------------
// Rows

/// The LiteLLM fields ccusage reads (`pricing/litellm.rs`).
#[derive(Debug, Clone, Default, Deserialize)]
struct RawRow {
    input_cost_per_token: Option<f64>,
    output_cost_per_token: Option<f64>,
    cache_creation_input_token_cost: Option<f64>,
    cache_creation_input_token_cost_above_1hr: Option<f64>,
    cache_creation_input_token_cost_above_1hr_above_200k_tokens: Option<f64>,
    cache_read_input_token_cost: Option<f64>,
    input_cost_per_token_above_200k_tokens: Option<f64>,
    output_cost_per_token_above_200k_tokens: Option<f64>,
    cache_creation_input_token_cost_above_200k_tokens: Option<f64>,
    cache_read_input_token_cost_above_200k_tokens: Option<f64>,
    litellm_provider: Option<String>,
    provider_specific_entry: Option<SpeedEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct SpeedEntry {
    fast: Option<f64>,
}

/// A row while the layers are applied (ccusage `Pricing` before rates_at).
#[derive(Debug, Clone)]
struct Row {
    input: f64,
    output: f64,
    write_5m: Option<f64>,
    write_1h: Option<f64>,
    read: Option<f64>,
    long: Option<(LongMode, u64, Tier)>,
    fast: f64,
    defaults: CacheDefaults,
    schedule: Option<&'static Schedule>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LongMode {
    WholeRequest,
    Marginal,
}

const LOADED_FIELDS: [&str; 12] = [
    "input_cost_per_token",
    "output_cost_per_token",
    "cache_creation_input_token_cost",
    "cache_creation_input_token_cost_above_1hr",
    "cache_creation_input_token_cost_above_1hr_above_200k_tokens",
    "cache_read_input_token_cost",
    "input_cost_per_token_above_200k_tokens",
    "output_cost_per_token_above_200k_tokens",
    "cache_creation_input_token_cost_above_200k_tokens",
    "cache_read_input_token_cost_above_200k_tokens",
    "max_input_tokens",
    "litellm_provider",
];

/// Claude rows of a LiteLLM price file, with only the fields ccusage reads
/// (same filter as `scripts/gen_prices.py`).
pub fn claude_rows(litellm: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, row) in litellm {
        let Value::Object(row) = row else { continue };
        let anthropic = row.get("litellm_provider").and_then(Value::as_str) == Some("anthropic");
        if !(key.starts_with("claude-") || anthropic) {
            continue;
        }
        let mut kept = Map::new();
        for f in LOADED_FIELDS {
            if let Some(v) = row.get(f).filter(|v| !v.is_null()) {
                kept.insert(f.to_string(), v.clone());
            }
        }
        if let Some(Value::Object(entry)) = row.get("provider_specific_entry") {
            let tiers: Map<String, Value> = ["fast", "flex"]
                .into_iter()
                .filter_map(|t| {
                    let v = entry.get(t).filter(|v| !v.is_null())?;
                    Some((t.to_string(), v.clone()))
                })
                .collect();
            if !tiers.is_empty() {
                kept.insert("provider_specific_entry".into(), Value::Object(tiers));
            }
        }
        if kept.contains_key("input_cost_per_token") && kept.contains_key("output_cost_per_token") {
            out.insert(key.clone(), Value::Object(kept));
        }
    }
    out
}

fn last_segment(key: &str) -> &str {
    key.rsplit_once('/').map_or(key, |(_, s)| s)
}

/// `.` and `@` read as `-` (`keys.rs: normalized_pricing_key`).
fn normalized(key: &str) -> String {
    key.replace(['.', '@'], "-")
}

/// Drop a `-YYYY-MM-DD` or `-YYYYMMDD` suffix (`keys.rs`).
pub fn without_date_suffix(model: &str) -> &str {
    let b = model.as_bytes();
    let digits = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
    if b.len() > 11 {
        let s = &b[b.len() - 11..];
        if s[0] == b'-'
            && digits(&s[1..5])
            && s[5] == b'-'
            && digits(&s[6..8])
            && s[8] == b'-'
            && digits(&s[9..])
        {
            return &model[..model.len() - 11];
        }
    }
    if b.len() > 9 {
        let s = &b[b.len() - 9..];
        if s[0] == b'-' && digits(&s[1..]) {
            return &model[..model.len() - 9];
        }
    }
    model
}

/// `row.rs: whole_request_threshold`, for the Claude families: LiteLLM's
/// `*_above_200k_tokens` rates bill the whole request for these keys.
fn whole_request_key(key: &str) -> bool {
    const FAMILIES: [&str; 4] = [
        "claude",
        "anthropic-claude",
        "anthropic--claude",
        "databricks-claude",
    ];
    let seg = last_segment(key);
    std::iter::once(seg)
        .chain(seg.match_indices(['.', '@']).map(|(i, _)| &seg[i + 1..]))
        .any(|part| {
            FAMILIES.iter().any(|f| {
                part.len() > f.len()
                    && part.as_bytes()[..f.len()].eq_ignore_ascii_case(f.as_bytes())
                    && matches!(part.as_bytes()[f.len()], b'-' | b'.' | b'@')
            })
        })
}

/// `keys.rs: matches_model_suffix`.
fn matches_model_suffix(part: &str, base: &str) -> bool {
    let Some(i) = part.rfind(base) else {
        return false;
    };
    part[..i]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric())
        && part
            .as_bytes()
            .get(i + base.len())
            .is_none_or(|&c| c == b'-')
}

/// `fast-multiplier-overrides.json`, Claude part (`normalized_prefix`).
fn fast_override(model: &str) -> Option<f64> {
    const PREFIXES: [(&str, f64); 3] = [
        ("claude-opus-4-6", 6.0),
        ("claude-opus-4-7", 6.0),
        ("claude-opus-4-8", 2.0),
    ];
    model
        .split(['/', ':'])
        .flat_map(|part| {
            std::iter::once(part).chain(part.match_indices('.').map(|(i, _)| &part[i + 1..]))
        })
        .find_map(|part| {
            let n = normalized(part);
            PREFIXES
                .iter()
                .find_map(|(base, m)| matches_model_suffix(&n, base).then_some(*m))
        })
}

/// Cache defaults by key (`data.rs: CACHE_DEFAULTS_BY_SEGMENT_PREFIX`, Claude
/// part), else Anthropic's.
fn cache_defaults(model: &str) -> CacheDefaults {
    const FABLE_MYTHOS_5: CacheDefaults = CacheDefaults {
        read_x: 0.025,
        ..SURCHARGED
    };
    const V5_5: CacheDefaults = CacheDefaults {
        read_x: 0.05,
        ..SURCHARGED
    };
    const PREFIXES: [(&str, CacheDefaults); 7] = [
        ("claude-fable-5-1", FABLE_MYTHOS_5),
        ("claude-fable-5-2", FABLE_MYTHOS_5),
        ("claude-mythos-5-1", FABLE_MYTHOS_5),
        ("claude-mythos-5-2", FABLE_MYTHOS_5),
        ("claude-opus-5-5", V5_5),
        ("claude-sonnet-5-5", V5_5),
        ("claude-", SURCHARGED),
    ];
    // Every Claude default has the same write multiplier, so the longest
    // matching prefix wins, as in ccusage's `min_by`.
    model
        .split('/')
        .flat_map(|part| {
            std::iter::once(part).chain(part.match_indices('.').map(|(i, _)| &part[i + 1..]))
        })
        .filter_map(|suffix| {
            let n = normalized(suffix);
            PREFIXES
                .iter()
                .find(|(p, _)| {
                    n.as_bytes()
                        .get(..p.len())
                        .is_some_and(|h| h.eq_ignore_ascii_case(p.as_bytes()))
                })
                .map(|(p, d)| (p.len(), *d))
        })
        .max_by_key(|(len, _)| *len)
        .map_or(SURCHARGED, |(_, d)| d)
}

fn schedule_for(id: &str) -> Option<&'static Schedule> {
    match normalized(id).as_str() {
        "claude-opus-4-6" => Some(&OPUS_4_6_BETA),
        "claude-sonnet-4-6" => Some(&SONNET_4_6_BETA),
        _ => None,
    }
}

/// `data.rs: ANTHROPIC_LONG_CONTEXT`: (id, list input, list output, tier, schedule).
type Curated = (
    &'static str,
    f64,
    f64,
    Option<(u64, Tier)>,
    Option<&'static Schedule>,
);

const SONNET_4_TIER: Option<(u64, Tier)> =
    Some((200_000, Tier::all([6e-6, 22.5e-6, 7.5e-6, 12e-6, 0.6e-6])));

const CURATED: [Curated; 8] = [
    ("claude-sonnet-4", 3e-6, 15e-6, SONNET_4_TIER, None),
    ("claude-sonnet-4-5", 3e-6, 15e-6, SONNET_4_TIER, None),
    (
        "claude-haiku-5-5",
        0.1e-6,
        0.5e-6,
        Some((
            100_000,
            Tier::all([0.5e-6, 2.5e-6, 0.625e-6, 1e-6, 0.05e-6]),
        )),
        None,
    ),
    (
        "claude-sonnet-4-6",
        3e-6,
        15e-6,
        None,
        Some(&SONNET_4_6_BETA),
    ),
    (
        "claude-4-6-sonnet",
        3e-6,
        15e-6,
        None,
        Some(&SONNET_4_6_BETA),
    ),
    ("claude-opus-4-6", 5e-6, 25e-6, None, Some(&OPUS_4_6_BETA)),
    ("claude-opus-4-7", 5e-6, 25e-6, None, None),
    ("claude-opus-4-8", 5e-6, 25e-6, None, None),
];

/// `pricing.rs: curated_long_context`: the curated id a key spells, if any.
fn curated(key: &str) -> Option<&'static Curated> {
    let seg = last_segment(key);
    let model = &seg[seg.find("claude-")?..];
    let model = model.split_once(':').map_or(model, |(m, _)| m);
    let model = model
        .rsplit_once("-v")
        .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .map_or(model, |(m, _)| m);
    let model = normalized(model);
    let model = model.strip_suffix("-thinking").unwrap_or(&model);
    let model = without_date_suffix(model);
    CURATED.iter().find(|c| c.0 == model)
}

/// `builtin_pricing.rs: BUILTIN_PRICING`, Claude part: (model, input, output,
/// 5m write, read). Added when LiteLLM has no such row; otherwise they only
/// fill a missing cache rate.
const BUILTIN: [(&str, f64, f64, f64, f64); 13] = [
    ("claude-opus-4-5", 5e-6, 25e-6, 6.25e-6, 0.5e-6),
    ("claude-opus-4-6", 5e-6, 25e-6, 6.25e-6, 0.5e-6),
    ("claude-opus-4-7", 5e-6, 25e-6, 6.25e-6, 0.5e-6),
    ("claude-opus-4-8", 5e-6, 25e-6, 6.25e-6, 0.5e-6),
    ("claude-haiku-4-5", 1e-6, 5e-6, 1.25e-6, 0.1e-6),
    ("claude-opus-4", 15e-6, 75e-6, 18.75e-6, 1.5e-6),
    ("claude-sonnet-4-6", 3e-6, 15e-6, 3.75e-6, 0.3e-6),
    ("claude-sonnet-4", 3e-6, 15e-6, 3.75e-6, 0.3e-6),
    ("claude-3-5-haiku", 0.8e-6, 4e-6, 1e-6, 0.08e-6),
    ("claude-3-5-haiku-20241022", 0.8e-6, 4e-6, 1e-6, 0.08e-6),
    ("claude-3-opus", 15e-6, 75e-6, 18.75e-6, 1.5e-6),
    ("claude-3-sonnet", 3e-6, 15e-6, 3.75e-6, 0.3e-6),
    ("claude-3-haiku", 0.25e-6, 1.25e-6, 0.3e-6, 0.03e-6),
];

fn row_from_litellm(key: &str, raw: &RawRow) -> Option<Row> {
    let input = raw.input_cost_per_token?;
    let output = raw.output_cost_per_token?;
    let tier = Tier {
        input: raw.input_cost_per_token_above_200k_tokens,
        output: raw.output_cost_per_token_above_200k_tokens,
        write_5m: raw.cache_creation_input_token_cost_above_200k_tokens,
        write_1h: raw.cache_creation_input_token_cost_above_1hr_above_200k_tokens,
        read: raw.cache_read_input_token_cost_above_200k_tokens,
    };
    let mode = if whole_request_key(key) {
        LongMode::WholeRequest
    } else {
        LongMode::Marginal
    };
    let provider = raw.litellm_provider.as_deref();
    // Only a direct (`anthropic`) row gets a schedule by name.
    let schedule = (provider == Some("anthropic"))
        .then(|| schedule_for(key.strip_prefix("anthropic/").unwrap_or(key)))
        .flatten();
    Some(Row {
        input,
        output,
        write_5m: raw.cache_creation_input_token_cost,
        write_1h: raw.cache_creation_input_token_cost_above_1hr,
        read: raw.cache_read_input_token_cost,
        long: tier.any().then_some((mode, DEFAULT_THRESHOLD, tier)),
        fast: raw
            .provider_specific_entry
            .as_ref()
            .and_then(|e| e.fast)
            .or_else(|| fast_override(key))
            .unwrap_or(1.0),
        defaults: cache_defaults(key),
        schedule,
    })
}

impl Row {
    fn price(&self) -> ModelPrice {
        let d = self.defaults;
        if let Some(s) = self.schedule {
            // `rates.rs: Pricing::at`: the scheduled base, the row's 1h rate.
            return ModelPrice {
                base: Rates {
                    input: s.input,
                    output: s.output,
                    write_5m: s.input * 1.25,
                    write_1h: self.write_1h.unwrap_or(s.input * d.write_1h_x),
                    read: s.input * 0.1,
                },
                fast_multiplier: self.fast,
                long: LongContext::Schedule(s),
                defaults: d,
            };
        }
        ModelPrice {
            base: Rates {
                input: self.input,
                output: self.output,
                write_5m: self.write_5m.unwrap_or(self.input * d.write_x),
                write_1h: self.write_1h.unwrap_or(self.input * d.write_1h_x),
                read: self.read.unwrap_or(self.input * d.read_x),
            },
            fast_multiplier: self.fast,
            long: match self.long {
                None => LongContext::None,
                Some((LongMode::WholeRequest, threshold, tier)) => {
                    LongContext::WholeRequest { threshold, tier }
                }
                Some((LongMode::Marginal, threshold, tier)) => {
                    LongContext::Marginal { threshold, tier }
                }
            },
            defaults: d,
        }
    }
}

/// Resolved prices by model id.
#[derive(Debug, Clone, Default)]
pub struct PriceTable {
    rows: HashMap<String, ModelPrice>,
    lower: HashMap<String, String>,
}

impl PriceTable {
    /// Build from LiteLLM rows (`{key: {field: value}}`), then ccusage's layers.
    pub fn from_rows(rows: &Map<String, Value>) -> PriceTable {
        let mut built: Vec<(String, Row)> = rows
            .iter()
            .filter_map(|(k, v)| {
                let raw = RawRow::deserialize(v).ok()?;
                Some((k.clone(), row_from_litellm(k, &raw)?))
            })
            .collect();
        for (model, input, output, w5, read) in BUILTIN {
            match built.iter_mut().find(|(k, _)| k == model) {
                Some((_, row)) => {
                    row.read = row.read.or(Some(read));
                    row.write_5m = row.write_5m.or(Some(w5));
                }
                None => built.push((
                    model.to_string(),
                    Row {
                        input,
                        output,
                        write_5m: Some(w5),
                        write_1h: None,
                        read: Some(read),
                        long: None,
                        fast: fast_override(model).unwrap_or(1.0),
                        defaults: SURCHARGED,
                        schedule: schedule_for(model),
                    },
                )),
            }
        }
        for (key, row) in &mut built {
            let Some(&(_, input, output, tier, schedule)) = curated(key) else {
                continue;
            };
            if (row.input - input).abs() < f64::EPSILON
                && (row.output - output).abs() < f64::EPSILON
            {
                row.long = tier.map(|(t, tier)| (LongMode::WholeRequest, t, tier));
                if schedule.is_some() {
                    row.schedule = schedule;
                }
            }
        }
        // ccusage then fills missing tiers from its models.dev snapshot, which
        // lists none for Claude models: nothing to do here.
        let mut table = PriceTable::default();
        for (key, row) in built {
            table.lower.entry(key.to_lowercase()).or_insert(key.clone());
            table.rows.insert(key, row.price());
        }
        table
    }

    /// The table built from the embedded snapshot.
    pub fn embedded() -> PriceTable {
        PriceTable::from_rows(&embedded_rows())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn exact(&self, name: &str, fold: bool) -> Option<ModelPrice> {
        if fold {
            let key = self.lower.get(&name.to_lowercase())?;
            self.rows.get(key).copied()
        } else {
            self.rows.get(name).copied()
        }
    }

    /// Price of a model name, see the module docs for the fallbacks.
    pub fn lookup(&self, model: &str) -> Option<ModelPrice> {
        let bare = last_segment(model);
        for fold in [false, true] {
            for name in [model, bare, without_date_suffix(bare)] {
                if let Some(p) = self.exact(name, fold) {
                    return Some(p);
                }
            }
        }
        None
    }
}

const EMBEDDED: &str = include_str!("../data/litellm-claude.json");

fn embedded_rows() -> Map<String, Value> {
    serde_json::from_str::<Value>(EMBEDDED)
        .ok()
        .and_then(|v| v.get("rows").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Refresh

pub const LITELLM_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const REFRESH_MS: i64 = 24 * 3_600_000;

pub fn cache_path() -> PathBuf {
    crate::config::config_dir().join("prices.json")
}

/// Refresh allowed: not `CC_TELEMETRY_OFFLINE=1`, and `features.price_refresh`
/// not false.
pub fn refresh_enabled() -> bool {
    let offline = std::env::var("CC_TELEMETRY_OFFLINE")
        .is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    if offline {
        return false;
    }
    crate::config::load().map_or(true, |c| c.feature_on("price_refresh", true))
}

fn ms_of(v: Option<&Value>) -> Option<i64> {
    crate::parse::parse_timestamp(v?.as_str()?)
}

/// Rows to price with: the cached copy when it was checked in the last 24
/// hours, else a fresh one from `fetch` (saved to `path`), else the last good
/// copy. None when there is no usable copy at all.
pub fn refreshed_rows(
    path: &Path,
    now_ms: i64,
    fetch: impl FnOnce() -> Option<String>,
) -> Option<Map<String, Value>> {
    let cached: Option<Map<String, Value>> = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned());
    let rows_of = |c: &Map<String, Value>| {
        c.get("rows")
            .and_then(Value::as_object)
            .filter(|r| !r.is_empty())
            .cloned()
    };
    if let Some(c) = &cached {
        let checked = ms_of(c.get("checked_at"));
        if checked.is_some_and(|t| now_ms >= t && now_ms - t < REFRESH_MS) {
            return rows_of(c);
        }
    }
    let fresh = fetch()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.as_object().map(claude_rows))
        .filter(|rows| !PriceTable::from_rows(rows).is_empty());
    let now = crate::report::iso(now_ms);
    let (doc, rows) = match fresh {
        Some(rows) => {
            let mut doc = Map::new();
            doc.insert("source".into(), LITELLM_URL.into());
            doc.insert("fetched_at".into(), now.clone().into());
            doc.insert("checked_at".into(), now.into());
            doc.insert("rows".into(), Value::Object(rows.clone()));
            (doc, Some(rows))
        }
        None => {
            // Keep the last good copy; wait another 24 hours before retrying.
            let mut doc = cached.clone().unwrap_or_default();
            doc.insert("checked_at".into(), now.into());
            let rows = cached.as_ref().and_then(rows_of);
            (doc, rows)
        }
    };
    let _ = write_atomic(path, &Value::Object(doc));
    rows
}

fn write_atomic(path: &Path, doc: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(doc)?)?;
    std::fs::rename(&tmp, path)
}

fn fetch_litellm() -> Option<String> {
    let resp = crate::http::request_public("GET", LITELLM_URL, &[], None).ok()?;
    resp.ok().then_some(resp.body)
}

fn load_table() -> PriceTable {
    // Unit tests never touch the network or the real cache; the integration
    // tests set CC_TELEMETRY_OFFLINE.
    if !cfg!(test) && refresh_enabled() {
        let now = chrono::Utc::now().timestamp_millis();
        if let Some(rows) = refreshed_rows(&cache_path(), now, fetch_litellm) {
            let t = PriceTable::from_rows(&rows);
            if !t.is_empty() {
                return t;
            }
        }
    }
    PriceTable::embedded()
}

/// The table used for pricing, loaded (and refreshed) on first use.
pub fn table() -> &'static PriceTable {
    static TABLE: OnceLock<PriceTable> = OnceLock::new();
    TABLE.get_or_init(load_table)
}

/// Price of a model name in [`table`].
pub fn lookup(model: &str) -> Option<ModelPrice> {
    table().lookup(model)
}

// ---------------------------------------------------------------------------
// Cost

fn whole(u: &Usage, p: &Rates) -> f64 {
    let (w5, w1) = u.writes();
    u.input as f64 * p.input
        + u.output as f64 * p.output
        + w5 as f64 * p.write_5m
        + w1 as f64 * p.write_1h
        + u.cache_read as f64 * p.read
}

/// `cost.rs: tiered_cost`.
fn tiered(n: u64, base: f64, above: Option<f64>, threshold: u64) -> f64 {
    if n == 0 {
        return 0.0;
    }
    match above {
        Some(a) if n > threshold => threshold as f64 * base + (n - threshold) as f64 * a,
        _ => n as f64 * base,
    }
}

/// `LongContextRates::cache_rate`: an explicit tier rate, else the tier's
/// input times the multiplier, at least the base rate.
fn cache_rate(t: &Tier, explicit: Option<f64>, x: f64, base: f64) -> Option<f64> {
    explicit.or_else(|| t.input.map(|i| (i * x).max(base)))
}

/// `Pricing::whole_request_rates`, then the base for what is still missing.
fn tier_rates(t: &Tier, b: &Rates, d: &CacheDefaults) -> Rates {
    Rates {
        input: t.input.unwrap_or(b.input),
        output: t.output.unwrap_or(b.output),
        write_5m: cache_rate(t, t.write_5m, d.write_x, b.write_5m).unwrap_or(b.write_5m),
        write_1h: cache_rate(t, t.write_1h, d.write_1h_x, b.write_1h).unwrap_or(b.write_1h),
        read: cache_rate(t, t.read, d.read_x, b.read).unwrap_or(b.read),
    }
}

fn marginal(u: &Usage, b: &Rates, t: &Tier, d: &CacheDefaults, threshold: u64) -> f64 {
    let (w5, w1) = u.writes();
    let above_1h = cache_rate(t, t.write_1h, d.write_1h_x, b.write_1h);
    tiered(u.input, b.input, t.input, threshold)
        + tiered(u.output, b.output, t.output, threshold)
        + tiered(w5, b.write_5m, t.write_5m, threshold)
        + tiered(w1, b.write_1h, above_1h, threshold)
        + tiered(u.cache_read, b.read, t.read, threshold)
}

/// Cost in USD of one response, without a recorded `costUSD`.
pub fn cost(u: &Usage, price: &ModelPrice, ts_ms: i64) -> f64 {
    let fast = u.speed == Speed::Fast;
    let (w5, w1) = u.writes();
    let context = u
        .input
        .saturating_add(u.cache_read)
        .saturating_add(w5)
        .saturating_add(w1);
    let b = &price.base;
    let d = &price.defaults;
    let raw = match &price.long {
        LongContext::None => whole(u, b),
        LongContext::WholeRequest { threshold, tier } => {
            if context > *threshold {
                whole(u, &tier_rates(tier, b, d))
            } else {
                whole(u, b)
            }
        }
        LongContext::Marginal { threshold, tier } => marginal(u, b, tier, d, *threshold),
        LongContext::Schedule(s) => {
            if ts_ms < SCHEDULE_CUTOFF_MS {
                // Fast requests never paid the long-context premium.
                if !fast && context > DEFAULT_THRESHOLD {
                    whole(u, &s.tier)
                } else {
                    whole(u, b)
                }
            } else {
                // A split at 200k with the same rates above: only the float
                // rounding differs from a flat price, as in ccusage.
                let same = Tier {
                    input: Some(b.input),
                    output: Some(b.output),
                    write_5m: Some(b.write_5m),
                    write_1h: None,
                    read: Some(b.read),
                };
                marginal(u, b, &same, d, DEFAULT_THRESHOLD)
            }
        }
    };
    raw * if fast { price.fast_multiplier } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Split;

    fn usage(input: u64, output: u64, w5: u64, w1: u64, read: u64) -> Usage {
        Usage {
            input,
            output,
            cache_creation_input: w5 + w1,
            cache_read: read,
            split: Some(Split {
                ephemeral_5m_input_tokens: w5,
                ephemeral_1h_input_tokens: w1,
            }),
            speed: Speed::Standard,
        }
    }

    fn table() -> PriceTable {
        PriceTable::embedded()
    }

    /// The rates the collector matched ccusage with before the table was
    /// generated (spec section 4.4), including the 1-ULP cache read of the 4.6 models.
    #[test]
    fn the_models_in_use_keep_their_rates() {
        let t = table();
        let cases: [(&str, Rates, f64); 11] = [
            ("claude-fable-5-2", r(8e-6, 4e-5, 1e-5, 1.6e-5, 2e-7), 2.0),
            ("claude-haiku-5-5", r(1e-7, 5e-7, 1.25e-7, 2e-7, 1e-8), 1.0),
            (
                "claude-opus-4-6",
                r(5e-6, 2.5e-5, 6.25e-6, 1e-5, 5.000000000000001e-7),
                6.0,
            ),
            ("claude-opus-4-7", r(5e-6, 2.5e-5, 6.25e-6, 1e-5, 5e-7), 6.0),
            ("claude-opus-4-8", r(5e-6, 2.5e-5, 6.25e-6, 1e-5, 5e-7), 2.0),
            ("claude-opus-5", r(5e-6, 2.5e-5, 6.25e-6, 1e-5, 5e-7), 2.0),
            ("claude-opus-5-5", r(4e-6, 2e-5, 5e-6, 8e-6, 2e-7), 2.0),
            (
                "claude-sonnet-4-5",
                r(3e-6, 1.5e-5, 3.75e-6, 6e-6, 3e-7),
                1.0,
            ),
            (
                "claude-sonnet-4-6",
                r(3e-6, 1.5e-5, 3.75e-6, 6e-6, 3.0000000000000004e-7),
                1.0,
            ),
            ("claude-sonnet-5-5", r(2e-6, 1e-5, 2.5e-6, 4e-6, 1e-7), 1.0),
            ("claude-haiku-4-5", r(1e-6, 5e-6, 1.25e-6, 2e-6, 1e-7), 1.0),
        ];
        for (model, rates, fast) in cases {
            let p = t.lookup(model).unwrap_or_else(|| panic!("{model}"));
            assert_eq!(p.base, rates, "{model}");
            assert_eq!(p.fast_multiplier, fast, "{model}");
        }
        let long = |m: &str| t.lookup(m).unwrap().long;
        assert!(matches!(
            long("claude-haiku-5-5"),
            LongContext::WholeRequest {
                threshold: 100_000,
                ..
            }
        ));
        assert!(matches!(
            long("claude-sonnet-4-5-20250929"),
            LongContext::WholeRequest {
                threshold: 200_000,
                ..
            }
        ));
        assert!(matches!(
            long("claude-opus-4-6-20260205"),
            LongContext::Schedule(_)
        ));
        assert_eq!(long("claude-opus-4-7"), LongContext::None);
        assert_eq!(long("claude-opus-5"), LongContext::None);
    }

    #[test]
    fn every_claude_row_and_the_builtin_ones() {
        let t = table();
        assert!(t.len() >= 30, "{}", t.len());
        // LiteLLM rows not in use today.
        let m = t.lookup("claude-mythos-5-2").unwrap();
        assert_eq!(m.base.read, 2e-7);
        assert_eq!(m.fast_multiplier, 2.0);
        assert!(t.lookup("claude-opus-4-5-20251101").is_some());
        // Rows LiteLLM dropped come from ccusage's built-in list; the 1h write
        // rate is the default 2x input.
        let o = t.lookup("claude-3-opus").unwrap();
        assert_eq!(o.base, r(15e-6, 75e-6, 18.75e-6, 30e-6, 1.5e-6));
        // claude-sonnet-4 gets the curated 200k tier.
        assert!(matches!(
            t.lookup("claude-sonnet-4").unwrap().long,
            LongContext::WholeRequest { .. }
        ));
    }

    #[test]
    fn name_fallbacks() {
        let t = table();
        let opus = t.lookup("claude-opus-5").unwrap();
        assert_eq!(t.lookup("anthropic/claude-opus-5"), Some(opus));
        assert_eq!(t.lookup("Claude-Opus-5"), Some(opus));
        assert_eq!(t.lookup("claude-opus-5-20270101"), Some(opus));
        assert_eq!(t.lookup("ANTHROPIC/claude-opus-5-20270101"), Some(opus));
        assert!(t.lookup("claude-made-up-9").is_none());
        assert!(t.lookup("<synthetic>").is_none());
    }

    #[test]
    fn flat_price() {
        let p = table().lookup("claude-opus-5").unwrap();
        let c = cost(
            &usage(1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000),
            &p,
            0,
        );
        assert!((c - (5.0 + 25.0 + 6.25 + 10.0 + 0.5)).abs() < 1e-9);
    }

    #[test]
    fn fast_multiplier() {
        let p = table().lookup("claude-opus-5-5").unwrap();
        let mut u = usage(1_000_000, 0, 0, 0, 0);
        assert!((cost(&u, &p, 0) - 4.0).abs() < 1e-12);
        u.speed = Speed::Fast;
        assert!((cost(&u, &p, 0) - 8.0).abs() < 1e-12);
    }

    #[test]
    fn whole_request_tier_is_strictly_above() {
        let p = table().lookup("claude-haiku-5-5").unwrap();
        let at = cost(&usage(100_000, 1_000, 0, 0, 0), &p, 0);
        assert!((at - (100_000.0 * 1e-7 + 1_000.0 * 5e-7)).abs() < 1e-15);
        let above = cost(&usage(60_000, 1_000, 0, 0, 40_001), &p, 0);
        assert!((above - (60_000.0 * 5e-7 + 1_000.0 * 2.5e-6 + 40_001.0 * 5e-8)).abs() < 1e-15);
    }

    #[test]
    fn schedule_for_4_6() {
        let p = table().lookup("claude-opus-4-6").unwrap();
        let big = usage(250_000, 0, 0, 0, 0);
        let before = cost(&big, &p, SCHEDULE_CUTOFF_MS - 1);
        assert!((before - 2.5).abs() < 1e-12);
        let after = cost(&big, &p, SCHEDULE_CUTOFF_MS);
        assert!((after - 1.25).abs() < 1e-12);
        let mut fast = big;
        fast.speed = Speed::Fast;
        assert!((cost(&fast, &p, SCHEDULE_CUTOFF_MS - 1) - 1.25 * 6.0).abs() < 1e-9);
        // The split at 200k keeps ccusage's rounding.
        let u = usage(300_000, 0, 0, 0, 0);
        assert_eq!(cost(&u, &p, SCHEDULE_CUTOFF_MS), 1.5);
    }

    #[test]
    fn litellm_tier_fields_bill_the_whole_request() {
        let mut rows = Map::new();
        rows.insert(
            "claude-new-1".into(),
            serde_json::json!({
                "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                "cache_read_input_token_cost": 1e-7,
                "input_cost_per_token_above_200k_tokens": 2e-6,
                "litellm_provider": "anthropic"
            }),
        );
        let t = PriceTable::from_rows(&rows);
        let p = t.lookup("claude-new-1").unwrap();
        assert_eq!(p.base, r(1e-6, 2e-6, 1e-6 * 1.25, 2e-6, 1e-7));
        // Above 200k: input at the tier, cache read from the tier input (x0.1).
        let c = cost(&usage(150_000, 10, 0, 0, 60_000), &p, 0);
        let want = 150_000.0 * 2e-6 + 10.0 * 2e-6 + 60_000.0 * (2e-6 * 0.1f64).max(1e-7);
        assert_eq!(c, want);
    }

    #[test]
    fn filter_keeps_claude_rows_and_read_fields() {
        let all = serde_json::json!({
            "claude-x": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                         "mode": "chat", "provider_specific_entry": {"fast": 2, "us": 1.1}},
            "anthropic-only": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                               "litellm_provider": "anthropic"},
            "claude-no-price": {"litellm_provider": "anthropic"},
            "gpt-5": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6}
        });
        let rows = claude_rows(all.as_object().unwrap());
        let keys: Vec<_> = rows.keys().map(String::as_str).collect();
        assert_eq!(keys, ["claude-x", "anthropic-only"]);
        assert_eq!(
            rows["claude-x"],
            serde_json::json!({"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                               "provider_specific_entry": {"fast": 2}})
        );
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "cc-telemetry-pricing-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const LITELLM: &str = r#"{"claude-opus-5":{"input_cost_per_token":1e-6,"output_cost_per_token":2e-6,"litellm_provider":"anthropic"},"gpt-5":{"input_cost_per_token":1,"output_cost_per_token":1}}"#;

    #[test]
    fn refresh_at_most_once_a_day() {
        let dir = temp_dir("refresh");
        let path = dir.join("prices.json");
        let day = 86_400_000;
        let mut calls = 0;
        let rows = refreshed_rows(&path, 10 * day, || {
            calls += 1;
            Some(LITELLM.to_string())
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(rows.keys().collect::<Vec<_>>(), ["claude-opus-5"]);
        let p = PriceTable::from_rows(&rows)
            .lookup("claude-opus-5")
            .unwrap();
        assert_eq!(p.base.input, 1e-6);
        // Within 24 hours the cache answers.
        let again = refreshed_rows(&path, 11 * day - 1, || panic!("fetched twice")).unwrap();
        assert_eq!(again, rows);
        // A day later a failed fetch keeps the last good copy, and waits a day.
        let failed = refreshed_rows(&path, 11 * day, || None).unwrap();
        assert_eq!(failed, rows);
        let cached = refreshed_rows(&path, 11 * day + 1, || panic!("retried at once"));
        assert_eq!(cached, Some(rows));
        // Garbage is a failure too.
        let bad = refreshed_rows(&path, 13 * day, || Some("<html>".into()));
        assert!(bad.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_copy_means_embedded() {
        let dir = temp_dir("none");
        let path = dir.join("prices.json");
        assert_eq!(refreshed_rows(&path, 0, || None), None);
        // The failed attempt is remembered, without rows.
        assert_eq!(refreshed_rows(&path, 1, || panic!("retried")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
