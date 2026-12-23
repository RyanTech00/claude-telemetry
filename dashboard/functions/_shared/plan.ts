/**
 * The "Automatic" plan (plan_name "auto"): which plan it is comes from Claude,
 * through the agent's last reading, and its price from PLAN_COSTS. The price is
 * also kept in plan_cost, where the MCP server's get_plan_savings looks for it.
 */

import { pickLatest } from "../../src/lib/rateLimits";
import { parseSubscription, planCost } from "../../src/lib/subscription";
import { sb, type SbEnv } from "./supabase";

/** "Pro", "Max 5x"... as last read from Claude; null when it isn't known. */
export async function detectedPlan(env: SbEnv): Promise<string | null> {
  // Only readings from Claude name the plan (status line ones don't).
  const res = await sb(env, "rate_limits?source=eq.claude&select=timestamp,details&order=timestamp.desc&limit=10");
  if (!res.ok) return null; // no migration 008
  const rows = (await res.json()) as unknown;
  if (!Array.isArray(rows)) return null;
  const withPlan = (rows as Array<Record<string, unknown>>).filter((r) => parseSubscription(r.details));
  return parseSubscription(pickLatest(withPlan)?.details)?.plan ?? null;
}

/** Add plan_detected to a preferences row and, on "auto", put that plan's price in plan_cost. */
export async function withPlan(env: SbEnv, row: Record<string, unknown>): Promise<Record<string, unknown>> {
  const plan = await detectedPlan(env).catch(() => null);
  const out = { ...row, plan_detected: plan };
  // Nothing read: keep the last known price rather than dropping it.
  if (row.plan_name !== "auto" || !plan) return out;
  const cost = planCost(plan);
  const stored = row.plan_cost == null ? null : Number(row.plan_cost);
  if (stored !== cost) {
    await sb(env, `user_preferences?user_id=eq.${encodeURIComponent(String(row.user_id))}&plan_name=eq.auto`, {
      method: "PATCH",
      body: JSON.stringify({ plan_cost: cost }),
    }).catch(() => undefined);
  }
  return { ...out, plan_cost: cost };
}
