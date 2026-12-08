//! Claude model prices and the cost of one response.
//!
//! Rates are LiteLLM's (`model_prices_and_context_window.json`), the source
//! ccusage 20.1.2 prices with, plus ccusage's curated long-context tiers and
//! fast-mode multipliers (`rust/crates/ccusage-core/src/pricing/`). The table is
//! embedded so a sync needs no network; refreshing it from LiteLLM is a later
//! step (see PLAN.md). Unknown models cost 0, as in ccusage when no row matches.

use crate::parse::{Speed, Usage};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub write_5m: f64,
    pub write_1h: f64,
    pub read: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LongContext {
    None,
    /// The whole request moves to `tier` when input + cache read + cache writes
    /// is strictly above `threshold`.
    WholeRequest {
        threshold: u64,
        tier: Rates,
    },
    /// claude-opus-4-6 / claude-sonnet-4-6: a 200k whole-request tier until
    /// 2026-03-13 (not for fast requests), a flat price afterwards.
    Schedule {
        tier: Rates,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub base: Rates,
    pub fast_multiplier: f64,
    pub long: LongContext,
}

/// 2026-03-13T00:00:00Z: end of the long-context surcharge for the 4.6 models.
const SCHEDULE_CUTOFF_MS: i64 = 1_773_360_000_000;
const SCHEDULE_THRESHOLD: u64 = 200_000;

const fn r(input: f64, output: f64, write_5m: f64, write_1h: f64, read: f64) -> Rates {
    Rates {
        input,
        output,
        write_5m,
        write_1h,
        read,
    }
}

const fn m(base: Rates, fast_multiplier: f64, long: LongContext) -> ModelPrice {
    ModelPrice {
        base,
        fast_multiplier,
        long,
    }
}

/// Exact model ids (LiteLLM keys). Dated ids are LiteLLM rows of their own
/// with the same rates.
pub fn lookup(model: &str) -> Option<ModelPrice> {
    use LongContext::*;
    let opus_4x = r(5e-6, 2.5e-5, 6.25e-6, 1e-5, 5e-7);
    Some(match model {
        "claude-fable-5-2" => m(r(8e-6, 4e-5, 1e-5, 1.6e-5, 2e-7), 2.0, None),
        "claude-opus-5-5" => m(r(4e-6, 2e-5, 5e-6, 8e-6, 2e-7), 2.0, None),
        "claude-opus-5" => m(opus_4x, 2.0, None),
        "claude-opus-4-8" => m(opus_4x, 2.0, None),
        "claude-opus-4-7" | "claude-opus-4-7-20260416" => m(opus_4x, 6.0, None),
        "claude-opus-4-6" | "claude-opus-4-6-20260205" => m(
            opus_4x,
            6.0,
            Schedule {
                tier: r(1e-5, 3.75e-5, 1.25e-5, 2e-5, 1e-6),
            },
        ),
        "claude-sonnet-5-5" => m(r(2e-6, 1e-5, 2.5e-6, 4e-6, 1e-7), 1.0, None),
        "claude-sonnet-4-6" => m(
            r(3e-6, 1.5e-5, 3.75e-6, 6e-6, 3e-7),
            1.0,
            Schedule {
                tier: r(6e-6, 2.25e-5, 7.5e-6, 1.2e-5, 6e-7),
            },
        ),
        "claude-sonnet-4-5" | "claude-sonnet-4-5-20250929" => m(
            r(3e-6, 1.5e-5, 3.75e-6, 6e-6, 3e-7),
            1.0,
            WholeRequest {
                threshold: 200_000,
                tier: r(6e-6, 2.25e-5, 7.5e-6, 1.2e-5, 6e-7),
            },
        ),
        "claude-haiku-5-5" => m(
            r(1e-7, 5e-7, 1.25e-7, 2e-7, 1e-8),
            1.0,
            WholeRequest {
                threshold: 100_000,
                tier: r(5e-7, 2.5e-6, 6.25e-7, 1e-6, 5e-8),
            },
        ),
        "claude-haiku-4-5" | "claude-haiku-4-5-20251001" => {
            m(r(1e-6, 5e-6, 1.25e-6, 2e-6, 1e-7), 1.0, None)
        }
        _ => return Option::None,
    })
}

fn whole(u: &Usage, p: &Rates) -> f64 {
    let (w5, w1) = u.writes();
    u.input as f64 * p.input
        + u.output as f64 * p.output
        + w5 as f64 * p.write_5m
        + w1 as f64 * p.write_1h
        + u.cache_read as f64 * p.read
}

/// Per-bucket tier with `above == base`: only the float rounding differs
/// from a flat price, and ccusage computes it this way for the 4.6 models.
fn split_flat(n: u64, rate: f64, threshold: u64) -> f64 {
    if n == 0 {
        0.0
    } else if n > threshold {
        threshold as f64 * rate + (n - threshold) as f64 * rate
    } else {
        n as f64 * rate
    }
}

/// Cost in USD of one response, without a recorded `costUSD`.
pub fn cost(u: &Usage, price: &ModelPrice, ts_ms: i64) -> f64 {
    let fast = u.speed == Speed::Fast;
    let (w5, w1) = u.writes();
    let context = u.input + u.cache_read + w5 + w1;
    let raw = match price.long {
        LongContext::None => whole(u, &price.base),
        LongContext::WholeRequest { threshold, tier } => whole(
            u,
            if context > threshold {
                &tier
            } else {
                &price.base
            },
        ),
        LongContext::Schedule { tier } => {
            // ccusage derives these from the input rate (1 ULP off LiteLLM's read rate).
            let b = price.base;
            let base = Rates {
                write_5m: b.input * 1.25,
                read: b.input * 0.1,
                ..b
            };
            if ts_ms < SCHEDULE_CUTOFF_MS {
                let rates = if !fast && context > SCHEDULE_THRESHOLD {
                    &tier
                } else {
                    &base
                };
                whole(u, rates)
            } else {
                let t = SCHEDULE_THRESHOLD;
                split_flat(u.input, base.input, t)
                    + split_flat(u.output, base.output, t)
                    + split_flat(w5, base.write_5m, t)
                    + split_flat(w1, base.write_1h, t)
                    + split_flat(u.cache_read, base.read, t)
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

    #[test]
    fn flat_price() {
        let p = lookup("claude-opus-5").unwrap();
        let c = cost(
            &usage(1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000),
            &p,
            0,
        );
        assert!((c - (5.0 + 25.0 + 6.25 + 10.0 + 0.5)).abs() < 1e-9);
    }

    #[test]
    fn fast_multiplier() {
        let p = lookup("claude-opus-5-5").unwrap();
        let mut u = usage(1_000_000, 0, 0, 0, 0);
        assert!((cost(&u, &p, 0) - 4.0).abs() < 1e-12);
        u.speed = Speed::Fast;
        assert!((cost(&u, &p, 0) - 8.0).abs() < 1e-12);
    }

    #[test]
    fn whole_request_tier_is_strictly_above() {
        let p = lookup("claude-haiku-5-5").unwrap();
        let at = cost(&usage(100_000, 1_000, 0, 0, 0), &p, 0);
        assert!((at - (100_000.0 * 1e-7 + 1_000.0 * 5e-7)).abs() < 1e-15);
        let above = cost(&usage(60_000, 1_000, 0, 0, 40_001), &p, 0);
        assert!((above - (60_000.0 * 5e-7 + 1_000.0 * 2.5e-6 + 40_001.0 * 5e-8)).abs() < 1e-15);
    }

    #[test]
    fn schedule_for_4_6() {
        let p = lookup("claude-opus-4-6").unwrap();
        let big = usage(250_000, 0, 0, 0, 0);
        let before = cost(&big, &p, SCHEDULE_CUTOFF_MS - 1);
        assert!((before - 2.5).abs() < 1e-12);
        let after = cost(&big, &p, SCHEDULE_CUTOFF_MS);
        assert!((after - 1.25).abs() < 1e-12);
        let mut fast = big;
        fast.speed = Speed::Fast;
        assert!((cost(&fast, &p, SCHEDULE_CUTOFF_MS - 1) - 1.25 * 6.0).abs() < 1e-9);
    }

    #[test]
    fn unknown_model() {
        assert!(lookup("claude-made-up-9").is_none());
    }
}
