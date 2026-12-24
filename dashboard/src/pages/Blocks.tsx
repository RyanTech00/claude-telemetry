import { useState, useEffect, useMemo } from "react";
import { fetchBlocks, type BlockRow } from "../lib/api";
import { resetLabel } from "../lib/rateLimits";
import { useLatestRateLimit } from "../hooks/useLatestRateLimit";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { ModelBadge } from "../components/ModelBadge";
import { activeBlockView } from "../lib/blocks";
import { formatTokens, daysAgo, today } from "../lib/dateUtils";
import { EmptyState } from "../components/EmptyState";
import { EmptyTimeline } from "../components/illustrations/EmptyTimeline";

function StatusBadge({ isActive, isGap }: { isActive: boolean; isGap: boolean }) {
  if (isActive) return <span className="rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-medium text-emerald-400">Active</span>;
  if (isGap) return <span className="rounded bg-slate-500/20 px-1.5 py-0.5 text-[10px] font-medium text-slate-400">Gap</span>;
  return <span className="rounded bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-400">Done</span>;
}

function formatTime(iso: string): string {
  try {
    const d = new Date(iso);
    return d.toLocaleString("en-GB", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
  } catch {
    return iso.slice(0, 16);
  }
}

function rangeToDate(r: string) {
  const days = r === "3d" ? 3 : r === "7d" ? 7 : r === "30d" ? 30 : 7;
  return { start: daysAgo(days - 1), end: today() };
}

export function Blocks() {
  const { machineId, machines } = useMachineFilter();
  const [blocks, setBlocks] = useState<BlockRow[]>([]);
  const [loading, setLoading] = useState(true);
  const [range, setRange] = useState("7d");
  // Claude's own 5-hour session, when the agent has it: how much is used and when it resets.
  const { view: limitsView } = useLatestRateLimit(machineId);
  const sessionResetsAt = useMemo(() => {
    const r = limitsView?.fromClaude ? limitsView.fiveHourResetsAt : null;
    return r && r.getTime() > Date.now() ? r : null;
  }, [limitsView]);
  const sessionPct = sessionResetsAt ? (limitsView?.fiveHour ?? null) : null;
  const dateRange = useMemo(() => rangeToDate(range), [range]);

  const machineNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const m of machines) map.set(m.id, m.name);
    return map;
  }, [machines]);

  useEffect(() => {
    setLoading(true);
    fetchBlocks({
      machineId,
      startDate: dateRange.start,
      endDate: dateRange.end,
    })
      .then(setBlocks)
      .catch((e) => { console.warn("Blocks fetch failed:", e.message); })
      .finally(() => setLoading(false));
  }, [machineId, dateRange.start, dateRange.end]);

  const activeBlocks = blocks.filter((b) => b.is_active && !b.is_gap);
  const recentBlocks = blocks.filter((b) => !b.is_gap);

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">5-Hour Blocks</h2>
          <p className="text-xs text-slate-500">
            Your Claude Code usage in the 5-hour windows Claude counts it in. A window opens with your first message.
          </p>
        </div>
        <div className="flex items-center gap-1 rounded-lg border border-white/[0.06] bg-white/[0.02] p-1">
          {["3d", "7d", "30d"].map((v) => (
            <button
              key={v}
              onClick={() => setRange(v)}
              className={`rounded-md px-3 py-1 text-xs font-medium transition-colors ${
                range === v
                  ? "bg-white/[0.08] text-white"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              {v}
            </button>
          ))}
        </div>
      </div>

      {loading && (
        <div className="flex items-center gap-2 text-xs text-slate-500">
          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
          Loading...
        </div>
      )}

      {/* How much of the limit is used: one for the whole account */}
      {sessionResetsAt && sessionPct != null && (
        <div className="card p-5">
          <div className="flex items-baseline justify-between gap-3">
            <h3 className="text-sm font-medium text-white">5-hour limit</h3>
            <p className="text-xs text-slate-400">
              Resets {resetLabel(sessionResetsAt)}
              <span className="ml-3 font-mono text-lg font-semibold tabular-nums text-white">{Math.round(sessionPct)}% used</span>
            </p>
          </div>
          <div className="mt-2 h-3 overflow-hidden rounded-full bg-white/[0.06]">
            <div
              className={`h-3 rounded-full ${sessionPct >= 90 ? "bg-rose-500" : sessionPct >= 75 ? "bg-amber-500" : "bg-sky-500"}`}
              style={{ width: `${Math.min(100, sessionPct)}%` }}
            />
          </div>
          <p className="mt-2 text-[11px] text-slate-500">
            The same number as in the Claude app. It's one limit for your account, shared by all your computers and the app.
          </p>
        </div>
      )}

      {/* What each computer did in the current window */}
      {activeBlocks.length > 0 && (
        <div className="space-y-3">
          {activeBlocks.map((ab) => {
            const v = activeBlockView(ab, sessionResetsAt);
            const name = machineNameMap.get(ab.machine_id) || ab.machine_id.slice(0, 8);
            const stats = [
              { label: "Used so far", value: `$${ab.cost_usd.toFixed(2)}`, sub: `${formatTokens(ab.total_tokens)} tokens` },
              { label: "Pace", value: `${formatTokens(v.tokensPerMinute)}/min`, sub: "tokens, on average" },
              { label: "By the end, at this pace", value: `$${v.projectedCost.toFixed(2)}`, sub: `${formatTokens(v.projectedTokens)} tokens` },
              {
                label: "Time left",
                value: `${Math.floor(v.remainingMinutes / 60)}h ${v.remainingMinutes % 60}m`,
                sub: `${v.fromClaude ? "Claude resets" : "about"} ${resetLabel(v.end)}`,
              },
            ];
            return (
              <div key={ab.id} className="rounded-xl border border-emerald-500/20 bg-emerald-500/5 p-5">
                <div className="mb-3 flex items-center justify-between gap-3">
                  <div className="flex items-center gap-2">
                    <h3 className="text-sm font-semibold text-emerald-400">Current window</h3>
                    <span className="rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-medium text-emerald-300">{name}</span>
                  </div>
                  <span className="text-xs text-slate-400">Started {formatTime(v.start.toISOString())}</span>
                </div>
                <div className="grid grid-cols-2 gap-4 text-xs sm:grid-cols-4">
                  {stats.map((s) => (
                    <div key={s.label}>
                      <p className="text-slate-500">{s.label}</p>
                      <p className="font-mono font-medium text-white">{s.value}</p>
                      <p className="text-[10px] text-slate-500">{s.sub}</p>
                    </div>
                  ))}
                </div>
                <div className="mt-3 h-1.5 overflow-hidden rounded-full bg-white/[0.06]">
                  <div className="h-1.5 rounded-full bg-slate-500" style={{ width: `${v.elapsedPct}%` }} />
                </div>
                <p className="mt-1 text-[10px] text-slate-500">
                  {Math.round(v.elapsedPct)}% of the 5 hours has passed. Costs are what this would be at API prices, not what you pay.
                </p>
              </div>
            );
          })}
        </div>
      )}

      {/* Timeline visual */}
      {recentBlocks.length > 0 && (
        <div className="card p-4">
          <h3 className="text-sm font-medium">Recent windows</h3>
          <p className="mb-3 text-xs text-slate-500">The longer the bar, the more that window would have cost at API prices. Newest first.</p>
          <div className="space-y-1">
            {recentBlocks.slice(0, 20).map((b) => {
              const maxCost = Math.max(...recentBlocks.map((x) => x.cost_usd), 1);
              const widthPct = Math.max(4, (b.cost_usd / maxCost) * 100);
              return (
                <div key={b.id} className="flex items-center gap-2" title={`$${b.cost_usd.toFixed(2)} | ${formatTokens(b.total_tokens)} tokens`}>
                  <span className="w-28 text-[10px] font-mono text-slate-500 shrink-0">
                    {formatTime(b.block_start)}
                  </span>
                  <div className="flex-1">
                    <div
                      className={`h-4 rounded ${
                        b.is_active ? "bg-emerald-500/60" : "bg-sky-500/40"
                      }`}
                      style={{ width: `${widthPct}%` }}
                    />
                  </div>
                  <span className="w-16 text-right text-[10px] font-mono text-slate-400">
                    ${b.cost_usd.toFixed(2)}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Blocks table */}
      <div className="card overflow-hidden">
        <div className="overflow-x-auto">
          <table className="w-full text-xs">
            <thead>
              <tr className="border-b border-white/[0.06] text-slate-500">
                <th className="px-3 py-2 text-left font-medium">Start</th>
                <th className="px-3 py-2 text-left font-medium">Status</th>
                <th className="px-3 py-2 text-right font-medium">Duration</th>
                <th className="px-3 py-2 text-right font-medium">Tokens</th>
                <th className="px-3 py-2 text-right font-medium">Cost</th>
                <th className="px-3 py-2 text-left font-medium">Models</th>
                <th className="px-3 py-2 text-left font-medium">Machine</th>
              </tr>
            </thead>
            <tbody>
              {blocks.filter((b) => !b.is_gap).map((b) => (
                <tr
                  key={b.id}
                  className={`border-b border-white/[0.03] hover:bg-white/[0.02] ${
                    b.is_active ? "bg-emerald-500/5" : ""
                  }`}
                >
                  <td className="px-3 py-2 font-mono">{formatTime(b.block_start)}</td>
                  <td className="px-3 py-2"><StatusBadge isActive={b.is_active} isGap={b.is_gap} /></td>
                  <td className="px-3 py-2 text-right font-mono text-slate-400">
                    {b.duration_minutes > 0 ? `${Math.floor(b.duration_minutes / 60)}h ${b.duration_minutes % 60}m` : "—"}
                  </td>
                  <td className="px-3 py-2 text-right font-mono text-slate-400">
                    {formatTokens(b.total_tokens)}
                  </td>
                  <td className="px-3 py-2 text-right font-mono font-medium">
                    ${b.cost_usd.toFixed(2)}
                  </td>
                  <td className="px-3 py-2">
                    <div className="flex gap-1 flex-wrap">
                      {b.models.map((m) => <ModelBadge key={m} model={m} />)}
                    </div>
                  </td>
                  <td className="px-3 py-2 text-slate-400 truncate max-w-[100px]">
                    {machineNameMap.get(b.machine_id) || b.machine_id.slice(0, 8)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        {blocks.filter((b) => !b.is_gap).length === 0 && !loading && (
          <EmptyState
            illustration={<EmptyTimeline />}
            title="No billing blocks yet"
            description="Start a Claude Code session to see your 5-hour billing blocks."
          />
        )}
      </div>
    </div>
  );
}
