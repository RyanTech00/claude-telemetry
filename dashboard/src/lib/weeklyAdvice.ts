// Whether the weekly limit lasts until it resets at this week's pace, and what
// would help: the machine that works at high effort, and the model behind most
// of the output. The limit is the account's, so every machine counts.

import { isHighEffort } from "./effort";
import { modelFamily, modelLabel } from "./models";
import { resetLabel, weeklyPace, type RateLimitView } from "./rateLimits";

export interface EffortUse { machine_id: string; model: string; effort: string; output_tokens: number }

export interface WeeklyAdvice {
  level: "over" | "tight" | "ok";
  title: string;
  text: string;
  tips: string[];
}

/** From here on, the week is tight even if it doesn't run out. */
const TIGHT = 90;
const BIG_MODELS = new Set(["opus", "fable", "mythos"]);

function span(ms: number): string {
  const h = Math.max(1, Math.round(ms / 3_600_000));
  if (h < 48) return `${h} hour${h === 1 ? "" : "s"}`;
  return `${Math.round(h / 24)} days`;
}

function biggest(m: Map<string, number>): [string, number] | null {
  return [...m].sort((a, b) => b[1] - a[1])[0] ?? null;
}

const add = (m: Map<string, number>, k: string, v: number) => m.set(k, (m.get(k) ?? 0) + v);

/** Up to two concrete things to change, from this week's output tokens. */
export function savingTips(rows: EffortUse[], nameOf: (id: string) => string): string[] {
  const use = rows.map((r) => ({ ...r, n: Number(r.output_tokens) || 0 })).filter((r) => r.n > 0);
  const total = use.reduce((s, r) => s + r.n, 0);
  if (!total) return [];
  const tips: string[] = [];

  const all = new Map<string, number>(), high = new Map<string, number>();
  for (const r of use) {
    add(all, r.machine_id, r.n);
    if (isHighEffort(r.effort)) add(high, r.machine_id, r.n);
  }
  const top = biggest(high);
  if (top) {
    const share = top[1] / all.get(top[0])!;
    // A machine that hardly counts isn't worth mentioning.
    if (share >= 0.5 && all.get(top[0])! / total >= 0.15) {
      tips.push(`${nameOf(top[0])} does ${Math.round(share * 100)}% of its output at high effort or above. For simpler tasks there, lower it with /effort medium or /effort low.`);
    }
  }

  const models = new Map<string, number>();
  for (const r of use) add(models, r.model, r.n);
  const model = biggest(models);
  if (model && BIG_MODELS.has(modelFamily(model[0])) && model[1] / total >= 0.5) {
    const where = new Map<string, number>();
    for (const r of use) if (r.model === model[0]) add(where, r.machine_id, r.n);
    const on = biggest(where)!;
    const place = where.size > 1 ? `, most of it on ${nameOf(on[0])}` : ` (on ${nameOf(on[0])})`;
    tips.push(`${modelLabel(model[0])} writes ${Math.round((model[1] / total) * 100)}% of this week's output${place}. Simple tasks use less of the limit with /model sonnet or /model haiku.`);
  }
  return tips;
}

export function weeklyAdvice(view: RateLimitView, rows: EffortUse[], nameOf: (id: string) => string, now = Date.now()): WeeklyAdvice | null {
  const pace = weeklyPace(view, now);
  if (!pace || view.weekly == null || !view.weeklyResetsAt || !view.weekStartedAt) return null;
  const reset = view.weeklyResetsAt;
  const tips = () => savingTips(rows, nameOf);

  if (view.weekly >= 100) {
    return { level: "over", title: "You've used this week's limit", text: `It resets ${resetLabel(reset, new Date(now))}.`, tips: tips() };
  }
  if (pace.fullAt) {
    const at = view.updatedAt?.getTime() ?? now;
    const rate = view.weekly / (at - view.weekStartedAt.getTime());
    const allowed = (100 - view.weekly) / (reset.getTime() - at);
    const less = Math.min(95, Math.max(5, Math.ceil(((1 - allowed / rate) * 100) / 5) * 5));
    const early = reset.getTime() - pace.fullAt.getTime();
    return {
      level: "over",
      title: "At this pace, your weekly limit runs out before it resets",
      text: `It would run out ${resetLabel(pace.fullAt, new Date(now))}, about ${span(early)} before the reset (${resetLabel(reset, new Date(now))}). Using about ${less}% less from now on would make it last.`,
      tips: tips(),
    };
  }
  if (pace.projected >= TIGHT) {
    return {
      level: "tight",
      title: "Your weekly limit should last, but only just",
      text: `At this pace you reach the reset (${resetLabel(reset, new Date(now))}) with about ${Math.round(pace.projected)}% used.`,
      tips: tips(),
    };
  }
  return { level: "ok", title: "", text: `At this pace, about ${Math.round(pace.projected)}% by the reset. You're on track.`, tips: [] };
}
