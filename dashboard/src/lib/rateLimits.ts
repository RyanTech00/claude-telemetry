// Plan rate limits (5-hour and weekly windows) come from the agent's last
// status-line snapshot. A snapshot only tells you the usage at that moment:
// once its window has rolled over, the number no longer means anything.

const FIVE_HOURS_MS = 5 * 60 * 60 * 1000;
const WEEK_MS = 7 * 24 * 60 * 60 * 1000;

export interface RateLimitView {
  /** null when there is no snapshot inside the current window */
  fiveHour: number | null;
  weekly: number | null;
  updatedAt: Date | null;
}

export function rateLimitView(row: Record<string, unknown> | undefined, now = Date.now()): RateLimitView {
  if (!row) return { fiveHour: null, weekly: null, updatedAt: null };
  const t = typeof row.timestamp === "string" ? Date.parse(row.timestamp) : NaN;
  if (Number.isNaN(t)) return { fiveHour: null, weekly: null, updatedAt: null };
  const age = now - t;
  const num = (v: unknown) => (v == null || Number.isNaN(Number(v)) ? null : Number(v));
  return {
    fiveHour: age < FIVE_HOURS_MS ? num(row.window_5h_percent) : null,
    weekly: age < WEEK_MS ? num(row.window_1w_percent) : null,
    updatedAt: new Date(t),
  };
}

export function ago(date: Date, now = Date.now()): string {
  const min = Math.max(0, Math.round((now - date.getTime()) / 60000));
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  const h = Math.round(min / 60);
  if (h < 48) return `${h} h ago`;
  return `${Math.round(h / 24)} days ago`;
}
