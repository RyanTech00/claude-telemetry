import { useCallback, useEffect, useState } from "react";
import {
  fetchRetention,
  runRetentionNow,
  updateRetention,
  type RetentionInfo,
  type RetentionSettings,
} from "../lib/api";
import { formatDateTime } from "../lib/machineStatus";

/** Supabase free tier database limit. */
const FREE_TIER_BYTES = 500 * 1024 * 1024;

type DayField =
  | "sync_log_days"
  | "rate_limits_raw_days"
  | "rate_limits_days"
  | "gap_blocks_days"
  | "notifications_days"
  | "blocks_days"
  | "sessions_days";

const FIELDS: Array<{ key: DayField; label: string; hint: string; min: number }> = [
  { key: "sync_log_days", label: "Sync log", hint: "Delete after", min: 1 },
  { key: "rate_limits_raw_days", label: "Rate limit snapshots", hint: "Compact to 1 per hour after", min: 1 },
  { key: "rate_limits_days", label: "Rate limit history", hint: "Delete after", min: 1 },
  { key: "gap_blocks_days", label: "Idle 5h blocks (gaps)", hint: "Delete after", min: 1 },
  { key: "notifications_days", label: "Notification history", hint: "Delete after", min: 1 },
  { key: "blocks_days", label: "5h blocks", hint: "Delete after", min: 30 },
  { key: "sessions_days", label: "Sessions", hint: "Delete after", min: 30 },
];

function fmtBytes(n: number): string {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(2)} GB`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(1)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${n} B`;
}

function summarize(result: Record<string, unknown> | null): string {
  if (!result) return "";
  if (result.skipped) return `skipped (${String(result.skipped).replace("_", " ")})`;
  const parts = Object.entries(result)
    .filter(([k, v]) => k !== "ran_at" && typeof v === "number" && v > 0)
    .map(([k, v]) => `${(v as number).toLocaleString()} ${k.replace(/_/g, " ")}`);
  return parts.length ? parts.join(", ") : "nothing to clean up";
}

export function RetentionSection() {
  const [info, setInfo] = useState<RetentionInfo | null>(null);
  const [form, setForm] = useState<Record<DayField, string>>({} as Record<DayField, string>);
  const [enabled, setEnabled] = useState(true);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    fetchRetention()
      .then((data) => {
        setInfo(data);
        if (data.settings) {
          setEnabled(data.settings.enabled);
          const f = {} as Record<DayField, string>;
          for (const { key } of FIELDS) {
            const v = data.settings[key];
            f[key] = v === null || v === undefined ? "" : String(v);
          }
          setForm(f);
        }
      })
      .catch((e: Error) => setError(e.message));
  }, []);

  useEffect(load, [load]);

  const save = async () => {
    setError(null);
    setMessage(null);
    const patch: Partial<RetentionSettings> = { enabled };
    for (const { key, label, min } of FIELDS) {
      const raw = (form[key] ?? "").trim();
      if (raw === "") {
        patch[key] = null;
        continue;
      }
      const n = Number(raw);
      if (!Number.isInteger(n) || n < min) {
        setError(`${label}: enter a whole number of days ≥ ${min}, or leave empty to keep forever.`);
        return;
      }
      patch[key] = n;
    }
    setBusy(true);
    try {
      await updateRetention(patch);
      setMessage("Retention policy saved.");
      load();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const runNow = async () => {
    setError(null);
    setMessage(null);
    setBusy(true);
    try {
      const result = await runRetentionNow();
      setMessage(`Cleanup done: ${summarize(result)}.`);
      load();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const storage = info?.storage;
  const used = storage?.database_bytes ?? 0;
  const usedPct = Math.min(100, (used / FREE_TIER_BYTES) * 100);
  const barColor = usedPct > 80 ? "bg-rose-500" : usedPct > 60 ? "bg-amber-500" : "bg-emerald-500";

  return (
    <div className="rounded-xl border border-white/[0.06] bg-white/[0.02] p-4">
      <h3 className="mb-1 text-sm font-medium">Data Retention</h3>
      <p className="mb-4 text-[11px] text-slate-500">
        Keeps the database inside the Supabase free tier. Daily usage and effort totals are
        never deleted, so every chart and cost figure keeps its full history.
      </p>

      {info?.migration_required && (
        <p className="rounded-lg border border-amber-500/20 bg-amber-500/5 p-3 text-xs text-amber-300">
          Apply <code className="font-mono">supabase/migrations/007_retention_and_fixes.sql</code> to
          enable data retention.
        </p>
      )}

      {storage && (
        <div className="mb-4">
          <div className="mb-1 flex items-baseline justify-between text-xs">
            <span className="text-slate-400">Database size</span>
            <span className="font-mono">
              {fmtBytes(used)} <span className="text-slate-500">/ 500 MB free tier</span>
            </span>
          </div>
          <div className="h-2 rounded-full bg-white/[0.04]">
            <div className={`h-2 rounded-full ${barColor}`} style={{ width: `${Math.max(1, usedPct)}%` }} />
          </div>
          <div className="mt-2 grid grid-cols-2 gap-x-6 gap-y-0.5 sm:grid-cols-3">
            {storage.tables.slice(0, 6).map((t) => (
              <div key={t.table_name} className="flex justify-between text-[10px]">
                <span className="truncate text-slate-500">{t.table_name}</span>
                <span className="ml-2 font-mono text-slate-400">{fmtBytes(t.total_bytes)}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {info?.settings && (
        <>
          <label className="mb-3 flex cursor-pointer items-center gap-2 text-xs">
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => setEnabled(e.target.checked)}
              className="accent-sky-500"
            />
            <span className="text-slate-300">Run automatically once a day</span>
          </label>

          <div className="space-y-2">
            {FIELDS.map(({ key, label, hint, min }) => (
              <div key={key} className="flex items-center gap-3">
                <span className="flex-1 text-xs">{label}</span>
                <span className="text-[10px] text-slate-500">{hint}</span>
                <input
                  type="number"
                  min={min}
                  step={1}
                  value={form[key] ?? ""}
                  onChange={(e) => setForm((f) => ({ ...f, [key]: e.target.value }))}
                  placeholder="forever"
                  aria-label={`${label}: ${hint}`}
                  className="w-20 rounded border border-white/[0.06] bg-white/[0.02] px-2 py-1 text-right text-xs font-mono outline-none placeholder:text-slate-600 focus:border-sky-500/50"
                />
                <span className="w-6 text-[10px] text-slate-600">days</span>
              </div>
            ))}
          </div>

          <div className="mt-4 flex flex-wrap items-center gap-2">
            <button
              onClick={save}
              disabled={busy}
              className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600 disabled:opacity-50"
            >
              Save Policy
            </button>
            <button
              onClick={runNow}
              disabled={busy}
              className="rounded-lg border border-white/[0.06] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04] disabled:opacity-50"
            >
              Run cleanup now
            </button>
            <span className="text-[10px] text-slate-500">
              Last run:{" "}
              {info.settings.last_run_at
                ? `${formatDateTime(info.settings.last_run_at)} — ${summarize(info.settings.last_result)}`
                : "never"}
            </span>
          </div>
          <p className="mt-2 text-[10px] text-slate-600">
            Leave a field empty to keep that data forever. Sessions and 5h blocks are kept
            forever unless you set a limit.
          </p>
        </>
      )}

      {message && <p className="mt-3 text-xs text-emerald-400">{message}</p>}
      {error && <p className="mt-3 text-xs text-rose-400">{error}</p>}
    </div>
  );
}
