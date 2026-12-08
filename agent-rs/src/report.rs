//! Daily, session and block records, shaped exactly like the Python agent's
//! `DailyUsage`, `SessionUsage` and `BlockUsage` (`agent/claude_telemetry/models.py`),
//! which it builds from `ccusage claude daily --instances`, `session` and
//! `blocks --recent`.

use crate::parse::Entry;
use crate::pricing;
use crate::project::{is_subagent, project_name};
use crate::scan::FileInfo;
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DailyUsage {
    pub date: String,
    pub project: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionUsage {
    pub session_id: String,
    pub project: String,
    pub project_path: Option<String>,
    pub models: Vec<String>,
    pub is_subagent: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub last_activity_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlockUsage {
    pub block_start: String,
    pub block_end: String,
    pub is_active: bool,
    pub is_gap: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub models: Vec<String>,
    pub duration_minutes: i64,
    pub entries: u64,
}

/// An entry with its cost and report model resolved once.
pub struct Priced {
    pub e: Entry,
    pub cost: f64,
    pub model: Option<String>,
}

/// ccusage "auto" mode: a recorded `costUSD` as is, else the price table.
pub fn price(entries: Vec<Entry>) -> Vec<Priced> {
    entries
        .into_iter()
        .map(|e| {
            let model = e.display_model();
            let cost = match (e.cost_usd, model.is_some()) {
                (Some(c), _) => c,
                (None, false) => 0.0,
                (None, true) => e
                    .model
                    .as_deref()
                    .and_then(pricing::lookup)
                    .map(|p| pricing::cost(&e.usage, &p, e.ts))
                    .unwrap_or(0.0),
            };
            Priced { e, cost, model }
        })
        .collect()
}

#[derive(Default, Clone)]
struct Tokens {
    input: u64,
    output: u64,
    cache_creation: u64,
    cache_read: u64,
}

impl Tokens {
    fn add(&mut self, e: &Entry) {
        self.input += e.usage.input;
        self.output += e.usage.output;
        self.cache_creation += e.usage.cache_creation();
        self.cache_read += e.usage.cache_read;
    }
    fn total(&self) -> u64 {
        self.input + self.output + self.cache_creation + self.cache_read
    }
    fn any(&self) -> bool {
        self.input > 0 || self.output > 0 || self.cache_creation > 0 || self.cache_read > 0
    }
}

/// Group totals plus per-model breakdowns in first-seen model order.
#[derive(Default)]
struct Acc {
    tokens: Tokens,
    cost: f64,
    models: Vec<String>,
    breakdown: Vec<(Tokens, f64)>,
    last_ts: i64,
}

impl Acc {
    fn add(&mut self, p: &Priced) {
        self.tokens.add(&p.e);
        self.cost += p.cost;
        self.last_ts = self.last_ts.max(p.e.ts);
        if let Some(m) = &p.model {
            let i = match self.models.iter().position(|x| x == m) {
                Some(i) => i,
                None => {
                    self.models.push(m.clone());
                    self.breakdown.push(Default::default());
                    self.models.len() - 1
                }
            };
            let b = &mut self.breakdown[i];
            b.0.add(&p.e);
            b.1 += p.cost;
        }
    }

    /// Breakdowns by cost, highest first (stable).
    fn breakdowns(&self) -> Vec<(&str, &Tokens, f64)> {
        let mut v: Vec<_> = self
            .models
            .iter()
            .zip(&self.breakdown)
            .map(|(m, (t, c))| (m.as_str(), t, *c))
            .collect();
        v.sort_by(|a, b| b.2.total_cmp(&a.2));
        v
    }
}

pub fn local_date(ts_ms: i64) -> String {
    match Local.timestamp_millis_opt(ts_ms).single() {
        Some(d) => d.format("%Y-%m-%d").to_string(),
        None => Utc
            .timestamp_millis_opt(ts_ms)
            .unwrap()
            .format("%Y-%m-%d")
            .to_string(),
    }
}

pub fn iso(ts_ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ts_ms)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default()
}

/// `since` is `YYYYMMDD` or `YYYY-MM-DD`; days before it (local time) are dropped.
fn since_key(since: Option<&str>) -> Option<String> {
    let s = since?.replace('-', "");
    (s.len() == 8).then(|| format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..]))
}

/// `collect_daily_usage`: one record per (date, project, model).
pub fn daily(priced: &[Priced], files: &[FileInfo], since: Option<&str>) -> Vec<DailyUsage> {
    let since = since_key(since);
    let mut groups: BTreeMap<(String, String), Acc> = BTreeMap::new();
    for p in priced {
        let date = local_date(p.e.ts);
        if since.as_ref().is_some_and(|s| date.as_str() < s.as_str()) {
            continue;
        }
        let project = files[p.e.file as usize].project.clone();
        groups.entry((date, project)).or_default().add(p);
    }
    // ccusage prints {"projects": {project: [days...]}}: projects sorted, days in order.
    let mut by_project: BTreeMap<&str, Vec<(&str, &Acc)>> = BTreeMap::new();
    for ((date, project), acc) in &groups {
        by_project.entry(project).or_default().push((date, acc));
    }
    let mut out = Vec::new();
    for (project, days) in by_project {
        let name = project_name(project);
        for (date, acc) in days {
            for (model, t, cost) in acc.breakdowns() {
                out.push(DailyUsage {
                    date: date.to_string(),
                    project: name.clone(),
                    model: model.to_string(),
                    input_tokens: t.input,
                    output_tokens: t.output,
                    cache_creation_tokens: t.cache_creation,
                    cache_read_tokens: t.cache_read,
                    total_tokens: t.total(),
                    cost_usd: cost,
                });
            }
        }
    }
    out
}

/// `collect_session_usage`: one record per session, highest cost first.
pub fn sessions(priced: &[Priced], files: &[FileInfo]) -> Vec<SessionUsage> {
    let mut index: HashMap<(&str, &str), usize> = HashMap::new();
    let mut groups: Vec<((&str, &str, &str), Acc)> = Vec::new();
    for p in priced {
        let f = &files[p.e.file as usize];
        let key = (f.project_path.as_str(), &*f.path_session);
        let i = *index.entry(key).or_insert_with(|| {
            groups.push((
                (key.0, key.1, f.project.as_str()),
                Acc {
                    last_ts: i64::MIN,
                    ..Default::default()
                },
            ));
            groups.len() - 1
        });
        groups[i].1.add(p);
    }
    groups.retain(|(_, a)| a.tokens.any());
    groups.sort_by(|a, b| b.1.cost.total_cmp(&a.1.cost));
    groups
        .into_iter()
        .map(|((project_path, session, project_dir), a)| SessionUsage {
            session_id: session.to_string(),
            // The project folder, as in the daily records. ccusage < 20 put the
            // folder in sessionId, which is what the old mapping expected.
            project: project_name(project_dir),
            project_path: Some(project_path.to_string()),
            models: a.models.clone(),
            is_subagent: is_subagent(project_dir),
            input_tokens: a.tokens.input,
            output_tokens: a.tokens.output,
            cache_creation_tokens: a.tokens.cache_creation,
            cache_read_tokens: a.tokens.cache_read,
            total_tokens: a.tokens.total(),
            cost_usd: a.cost,
            last_activity_at: Some(iso(a.last_ts)),
        })
        .collect()
}

const BLOCK_MS: i64 = 5 * 3_600_000;
const RECENT_MS: i64 = 3 * 86_400_000;

struct Block {
    start: i64,
    end: i64,
    actual_end: Option<i64>,
    gap: bool,
    tokens: Tokens,
    cost: f64,
    models: Vec<String>,
    entries: u64,
}

fn floor_hour(ts: i64) -> i64 {
    ts.div_euclid(3_600_000) * 3_600_000
}

/// `collect_blocks_usage`: 5-hour billing blocks (and the idle gaps between
/// them) that started in the last 3 days, or are still active at `now_ms`.
pub fn blocks(priced: &[Priced], now_ms: i64) -> Vec<BlockUsage> {
    let mut order: Vec<&Priced> = priced.iter().collect();
    order.sort_by_key(|p| p.e.ts);

    let mut out: Vec<Block> = Vec::new();
    let mut cur: Option<Block> = None;
    let new_block = |ts: i64| Block {
        start: floor_hour(ts),
        end: floor_hour(ts) + BLOCK_MS,
        actual_end: Some(ts),
        gap: false,
        tokens: Tokens::default(),
        cost: 0.0,
        models: Vec::new(),
        entries: 0,
    };
    for p in order {
        let ts = p.e.ts;
        if let Some(b) = &cur {
            let last = b.actual_end.unwrap_or(b.start);
            let fresh = ts - last > BLOCK_MS;
            let over = ts - b.start > BLOCK_MS;
            if fresh || over {
                out.push(cur.take().unwrap());
                if fresh {
                    out.push(Block {
                        start: last + BLOCK_MS,
                        end: ts,
                        actual_end: None,
                        gap: true,
                        tokens: Tokens::default(),
                        cost: 0.0,
                        models: Vec::new(),
                        entries: 0,
                    });
                }
            }
        }
        let b = cur.get_or_insert_with(|| new_block(ts));
        b.actual_end = Some(ts);
        b.tokens.add(&p.e);
        b.cost += p.cost;
        b.entries += 1;
        if let Some(m) = &p.model {
            if !b.models.contains(m) {
                b.models.push(m.clone());
            }
        }
    }
    out.extend(cur);
    out.sort_by_key(|b| b.start);

    out.into_iter()
        .filter_map(|b| {
            let active =
                !b.gap && b.actual_end.is_some_and(|a| now_ms - a < BLOCK_MS) && now_ms < b.end;
            if !(b.start >= now_ms - RECENT_MS || active) {
                return None;
            }
            let until = b.actual_end.unwrap_or(b.end);
            // Python: int((end - start).total_seconds() / 60), at least 0.
            let minutes = (((until - b.start) as f64 / 1000.0) / 60.0) as i64;
            Some(BlockUsage {
                block_start: iso(b.start),
                block_end: iso(b.end),
                is_active: active,
                is_gap: b.gap,
                input_tokens: b.tokens.input,
                output_tokens: b.tokens.output,
                cache_creation_tokens: b.tokens.cache_creation,
                cache_read_tokens: b.tokens.cache_read,
                total_tokens: b.tokens.total(),
                cost_usd: b.cost,
                models: b.models,
                duration_minutes: minutes.max(0),
                entries: b.entries,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{Speed, Usage};
    use std::sync::Arc;

    const H: i64 = 3_600_000;

    fn files() -> Vec<FileInfo> {
        vec![FileInfo {
            path: "p/s1.jsonl".into(),
            project: "C--Users-TestUser-Documents-my-project".into(),
            path_session: Arc::from("s1"),
            project_path: "C--Users-TestUser-Documents-my-project".into(),
        }]
    }

    fn p(ts: i64, model: &str, output: u64, cost: f64) -> Priced {
        let e = Entry {
            ts,
            msg: None,
            req: None,
            resp: None,
            session: Arc::from("s1"),
            sidechain: false,
            usage: Usage {
                input: 1,
                output,
                speed: Speed::Standard,
                ..Default::default()
            },
            model: Some(Arc::from(model)),
            cost_usd: None,
            file: 0,
        };
        let model = e.display_model();
        Priced { e, cost, model }
    }

    #[test]
    fn daily_breakdowns_sorted_by_cost() {
        let t = 1_767_225_600_000 + 12 * H; // 2026-01-01T12:00Z
        let rows = daily(
            &[p(t, "a", 1, 1.0), p(t, "b", 1, 3.0), p(t, "a", 1, 1.0)],
            &files(),
            None,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model, "b");
        assert_eq!(rows[1].model, "a");
        assert_eq!(rows[1].total_tokens, 4);
        assert_eq!(rows[0].project, "my-project");
        assert!(daily(&rows_input(t), &files(), Some("29991231")).is_empty());
    }

    fn rows_input(t: i64) -> Vec<Priced> {
        vec![p(t, "a", 1, 1.0)]
    }

    #[test]
    fn session_rows() {
        let rows = sessions(&[p(1_000, "a", 1, 1.0), p(5_000, "b", 1, 2.0)], &files());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].models, vec!["a", "b"]);
        assert_eq!(rows[0].cost_usd, 3.0);
        assert_eq!(
            rows[0].last_activity_at.as_deref(),
            Some("1970-01-01T00:00:05.000Z")
        );
        assert_eq!(rows[0].project, "my-project");
    }

    #[test]
    fn blocks_split_on_five_hours_and_gaps() {
        let base = 100 * H;
        let entries = [
            p(base + 10 * 60_000, "a", 1, 1.0), // block 1 starts at base
            p(base + 4 * H, "a", 1, 1.0),       // same block
            p(base + 5 * H + 1, "b", 1, 1.0),   // > 5h after start: block 2
            p(base + 20 * H, "a", 1, 1.0),      // > 5h idle: gap, block 3
        ];
        let now = base + 21 * H;
        let b = blocks(&entries, now);
        assert_eq!(b.len(), 4);
        assert_eq!(b[0].entries, 2);
        assert_eq!(b[0].duration_minutes, 240);
        assert_eq!(b[1].block_start, iso(base + 5 * H));
        assert!(b[2].is_gap && !b[2].is_active);
        assert_eq!(b[2].block_start, iso(base + 10 * H + 1));
        assert_eq!(b[2].block_end, iso(base + 20 * H));
        assert!(b[3].is_active);
        // Only blocks from the last 3 days.
        assert!(blocks(&entries, now + 4 * 24 * H).is_empty());
    }
}
