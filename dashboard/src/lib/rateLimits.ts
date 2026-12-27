// Plan limits (5-hour session, weekly, per-model weekly) as the agent last read
// them. Two sources:
//  - "claude": the same source as the Claude app's usage screen, with the time
//    each window resets and the per-model limits and usage breakdown;
//  - status line (source null): only the two percentages and the reading time.
// A reading only describes its own window: once that window resets, it no longer
// says anything about now.

import { parseSubscription, type Subscription } from "./subscription";

const FIVE_HOURS_MS = 5 * 60 * 60 * 1000;
const WEEK_MS = 7 * 24 * 60 * 60 * 1000;

export interface PlanLimit {
  kind: string; // session | weekly_all | weekly_scoped | ...
  group: string; // session | weekly
  label: string;
  percent: number | null; // null once the window has reset since the reading
  severity: "normal" | "warning" | "critical" | string | null;
  resetsAt: Date | null;
  hasReset: boolean;
}

export interface UsageShare {
  key: string;
  name: string;
  percent: number;
  percentOfLimit: number | null;
}

export interface RateLimitView {
  /** null when there is no reading inside the current window */
  fiveHour: number | null;
  weekly: number | null;
  updatedAt: Date | null;
  fromClaude: boolean;
  fiveHourResetsAt: Date | null;
  weeklyResetsAt: Date | null;
  weekStartedAt: Date | null;
  limits: PlanLimit[];
  breakdown: UsageShare[];
  extraUsageEnabled: boolean | null;
  /** Since when the agent's Claude login is refused, so it can't read the limits (agent 0.5.2). */
  loginExpiredAt: Date | null;
  subscription: Subscription | null;
}

const EMPTY: RateLimitView = {
  fiveHour: null, weekly: null, updatedAt: null, fromClaude: false,
  fiveHourResetsAt: null, weeklyResetsAt: null, weekStartedAt: null,
  limits: [], breakdown: [], extraUsageEnabled: null, loginExpiredAt: null, subscription: null,
};

const num = (v: unknown) => (v == null || v === "" || Number.isNaN(Number(v)) ? null : Number(v));
const date = (v: unknown) => {
  if (typeof v !== "string") return null;
  const t = Date.parse(v);
  return Number.isNaN(t) ? null : new Date(t);
};

function limitLabel(kind: string, model: string | null, surface: string | null): string {
  if (kind === "session") return "Current session · 5h";
  if (kind === "weekly_all") return "Weekly · all models";
  const scope = model ?? surface;
  if (scope) return `Weekly · ${scope}`;
  return kind.replace(/_/g, " ");
}

/**
 * When a reading was last known to be right: when it was taken, or later, when the
 * agent asked Claude again and nothing had changed (details.checked_at).
 */
export function readingTime(row: Record<string, unknown> | undefined): number | null {
  if (!row) return null;
  const taken = date(row.timestamp)?.getTime();
  if (taken == null) return null;
  const checked = date((row.details as { checked_at?: unknown } | null | undefined)?.checked_at)?.getTime();
  return checked != null && checked > taken ? checked : taken;
}

/** details.login_error: the agent marks its last reading when Claude refuses its login. */
export function loginExpiredAt(row: Record<string, unknown> | null | undefined): Date | null {
  return date((row?.details as { login_error?: { at?: unknown } | null } | null | undefined)?.login_error?.at);
}

/**
 * The newest reading among these, by when it was last confirmed: a machine whose
 * agent keeps checking can hold an older row that is more recent than another
 * machine's last write. The limits are the account's, so the freshest one wins.
 */
export function pickLatest(rows: Array<Record<string, unknown>>): Record<string, unknown> | null {
  let best: Record<string, unknown> | null = null;
  let bestAt = -Infinity;
  for (const r of rows) {
    const at = readingTime(r);
    if (at != null && at > bestAt) {
      best = r;
      bestAt = at;
    }
  }
  return best;
}

export function rateLimitView(row: Record<string, unknown> | undefined, now = Date.now()): RateLimitView {
  if (!row) return EMPTY;
  const t = readingTime(row);
  if (t == null) return EMPTY;
  const age = now - t;
  const fromClaude = row.source === "claude";
  const fiveReset = date(row.five_hour_resets_at);
  const weekReset = date(row.seven_day_resets_at);

  // Still the same window? With a reset time we know exactly; without, use the window length.
  const fiveValid = fiveReset ? now < fiveReset.getTime() : age < FIVE_HOURS_MS;
  const weekValid = weekReset ? now < weekReset.getTime() : age < WEEK_MS;

  const details = (row.details ?? {}) as {
    limits?: Array<Record<string, unknown>>;
    breakdown?: { window_started_at?: string; rows?: Array<Record<string, unknown>> } | null;
    extra_usage?: { enabled?: boolean } | null;
  };

  const limits: PlanLimit[] = (details.limits ?? []).map((l) => {
    const resetsAt = date(l.resets_at);
    const hasReset = resetsAt ? now >= resetsAt.getTime() : false;
    const kind = String(l.kind ?? "");
    return {
      kind,
      group: String(l.group ?? ""),
      label: limitLabel(kind, typeof l.model === "string" ? l.model : null, typeof l.surface === "string" ? l.surface : null),
      percent: hasReset ? null : num(l.percent),
      severity: typeof l.severity === "string" ? l.severity : null,
      resetsAt,
      hasReset,
    };
  });

  const breakdown: UsageShare[] = (details.breakdown?.rows ?? [])
    .map((r) => ({
      key: String(r.key ?? ""),
      name: String(r.name ?? r.key ?? ""),
      percent: num(r.percent) ?? 0,
      percentOfLimit: num(r.percent_of_limit),
    }))
    .filter((r) => r.name);

  return {
    fiveHour: fiveValid ? num(row.window_5h_percent) : null,
    weekly: weekValid ? num(row.window_1w_percent) : null,
    updatedAt: new Date(t),
    fromClaude,
    fiveHourResetsAt: fiveReset,
    weeklyResetsAt: weekReset,
    weekStartedAt: date(details.breakdown?.window_started_at) ?? (weekReset ? new Date(weekReset.getTime() - WEEK_MS) : null),
    limits,
    breakdown: weekValid ? breakdown : [],
    extraUsageEnabled: details.extra_usage ? !!details.extra_usage.enabled : null,
    loginExpiredAt: loginExpiredAt(row),
    subscription: parseSubscription(details),
  };
}

/**
 * Where the weekly limit lands at reset if usage keeps its pace so far this
 * week, and when it would reach 100% (null if it wouldn't before the reset).
 */
export function weeklyPace(view: RateLimitView, now = Date.now()): { projected: number; fullAt: Date | null } | null {
  if (view.weekly == null || !view.weekStartedAt || !view.weeklyResetsAt) return null;
  const start = view.weekStartedAt.getTime();
  const end = view.weeklyResetsAt.getTime();
  const at = view.updatedAt?.getTime() ?? now;
  const elapsed = at - start;
  if (elapsed <= 60 * 60 * 1000 || end <= start) return null; // too early to say
  const ratePerMs = view.weekly / elapsed;
  const projected = ratePerMs * (end - start);
  const msTo100 = (100 - view.weekly) / ratePerMs;
  const fullAt = view.weekly >= 100 ? new Date(at) : at + msTo100 < end ? new Date(at + msTo100) : null;
  return { projected, fullAt };
}

export function ago(date: Date, now = Date.now()): string {
  const min = Math.max(0, Math.round((now - date.getTime()) / 60000));
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  const h = Math.round(min / 60);
  if (h < 48) return `${h} h ago`;
  return `${Math.round(h / 24)} days ago`;
}

/** "at 03:50" today, "tomorrow 18:00", or "Sat 18:00", in the browser's time zone. */
export function resetLabel(d: Date, now = new Date()): string {
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diffDays = Math.round((day(d) - day(now)) / 86_400_000);
  if (diffDays === 0) return `at ${time}`;
  if (diffDays === 1) return `tomorrow ${time}`;
  return `${d.toLocaleDateString([], { weekday: "short" })} ${time}`;
}
