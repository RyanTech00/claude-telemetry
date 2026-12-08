//! End to end on a small fixture: discovery, parsing, dedup, pricing and the
//! three record sets the agent syncs.

use cc_telemetry::report::{self, local_date};
use cc_telemetry::{collect, parse::parse_timestamp};
use std::path::PathBuf;

fn roots() -> Vec<PathBuf> {
    fixture("tests/fixtures/projects")
}

/// A fixture root; prices come from the embedded table only.
fn fixture(dir: &str) -> Vec<PathBuf> {
    std::env::set_var("CC_TELEMETRY_OFFLINE", "1");
    vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(dir)]
}

/// Lines without a `requestId` (tests/fixtures/chain): content blocks of one
/// response are joined through the uuid/parentUuid chain, tool results of the
/// same response included; anything else starts a new response. ccusage
/// 20.1.2 on the same folder (`CLAUDE_CONFIG_DIR=tests/fixtures/chain ccusage
/// claude session --json --offline`): 1256 input, 83 output, 650 cache read,
/// $0.008680000000000004, last activity 12:01:10; `claude blocks --json
/// --offline`: one block of 14 entries.
#[test]
fn response_chains() {
    let c = collect(&fixture("tests/fixtures/chain/projects"));
    assert_eq!(c.files.len(), 2);
    let out: Vec<u64> = c.priced.iter().map(|p| p.e.usage.output).collect();
    // 1: three blocks and a tool result, once (largest copy). 2: a new prompt
    // breaks the chain. 3: other input tokens. 4: a tool result for another
    // response's tool. 5: a system line links. 6: a malformed line with usage
    // does not, one without does. 7: an explicit null breaks it. 8: so does a
    // line with a requestId. 9: no uuid: same timestamp only. The copy in
    // sess-d.jsonl adds nothing.
    assert_eq!(out, [40, 7, 1, 1, 2, 3, 1, 9, 1, 2, 1, 1, 6, 8]);
    let s = report::sessions(&c.priced, &c.files);
    assert_eq!(s.len(), 1);
    let s = &s[0];
    assert_eq!(
        (s.input_tokens, s.output_tokens, s.cache_read_tokens),
        (1256, 83, 650)
    );
    assert_eq!(s.cost_usd, 0.008680000000000004);
    assert_eq!(
        s.last_activity_at.as_deref(),
        Some("2026-02-01T12:01:10.000Z")
    );
    let b = report::blocks(&c.priced, ts("2026-02-01T13:00:00.000Z"));
    assert_eq!(b.iter().map(|b| b.entries).collect::<Vec<_>>(), [14]);
}

fn ts(s: &str) -> i64 {
    parse_timestamp(s).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

// Costs of the four responses in the fixture, from the published rates.
const A: f64 = 10.0 * 5e-6 + 100.0 * 2.5e-5 + 1000.0 * 1e-5 + 5000.0 * 5e-7; // opus-5, 1h cache write
const B: f64 = (20.0 * 4e-6 + 200.0 * 2e-5 + 300.0 * 5e-6) * 2.0; // opus-5-5 fast
const C: f64 = 1000.0 * 1e-7 + 10.0 * 5e-7; // haiku-5-5, below its 100k tier
const D: f64 = 1000.0 * 6e-6 + 10.0 * 2.25e-5 + 250_000.0 * 6e-7; // sonnet-4-5 above 200k

#[test]
fn dedupes_and_prices() {
    let c = collect(&roots());
    assert_eq!(c.files.len(), 3);
    // 10 lines with usage that parse: A twice, B twice (one copy in sess-b),
    // the sidechain replay, C, D. The synthetic line has `speed: null`.
    assert_eq!(c.entries_read, 7);
    let msgs: Vec<_> = c
        .priced
        .iter()
        .map(|p| p.e.msg.as_deref().unwrap())
        .collect();
    assert_eq!(msgs, ["msg_1", "msg_2", "msg_3", "msg_4"]);
    let costs: Vec<f64> = c.priced.iter().map(|p| p.cost).collect();
    for (got, want) in costs.iter().zip([A, B, C, D]) {
        assert!(close(*got, want), "{got} != {want}");
    }
}

#[test]
fn daily_records() {
    let c = collect(&roots());
    let rows = report::daily(&c.priced, &c.files, None);
    let day_a = local_date(ts("2026-01-10T10:00:00.000Z"));
    let day_c = local_date(ts("2026-01-10T18:00:00.000Z"));
    let mine: Vec<_> = rows.iter().filter(|r| r.project == "my-project").collect();
    let a = mine.iter().find(|r| r.model == "claude-opus-5").unwrap();
    assert_eq!(a.date, day_a);
    assert_eq!(
        (
            a.input_tokens,
            a.output_tokens,
            a.cache_creation_tokens,
            a.cache_read_tokens,
            a.total_tokens
        ),
        (10, 100, 1000, 5000, 6110)
    );
    assert!(close(a.cost_usd, A));
    let b = mine
        .iter()
        .find(|r| r.model == "claude-opus-5-5-fast")
        .unwrap();
    assert!(close(b.cost_usd, B));
    let haiku = mine.iter().find(|r| r.model == "claude-haiku-5-5").unwrap();
    assert_eq!(haiku.date, day_c);
    if day_a == day_c {
        // One day: breakdowns by cost, highest first.
        let models: Vec<_> = mine.iter().map(|r| r.model.as_str()).collect();
        assert_eq!(
            models,
            ["claude-opus-5", "claude-opus-5-5-fast", "claude-haiku-5-5"]
        );
    }
    let other: Vec<_> = rows
        .iter()
        .filter(|r| r.project == "TestUser-other")
        .collect();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].model, "claude-sonnet-4-5");
    assert!(close(other[0].cost_usd, D));
    // Rows are grouped by project folder in sorted order, days in order.
    assert_eq!(rows.last().unwrap().project, "TestUser-other");
    // --since drops earlier days.
    let since = local_date(ts("2026-01-12T09:00:00.000Z")).replace('-', "");
    let later = report::daily(&c.priced, &c.files, Some(&since));
    assert_eq!(later.len(), 1);
}

#[test]
fn session_records() {
    let c = collect(&roots());
    let rows = report::sessions(&c.priced, &c.files);
    assert_eq!(rows.len(), 2);
    // Highest cost first.
    assert_eq!(rows[0].session_id, "sess-b");
    assert_eq!(
        rows[0].project_path.as_deref(),
        Some("C--Users-TestUser-other")
    );
    assert_eq!(rows[0].models, ["claude-sonnet-4-5"]);
    let a = &rows[1];
    assert_eq!(a.session_id, "sess-a");
    // The subagent transcript belongs to its parent session.
    assert_eq!(
        a.models,
        ["claude-opus-5", "claude-opus-5-5-fast", "claude-haiku-5-5"]
    );
    assert_eq!(a.total_tokens, 6110 + 520 + 1010);
    assert!(close(a.cost_usd, A + B + C));
    assert_eq!(
        a.last_activity_at.as_deref(),
        Some("2026-01-10T18:00:00.000Z")
    );
    assert!(!a.is_subagent);
    // Named after the project folder, like the daily records.
    assert_eq!(a.project, "my-project");
    assert_eq!(
        rows[0].project,
        "C--Users-TestUser-other"
            .split('-')
            .skip(3)
            .collect::<Vec<_>>()
            .join("-")
    );
}

#[test]
fn block_records() {
    let c = collect(&roots());
    let now = ts("2026-01-12T10:00:00.000Z");
    let b = report::blocks(&c.priced, now);
    let starts: Vec<_> = b
        .iter()
        .map(|x| (x.block_start.as_str(), x.is_gap))
        .collect();
    assert_eq!(
        starts,
        [
            ("2026-01-10T10:00:00.000Z", false),
            ("2026-01-10T15:30:00.000Z", true),
            ("2026-01-10T18:00:00.000Z", false),
            ("2026-01-10T23:00:00.000Z", true),
            ("2026-01-12T09:00:00.000Z", false),
        ]
    );
    assert_eq!(b[0].entries, 2);
    assert_eq!(b[0].duration_minutes, 30);
    assert_eq!(b[0].models, ["claude-opus-5", "claude-opus-5-5-fast"]);
    assert!(close(b[0].cost_usd, A + B));
    assert_eq!(b[1].block_end, "2026-01-10T18:00:00.000Z");
    assert_eq!(b[1].duration_minutes, 150);
    assert!(b[4].is_active && !b[0].is_active);
    // Three days later only the last block is recent, and no longer active.
    let later = report::blocks(&c.priced, ts("2026-01-15T08:00:00.000Z"));
    assert_eq!(later.len(), 1);
    assert!(!later[0].is_active);
}
