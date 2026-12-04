export interface StatusDisplay {
  color: string;
  label: string;
}

/** Interval assumed when the agent has not reported one (older agents, hooks only). */
const DEFAULT_INTERVAL_MIN = 15;

/**
 * How long a machine can go without syncing and still count as "Online".
 *
 * The daemon syncs every `interval` minutes (15 by default, 60 when hooks are
 * on), so a fixed 15-minute threshold made healthy machines flicker to "Idle"
 * between cycles. Allow two missed cycles, never less than 30 minutes.
 */
export function onlineThresholdMinutes(intervalMinutes?: number | null): number {
  const interval = intervalMinutes && intervalMinutes > 0 ? intervalMinutes : DEFAULT_INTERVAL_MIN;
  return Math.max(30, interval * 2 + 5);
}

export function getStatusDisplay(
  lastSync: string | null | undefined,
  isActive?: boolean,
  intervalMinutes?: number | null,
): StatusDisplay {
  if (isActive === false) {
    return { color: "bg-slate-600", label: "Disabled" };
  }
  if (!lastSync) {
    return { color: "bg-slate-600", label: "Never synced" };
  }
  const t = new Date(lastSync).getTime();
  if (Number.isNaN(t)) {
    return { color: "bg-slate-600", label: "Unknown" };
  }
  const diffMin = (Date.now() - t) / 60000;
  if (diffMin < onlineThresholdMinutes(intervalMinutes)) return { color: "bg-emerald-400", label: "Online" };
  if (diffMin < 1440) return { color: "bg-amber-400", label: "Idle" };
  return { color: "bg-rose-400", label: "Offline" };
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * Local "YYYY-MM-DD HH:MM:SS" for an ISO timestamp. Slicing the ISO string (what
 * the pages did before) showed UTC time; a bare DATE is returned unchanged.
 */
export function formatDateTime(value: string | null | undefined): string | null {
  if (!value) return null;
  if (/^\d{4}-\d{2}-\d{2}$/.test(value)) return value;
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
    `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
  );
}

/** "just now", "5m ago", "3h ago", "2d ago". */
export function formatRelative(value: string | null | undefined): string | null {
  if (!value) return null;
  const t = new Date(value).getTime();
  if (Number.isNaN(t)) return null;
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
}
