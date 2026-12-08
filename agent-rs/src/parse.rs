//! One JSONL line of a Claude Code transcript -> usage entries.
//!
//! The rules follow ccusage 20.1.2 (`rust/adapters/claude/src/daily/read.rs`,
//! `daily/record.rs`, `usage_wire.rs`, `advisor.rs`), so the totals match what
//! the Python agent gets from ccusage. Where ccusage is strict (an explicit
//! `null`, a timestamp with 6 fractional digits, an unknown `speed`) the line is
//! skipped here too.

use serde::de::{Deserialize, DeserializeSeed, Deserializer};
use serde::Deserialize as DeriveDeserialize;
use serde_json::Value;
use std::sync::Arc;

/// A field that can be absent, explicitly `null`, or set. ccusage skips a
/// record whose guarded fields are explicitly `null`.
#[derive(Debug, Default, Clone, PartialEq)]
pub enum Tri<T> {
    #[default]
    Absent,
    Null,
    Val(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Tri<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(d)? {
            None => Tri::Null,
            Some(v) => Tri::Val(v),
        })
    }
}

impl<T> Tri<T> {
    fn is_null(&self) -> bool {
        matches!(self, Tri::Null)
    }
    fn val(self) -> Option<T> {
        match self {
            Tri::Val(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, DeriveDeserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    /// Not in the record. Ordered below the others: dedup prefers the richer copy.
    #[default]
    #[serde(skip)]
    Absent,
    Standard,
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, DeriveDeserialize)]
pub struct Split {
    #[serde(default)]
    pub ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    pub ephemeral_1h_input_tokens: u64,
}

#[derive(Debug, DeriveDeserialize)]
struct RawUsage {
    input_tokens: u64,
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: Tri<u64>,
    #[serde(default)]
    cache_read_input_tokens: Tri<u64>,
    #[serde(default)]
    speed: Tri<Speed>,
    #[serde(default)]
    cache_creation: Option<Split>,
    #[serde(default)]
    iterations: Option<Value>,
}

#[derive(Debug, DeriveDeserialize)]
struct RawMessage {
    usage: RawUsage,
    #[serde(default)]
    model: Tri<String>,
    #[serde(default)]
    id: Tri<String>,
}

#[derive(Debug, DeriveDeserialize)]
struct RawRecord {
    timestamp: String,
    message: RawMessage,
    #[serde(default)]
    version: Tri<String>,
    #[serde(default, rename = "sessionId")]
    session_id: Tri<String>,
    #[serde(default, rename = "requestId")]
    request_id: Tri<String>,
    #[serde(default, rename = "costUSD")]
    cost_usd: Tri<f64>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default, rename = "isApiErrorMessage")]
    is_api_error: Tri<bool>,
}

/// Subagent progress lines carry the usage one level down, under `data.message`.
#[derive(Debug, DeriveDeserialize)]
struct ProgressEntry {
    #[serde(default, rename = "sessionId")]
    session_id: Tri<String>,
    data: ProgressData,
}

#[derive(Debug, DeriveDeserialize)]
struct ProgressData {
    message: ProgressMessage,
}

#[derive(Debug, DeriveDeserialize)]
struct ProgressMessage {
    timestamp: String,
    message: RawMessage,
    #[serde(default, rename = "requestId")]
    request_id: Tri<String>,
    #[serde(default, rename = "costUSD")]
    cost_usd: Tri<f64>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default, rename = "isApiErrorMessage")]
    is_api_error: Tri<bool>,
}

/// Token counts of one API response.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    /// `cache_creation_input_tokens` as written.
    pub cache_creation_input: u64,
    pub cache_read: u64,
    /// 5-minute / 1-hour cache write split, when the record has one.
    pub split: Option<Split>,
    pub speed: Speed,
}

impl Usage {
    /// Cache writes: the split wins over `cache_creation_input_tokens`.
    pub fn cache_creation(&self) -> u64 {
        match self.split {
            Some(s) => s
                .ephemeral_5m_input_tokens
                .saturating_add(s.ephemeral_1h_input_tokens),
            None => self.cache_creation_input,
        }
    }

    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_creation() + self.cache_read
    }

    /// (5-minute writes, 1-hour writes) for pricing.
    pub fn writes(&self) -> (u64, u64) {
        match self.split {
            Some(s) => (s.ephemeral_5m_input_tokens, s.ephemeral_1h_input_tokens),
            None => (self.cache_creation_input, 0),
        }
    }
}

/// One deduplicable usage entry (a response, or an advisor call inside one).
#[derive(Debug, Clone)]
pub struct Entry {
    /// Epoch milliseconds.
    pub ts: i64,
    pub msg: Option<Arc<str>>,
    pub req: Option<Arc<str>>,
    /// Response key (the `uuid` of the response's first content block), only
    /// for lines with a `message.id` and no `requestId`. Set by the file
    /// reader through `dedupe::ResponseChains`.
    pub resp: Option<Arc<str>>,
    /// `sessionId`, else the session derived from the file path.
    pub session: Arc<str>,
    pub sidechain: bool,
    pub usage: Usage,
    /// `message.model` as written (`<synthetic>` included).
    pub model: Option<Arc<str>>,
    pub cost_usd: Option<f64>,
    /// Index of the file this entry came from.
    pub file: u32,
}

impl Entry {
    /// Model name shown in reports: none for `<synthetic>`, `-fast` for fast mode.
    pub fn display_model(&self) -> Option<String> {
        let m = self.model.as_deref()?;
        if m == "<synthetic>" {
            return None;
        }
        Some(if self.usage.speed == Speed::Fast {
            format!("{m}-fast")
        } else {
            m.to_string()
        })
    }
}

const USAGE_MARKER: &[u8] = b"\"usage\":{";

/// Cheap test before the JSON parse: only lines with a usage object can count.
pub fn may_have_usage(line: &[u8]) -> bool {
    memchr::memmem::find(line, USAGE_MARKER).is_some()
}

struct Common {
    timestamp: String,
    message: RawMessage,
    version: Tri<String>,
    session_id: Tri<String>,
    request_id: Tri<String>,
    cost_usd: Tri<f64>,
    is_sidechain: Option<bool>,
    is_api_error: Tri<bool>,
}

fn decode(line: &[u8]) -> Option<Common> {
    if let Ok(r) = serde_json::from_slice::<RawRecord>(line) {
        return Some(Common {
            timestamp: r.timestamp,
            message: r.message,
            version: r.version,
            session_id: r.session_id,
            request_id: r.request_id,
            cost_usd: r.cost_usd,
            is_sidechain: r.is_sidechain,
            is_api_error: r.is_api_error,
        });
    }
    let p = serde_json::from_slice::<ProgressEntry>(line).ok()?;
    let m = p.data.message;
    Some(Common {
        timestamp: m.timestamp,
        message: m.message,
        version: Tri::Absent,
        session_id: p.session_id,
        request_id: m.request_id,
        cost_usd: m.cost_usd,
        is_sidechain: m.is_sidechain,
        is_api_error: m.is_api_error,
    })
}

fn valid_version(v: &str) -> bool {
    // `\d+\.\d+\.\d` at the start.
    let b = v.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > s
    };
    if !digits(&mut i) || b.get(i) != Some(&b'.') {
        return false;
    }
    i += 1;
    if !digits(&mut i) || b.get(i) != Some(&b'.') {
        return false;
    }
    b.get(i + 1).is_some_and(u8::is_ascii_digit)
}

/// Usage of a `RawUsage`, or None when a guarded field is `null`.
fn usage_of(u: &RawUsage) -> Option<(Usage, bool)> {
    if u.cache_creation_input_tokens.is_null()
        || u.cache_read_input_tokens.is_null()
        || u.speed.is_null()
    {
        return None;
    }
    let mut split = u.cache_creation;
    let mut has_advisor = false;
    if let Some(Value::Array(items)) = &u.iterations {
        let mut msgs = 0usize;
        let mut sum = Split::default();
        let mut all_split = true;
        for it in items {
            match it.get("type").and_then(Value::as_str) {
                Some("message") => {
                    msgs += 1;
                    match it
                        .get("cache_creation")
                        .filter(|v| v.is_object())
                        .and_then(|v| Split::deserialize(v).ok())
                    {
                        Some(s) => {
                            sum.ephemeral_5m_input_tokens = sum
                                .ephemeral_5m_input_tokens
                                .saturating_add(s.ephemeral_5m_input_tokens);
                            sum.ephemeral_1h_input_tokens = sum
                                .ephemeral_1h_input_tokens
                                .saturating_add(s.ephemeral_1h_input_tokens);
                        }
                        None => all_split = false,
                    }
                }
                Some("advisor_message") => has_advisor = true,
                _ => {}
            }
        }
        if msgs > 0 && all_split {
            split = Some(sum);
        }
    }
    Some((
        Usage {
            input: u.input_tokens,
            output: u.output_tokens,
            cache_creation_input: u.cache_creation_input_tokens.clone().val().unwrap_or(0),
            cache_read: u.cache_read_input_tokens.clone().val().unwrap_or(0),
            split,
            speed: u.speed.clone().val().unwrap_or_default(),
        },
        has_advisor,
    ))
}

/// What a line is to the reader (`daily/read.rs: admit`). Only the outcome
/// matters for the response chains: a line that is not usage, or is usage that
/// cannot be read, can still link blocks of one response; a `null` in a guarded
/// field or a bad timestamp breaks the chain.
#[derive(Debug)]
pub enum Line {
    /// No `"usage":{` in the line.
    NotUsage,
    /// Usage, but malformed (or token counts beyond u64).
    Malformed,
    /// An explicit `null` in a guarded field, or an invalid timestamp.
    Skipped,
    /// The response itself, then any advisor calls in it.
    Usage(Vec<Entry>),
}

/// Entries of one line: the response itself, then any advisor calls in it.
/// `path_session` is the session derived from the file path.
pub fn parse_line(line: &[u8], path_session: &Arc<str>, file: u32) -> Vec<Entry> {
    match classify(line, path_session, file) {
        Line::Usage(entries) => entries,
        _ => Vec::new(),
    }
}

/// Classify one line and, for a usage line, build its entries.
pub fn classify(line: &[u8], path_session: &Arc<str>, file: u32) -> Line {
    if !may_have_usage(line) {
        return Line::NotUsage;
    }
    let Some(c) = decode(line) else {
        return Line::Malformed;
    };
    let msg = &c.message;
    if msg.model.is_null()
        || msg.id.is_null()
        || c.version.is_null()
        || c.session_id.is_null()
        || c.request_id.is_null()
        || c.cost_usd.is_null()
        || c.is_api_error.is_null()
    {
        return Line::Skipped;
    }
    let Some((usage, has_advisor)) = usage_of(&msg.usage) else {
        return Line::Skipped;
    };
    let Some(ts) = parse_timestamp(&c.timestamp) else {
        return Line::Skipped;
    };
    let empty = |t: &Tri<String>| matches!(t, Tri::Val(s) if s.is_empty());
    if empty(&msg.model) || empty(&msg.id) || empty(&c.session_id) || empty(&c.request_id) {
        return Line::Malformed;
    }
    if let Tri::Val(v) = &c.version {
        if !valid_version(v) {
            return Line::Malformed;
        }
    }
    if usage
        .input
        .checked_add(usage.output)
        .and_then(|s| s.checked_add(usage.cache_creation()))
        .and_then(|s| s.checked_add(usage.cache_read))
        .is_none()
    {
        return Line::Malformed;
    }

    let msg_id: Option<Arc<str>> = msg.id.clone().val().map(Arc::from);
    let req: Option<Arc<str>> = c.request_id.clone().val().map(Arc::from);
    let session: Arc<str> = c
        .session_id
        .clone()
        .val()
        .map(Arc::from)
        .unwrap_or_else(|| path_session.clone());
    let sidechain = c.is_sidechain == Some(true);
    let parent = Entry {
        ts,
        msg: msg_id.clone(),
        req: req.clone(),
        resp: None,
        session: session.clone(),
        sidechain,
        usage,
        model: msg.model.clone().val().map(Arc::from),
        cost_usd: c.cost_usd.clone().val(),
        file,
    };
    let mut out = vec![parent];

    if has_advisor {
        if let Some(Value::Array(items)) = &msg.usage.iterations {
            let mut n = 0usize;
            for it in items {
                if it.get("type").and_then(Value::as_str) != Some("advisor_message") {
                    continue;
                }
                let Some(model) = it
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                else {
                    continue;
                };
                let Ok(raw) = RawUsage::deserialize(it) else {
                    continue;
                };
                let Some((u, _)) = usage_of(&raw) else {
                    continue;
                };
                out.push(Entry {
                    ts,
                    msg: msg_id
                        .as_ref()
                        .map(|m| Arc::from(format!("{m}:advisor:{n}"))),
                    req: req.clone(),
                    resp: None,
                    session: session.clone(),
                    sidechain,
                    usage: u,
                    model: Some(Arc::from(model)),
                    cost_usd: None,
                    file,
                });
                n += 1;
            }
        }
    }
    Line::Usage(out)
}

/// The chain fields of a transcript line, read the way ccusage's full parse
/// does (`daily/record/links.rs`): a string where a string is expected, else
/// absent; a later duplicate key wins. Other members are skipped unread.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Links {
    pub kind: Option<String>,
    pub uuid: Option<String>,
    pub parent: Option<String>,
    pub session: Option<String>,
    /// `message.usage` is present and not `null`.
    pub has_usage: bool,
    /// `message.content` when it is an array.
    pub blocks: Option<Vec<BlockLinks>>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct BlockLinks {
    pub kind: Option<String>,
    pub id: Option<String>,
    pub tool_use_id: Option<String>,
}

impl Links {
    /// `tool_use` ids in `message.content`.
    pub fn tool_uses(&self) -> Vec<&str> {
        self.blocks
            .iter()
            .flatten()
            .filter(|b| b.kind.as_deref() == Some("tool_use"))
            .filter_map(|b| b.id.as_deref())
            .collect()
    }

    /// For a `user` line: the `tool_use_id` of every block, when the content is
    /// a non-empty array of `tool_result` blocks only. None otherwise.
    pub fn answers(&self) -> Option<Vec<&str>> {
        let blocks = self.blocks.as_ref().filter(|b| !b.is_empty())?;
        blocks
            .iter()
            .map(|b| {
                (b.kind.as_deref() == Some("tool_result"))
                    .then_some(b.tool_use_id.as_deref())
                    .flatten()
            })
            .collect()
    }
}

/// Parse a line's chain fields. None when the line is not a JSON object.
pub fn line_links(line: &[u8]) -> Option<Links> {
    let mut de = serde_json::Deserializer::from_slice(line);
    let links = links_de::LinksSeed.deserialize(&mut de).ok()??;
    de.end().ok()?;
    Some(links)
}

mod links_de {
    use super::{BlockLinks, Links};
    use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
    use std::borrow::Cow;
    use std::fmt;
    use std::marker::PhantomData;

    macro_rules! scalars_none {
        ($($name:ident: $t:ty),*) => {
            $(fn $name<E>(self, _: $t) -> Result<Self::Value, E> { Ok(None) })*
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
        };
    }

    fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn drain_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(())
    }

    /// Any value; `Some` only for a string.
    struct AnyStr;

    impl<'de> Visitor<'de> for AnyStr {
        type Value = Option<String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("any JSON value")
        }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }
        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Some(v))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            drain_seq(seq).map(|()| None)
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            drain_map(map).map(|()| None)
        }
        scalars_none!(visit_bool: bool, visit_i64: i64, visit_u64: u64, visit_f64: f64);
    }

    impl<'de> DeserializeSeed<'de> for AnyStr {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(self)
        }
    }

    /// An object read member by member; any other value is `None`.
    trait Members: Default {
        fn member<'de, A: MapAccess<'de>>(
            &mut self,
            key: &str,
            map: &mut A,
        ) -> Result<(), A::Error>;
    }

    struct Object<T>(PhantomData<T>);

    fn object<T>() -> Object<T> {
        Object(PhantomData)
    }

    impl<'de, T: Members> Visitor<'de> for Object<T> {
        type Value = Option<T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("any JSON value")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = T::default();
            while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                out.member(&key, &mut map)?;
            }
            Ok(Some(out))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            drain_seq(seq).map(|()| None)
        }
        scalars_none!(visit_bool: bool, visit_i64: i64, visit_u64: u64, visit_f64: f64, visit_str: &str);
    }

    impl<'de, T: Members> DeserializeSeed<'de> for Object<T> {
        type Value = Option<T>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(self)
        }
    }

    fn skip<'de, A: MapAccess<'de>>(map: &mut A) -> Result<(), A::Error> {
        map.next_value::<IgnoredAny>().map(drop)
    }

    impl Members for BlockLinks {
        fn member<'de, A: MapAccess<'de>>(
            &mut self,
            key: &str,
            map: &mut A,
        ) -> Result<(), A::Error> {
            match key {
                "type" => self.kind = map.next_value_seed(AnyStr)?,
                "id" => self.id = map.next_value_seed(AnyStr)?,
                "tool_use_id" => self.tool_use_id = map.next_value_seed(AnyStr)?,
                _ => skip(map)?,
            }
            Ok(())
        }
    }

    /// `message.content` when it is an array; a non-object element is a
    /// block without fields.
    struct Blocks;

    impl<'de> Visitor<'de> for Blocks {
        type Value = Option<Vec<BlockLinks>>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("any JSON value")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(b) = seq.next_element_seed(object::<BlockLinks>())? {
                out.push(b.unwrap_or_default());
            }
            Ok(Some(out))
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            drain_map(map).map(|()| None)
        }
        scalars_none!(visit_bool: bool, visit_i64: i64, visit_u64: u64, visit_f64: f64, visit_str: &str);
    }

    impl<'de> DeserializeSeed<'de> for Blocks {
        type Value = Option<Vec<BlockLinks>>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(self)
        }
    }

    #[derive(Default)]
    struct Message {
        has_usage: bool,
        blocks: Option<Vec<BlockLinks>>,
    }

    impl Members for Message {
        fn member<'de, A: MapAccess<'de>>(
            &mut self,
            key: &str,
            map: &mut A,
        ) -> Result<(), A::Error> {
            match key {
                "usage" => self.has_usage = map.next_value::<Option<IgnoredAny>>()?.is_some(),
                "content" => self.blocks = map.next_value_seed(Blocks)?,
                _ => skip(map)?,
            }
            Ok(())
        }
    }

    impl Members for Links {
        fn member<'de, A: MapAccess<'de>>(
            &mut self,
            key: &str,
            map: &mut A,
        ) -> Result<(), A::Error> {
            match key {
                "type" => self.kind = map.next_value_seed(AnyStr)?,
                "uuid" => self.uuid = map.next_value_seed(AnyStr)?,
                "parentUuid" => self.parent = map.next_value_seed(AnyStr)?,
                "sessionId" => self.session = map.next_value_seed(AnyStr)?,
                "message" => {
                    let m = map
                        .next_value_seed(object::<Message>())?
                        .unwrap_or_default();
                    self.has_usage = m.has_usage;
                    self.blocks = m.blocks;
                }
                _ => skip(map)?,
            }
            Ok(())
        }
    }

    pub(super) struct LinksSeed;

    impl<'de> DeserializeSeed<'de> for LinksSeed {
        type Value = Option<Links>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(object::<Links>())
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.mmm](Z|±HH:MM)` -> epoch milliseconds. Exactly 3
/// fractional digits or none, like ccusage.
pub fn parse_timestamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if !matches!(b.len(), 20 | 24 | 25 | 29) {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let mut v = 0i64;
        for &c in b.get(r)? {
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + i64::from(c - b'0');
        }
        Some(v)
    };
    let sep = |i: usize, c: u8| b.get(i) == Some(&c);
    if !(sep(4, b'-') && sep(7, b'-') && sep(10, b'T') && sep(13, b':') && sep(16, b':')) {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, min, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let (millis, zone_at) = if sep(19, b'.') {
        (num(20..23)?, 23)
    } else {
        (0, 19)
    };
    let offset_min = match b.get(zone_at)? {
        b'Z' if b.len() == zone_at + 1 => 0,
        c @ (b'+' | b'-') if b.len() == zone_at + 6 && sep(zone_at + 3, b':') => {
            let m = num(zone_at + 1..zone_at + 3)? * 60 + num(zone_at + 4..zone_at + 6)?;
            if *c == b'-' {
                -m
            } else {
                m
            }
        }
        _ => return None,
    };
    let date = chrono::NaiveDate::from_ymd_opt(year as i32, month as u32, day as u32)?;
    let time =
        chrono::NaiveTime::from_hms_milli_opt(hour as u32, min as u32, sec as u32, millis as u32)?;
    let utc = date.and_time(time).and_utc().timestamp_millis();
    Some(utc - offset_min * 60_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Arc<str> {
        Arc::from("path-session")
    }

    const LINE: &str = r#"{"type":"assistant","sessionId":"sess-1","requestId":"req_1","timestamp":"2026-01-02T03:04:05.678Z","version":"2.1.0","message":{"id":"msg_1","model":"claude-opus-5","usage":{"input_tokens":10,"output_tokens":20,"cache_creation_input_tokens":30,"cache_read_input_tokens":40,"speed":"standard","cache_creation":{"ephemeral_5m_input_tokens":5,"ephemeral_1h_input_tokens":25}},"content":[{"type":"text","text":"hi"}]}}"#;

    #[test]
    fn parses_a_response() {
        let e = parse_line(LINE.as_bytes(), &s(), 0);
        assert_eq!(e.len(), 1);
        let e = &e[0];
        assert_eq!(e.ts, parse_timestamp("2026-01-02T03:04:05.678Z").unwrap());
        assert_eq!(e.msg.as_deref(), Some("msg_1"));
        assert_eq!(e.req.as_deref(), Some("req_1"));
        assert_eq!(&*e.session, "sess-1");
        assert_eq!(e.usage.cache_creation(), 30);
        assert_eq!(e.usage.writes(), (5, 25));
        assert_eq!(e.usage.total(), 100);
        assert_eq!(e.display_model().as_deref(), Some("claude-opus-5"));
    }

    #[test]
    fn split_wins_over_the_flat_count() {
        let line = LINE.replace(
            r#""ephemeral_5m_input_tokens":5"#,
            r#""ephemeral_5m_input_tokens":1"#,
        );
        let e = &parse_line(line.as_bytes(), &s(), 0)[0];
        assert_eq!(e.usage.cache_creation(), 26);
    }

    #[test]
    fn explicit_null_or_odd_values_skip_the_line() {
        for (from, to) in [
            (r#""speed":"standard""#, r#""speed":null"#),
            (r#""speed":"standard""#, r#""speed":"priority""#),
            (r#""requestId":"req_1""#, r#""requestId":null"#),
            (r#""requestId":"req_1""#, r#""requestId":"""#),
            (r#""version":"2.1.0""#, r#""version":"two""#),
            (r#""input_tokens":10"#, r#""input_tokens":1.5"#),
            (r#".678Z"#, r#".678123Z"#),
            (r#""usage":{"#, r#""usage": {"#),
        ] {
            let line = LINE.replace(from, to);
            assert!(parse_line(line.as_bytes(), &s(), 0).is_empty(), "{to}");
        }
    }

    #[test]
    fn missing_session_uses_the_path() {
        let line = LINE.replace(r#""sessionId":"sess-1","#, "");
        assert_eq!(
            &*parse_line(line.as_bytes(), &s(), 0)[0].session,
            "path-session"
        );
    }

    #[test]
    fn fast_and_synthetic_models() {
        let fast = LINE.replace(r#""speed":"standard""#, r#""speed":"fast""#);
        let e = &parse_line(fast.as_bytes(), &s(), 0)[0];
        assert_eq!(e.display_model().as_deref(), Some("claude-opus-5-fast"));
        let syn = LINE.replace("claude-opus-5", "<synthetic>");
        assert_eq!(parse_line(syn.as_bytes(), &s(), 0)[0].display_model(), None);
    }

    #[test]
    fn advisor_iterations_become_entries() {
        let line = LINE.replace(
            r#""speed":"standard","#,
            r#""speed":"standard","iterations":[{"type":"message","input_tokens":1,"output_tokens":1},{"type":"advisor_message","model":"claude-fable-5-2","input_tokens":7,"output_tokens":3}],"#,
        );
        let e = parse_line(line.as_bytes(), &s(), 0);
        assert_eq!(e.len(), 2);
        // The message iteration has no cache_creation, so the top-level split stays.
        assert_eq!(e[0].usage.writes(), (5, 25));
        assert_eq!(e[1].msg.as_deref(), Some("msg_1:advisor:0"));
        assert_eq!(e[1].model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(e[1].usage.total(), 10);
    }

    #[test]
    fn progress_entries() {
        let line = r#"{"type":"progress","sessionId":"sess-2","data":{"message":{"timestamp":"2026-01-02T03:04:05Z","requestId":"r","message":{"id":"m","model":"claude-opus-5","usage":{"input_tokens":1,"output_tokens":2}}}}}"#;
        let e = parse_line(line.as_bytes(), &s(), 0);
        assert_eq!(e.len(), 1);
        assert_eq!(&*e[0].session, "sess-2");
        assert_eq!(e[0].usage.total(), 3);
    }

    #[test]
    fn timestamps() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(parse_timestamp("1970-01-01T01:00:00.500+01:00"), Some(500));
        assert_eq!(
            parse_timestamp("1970-01-01T00:00:00-00:30"),
            Some(1_800_000)
        );
        assert_eq!(parse_timestamp("1970-01-01T00:00:00.5Z"), None);
        assert_eq!(parse_timestamp("1970-13-01T00:00:00Z"), None);
    }
}
