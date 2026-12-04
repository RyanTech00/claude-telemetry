import { useEffect, useMemo, useRef, useState } from "react";
import { fetchRateLimits } from "../lib/api";
import { rateLimitView, readingTime, type RateLimitView } from "../lib/rateLimits";

/** How often an open, visible page asks for the latest reading. */
export const REFRESH_MS = 60_000;
/** Readings looked at to pick the most recent one across machines. */
const CANDIDATES = "10";

type Row = Record<string, unknown>;

/** What makes two readings different for the page: the row, and when it was last confirmed. */
export function rowKey(row: Row | null | undefined): string {
  if (!row) return "";
  const checked = (row.details as { checked_at?: unknown } | null | undefined)?.checked_at;
  return `${String(row.id ?? "")}|${String(row.timestamp ?? "")}|${String(checked ?? "")}`;
}

/**
 * The newest reading among these, by when it was last confirmed: a machine whose
 * agent keeps checking can hold an older row that is more recent than another
 * machine's last write. The limits are the account's, so the freshest one wins.
 */
export function pickLatest(rows: Row[]): Row | null {
  let best: Row | null = null;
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

/** The earliest reset time in a view that is still ahead, so the view can be redrawn when it passes. */
function nextReset(view: RateLimitView, now: number): number | null {
  const times = [view.fiveHourResetsAt, view.weeklyResetsAt, ...view.limits.map((l) => l.resetsAt)]
    .map((d) => d?.getTime())
    .filter((t): t is number => t != null && t > now);
  return times.length ? Math.min(...times) : null;
}

/**
 * The latest plan limits reading, kept fresh in place: every REFRESH_MS while the
 * tab is visible, and at once when it comes back into view. The page never reloads
 * and shows no spinner on a refresh; nothing re-renders unless the reading changed
 * (or one of its windows just reset). A failed refresh keeps what is on screen.
 */
export function useLatestRateLimit(machineId?: string): {
  view: RateLimitView | null;
  loaded: boolean;
  /** Changes whenever a new or newly confirmed reading arrives. */
  key: string;
} {
  const [row, setRow] = useState<Row | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const keyRef = useRef("");

  useEffect(() => {
    let cancelled = false;
    let busy = false;
    let lastAt = 0;

    const load = () => {
      if (busy || cancelled) return;
      busy = true;
      lastAt = Date.now();
      fetchRateLimits(machineId, CANDIDATES)
        .then((data) => {
          if (cancelled || !Array.isArray(data)) return;
          const latest = pickLatest(data as Row[]);
          const k = rowKey(latest);
          if (k !== keyRef.current) {
            keyRef.current = k;
            setRow(latest);
            setNow(Date.now());
          }
        })
        .catch((e: Error) => {
          if (!cancelled) console.warn("Rate limits unavailable:", e.message);
        })
        .finally(() => {
          busy = false;
          if (!cancelled) setLoaded(true);
        });
    };

    keyRef.current = "";
    load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") load();
    }, REFRESH_MS);
    const onVisible = () => {
      if (document.visibilityState === "visible" && Date.now() - lastAt > 5_000) load();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [machineId]);

  const view = useMemo(() => (row ? rateLimitView(row, now) : null), [row, now]);

  // A window that resets while the page is open stops counting right then.
  useEffect(() => {
    if (!view) return;
    const at = nextReset(view, now);
    if (at == null || at - now > 2 ** 31 - 1) return;
    const timer = window.setTimeout(() => setNow(Date.now()), at - now + 500);
    return () => window.clearTimeout(timer);
  }, [view, now]);

  return { view, loaded, key: rowKey(row) };
}
