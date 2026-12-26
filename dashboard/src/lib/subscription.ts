// The Claude plan and its subscription state, as the agent last read them
// (details.subscription on a rate_limits row from Claude). Shared by the
// dashboard and the alert cron, so keep it free of browser-only code.
//
// Claude says when the subscription started but not when the next payment is,
// nor whether it was set to stop at the end of the period. Monthly billing
// renews on the day of the month it started (the last day in shorter months),
// so the renewal here is an estimate: after a plan change or a pause the payment
// day can be another one. The user can give the real day (renewal_day).

export interface Subscription {
  plan: string | null; // "Max 5x", "Pro"...
  status: string | null; // "active", "past_due", "canceled"...
  billingType: string | null;
  startedAt: Date | null;
  billingIssue: boolean | null; // null: unknown
  paused: boolean | null;
  checkedAt: Date | null;
}

/** Monthly prices in USD of the plans with a fixed one. */
export const PLAN_COSTS: Record<string, number> = { Pro: 20, "Max 5x": 100, "Max 20x": 200 };

/** The monthly price of a plan as the agent names it, or null when it has no known one (Team...). */
export function planCost(plan: string | null | undefined): number | null {
  return (plan && PLAN_COSTS[plan]) || null;
}

const date = (v: unknown) => {
  if (typeof v !== "string") return null;
  const t = Date.parse(v);
  return Number.isNaN(t) ? null : new Date(t);
};
const str = (v: unknown) => (typeof v === "string" && v ? v : null);
const bool = (v: unknown) => (typeof v === "boolean" ? v : null);

export function parseSubscription(details: unknown): Subscription | null {
  const s = (details as { subscription?: Record<string, unknown> } | null)?.subscription;
  if (!s || typeof s !== "object") return null;
  return {
    plan: str(s.plan),
    status: str(s.status),
    billingType: str(s.billing_type),
    startedAt: date(s.started_at),
    billingIssue: bool(s.billing_issue),
    paused: bool(s.paused),
    checkedAt: date(s.checked_at),
  };
}

/** The next monthly anniversary of `startedAt` after `now` (UTC, same time of day). */
export function nextRenewal(startedAt: Date, now: Date = new Date()): Date {
  const day = startedAt.getUTCDate();
  const [h, mi, s] = [startedAt.getUTCHours(), startedAt.getUTCMinutes(), startedAt.getUTCSeconds()];
  const base = Math.max(now.getTime(), startedAt.getTime());
  const from = new Date(base);
  for (let k = 0; k < 3; k++) {
    const y = from.getUTCFullYear();
    const m = from.getUTCMonth() + k;
    const daysInMonth = new Date(Date.UTC(y, m + 1, 0)).getUTCDate();
    const c = new Date(Date.UTC(y, m, Math.min(day, daysInMonth), h, mi, s));
    if (c.getTime() > base) return c;
  }
  // Unreachable: some month within the next three always has a later date.
  return new Date(base + 31 * 86_400_000);
}

/** A day of the month the user gave, or null. */
export function renewalDay(v: unknown): number | null {
  return typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= 31 ? v : null;
}

/** When the plan renews next: on the day the user gave, else estimated from the day it started. */
export function planRenewal(s: Subscription, day: unknown, now: Date = new Date()): { at: Date; estimated: boolean } | null {
  if (s.status !== "active") return null;
  const d = renewalDay(day);
  // Noon UTC, so it is the same date almost everywhere.
  if (d) return { at: nextRenewal(new Date(Date.UTC(2000, 0, d, 12)), now), estimated: false };
  return s.startedAt ? { at: nextRenewal(s.startedAt, now), estimated: true } : null;
}

/** What needs the user's attention, or null when all is well (or unknown). */
export function subscriptionProblem(s: Subscription): string | null {
  if (s.billingIssue) return "There is a problem with the payment.";
  if (s.paused) return "The subscription is paused.";
  if (s.status && s.status !== "active" && s.status !== "trialing") {
    return `The subscription is ${s.status.replace(/_/g, " ")}.`;
  }
  return null;
}

/** "in 3 days", "tomorrow", "in 5 hours". */
export function untilLabel(to: Date, now: Date = new Date()): string {
  const h = (to.getTime() - now.getTime()) / 3_600_000;
  if (h < 1) return "in less than an hour";
  if (h < 20) return `in ${Math.round(h)} hours`;
  const days = Math.round(h / 24);
  return days <= 1 ? "tomorrow" : `in ${days} days`;
}
