import { useEffect, useMemo, useState } from "react";
import { CartesianGrid, Legend, Line, LineChart, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { fetchRateLimits } from "../lib/api";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { rateLimitView, resetLabel, weeklyPace, type RateLimitView } from "../lib/rateLimits";
import { PlanLimits } from "../components/PlanLimits";
import { SubscriptionCard } from "../components/Subscription";
import { AXIS_TICK, ChartTooltip, GRID_STROKE } from "../components/charts/chartTheme";

const RANGES = { "24h": 1, "3d": 3, "7d": 7, "30d": 30 } as const;
type Range = keyof typeof RANGES;

interface Point {
  t: number;
  label: string;
  session: number | null;
  weekly: number | null;
}

export function Limits() {
  const { machineId } = useMachineFilter();
  const [range, setRange] = useState<Range>("7d");
  const [rows, setRows] = useState<Array<Record<string, unknown>>>([]);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    setLoading(true);
    const since = new Date(Date.now() - RANGES[range] * 86_400_000).toISOString();
    fetchRateLimits(machineId, "5000", since)
      .then((d) => setRows(d as Array<Record<string, unknown>>))
      .catch(() => setRows([]))
      .finally(() => setLoading(false));
  }, [machineId, range]);

  // The newest reading, even if it is older than the chart's range.
  const [latest, setLatest] = useState<RateLimitView | null>(null);
  useEffect(() => {
    fetchRateLimits(machineId, "1")
      .then((d) => {
        const arr = d as Array<Record<string, unknown>>;
        setLatest(arr.length ? rateLimitView(arr[0]) : null);
      })
      .catch(() => setLatest(null));
  }, [machineId]);

  const points: Point[] = useMemo(
    () =>
      rows
        .map((r) => {
          const t = Date.parse(String(r.timestamp));
          const d = new Date(t);
          return {
            t,
            label: `${d.toLocaleDateString([], { day: "2-digit", month: "short" })} ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`,
            session: r.window_5h_percent == null ? null : Number(r.window_5h_percent),
            weekly: r.window_1w_percent == null ? null : Number(r.window_1w_percent),
          };
        })
        .filter((p) => !Number.isNaN(p.t))
        .sort((a, b) => a.t - b.t),
    [rows],
  );

  const pace = latest ? weeklyPace(latest) : null;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">Plan Limits</h2>
          <p className="text-xs text-slate-500">Your Claude plan's session and weekly limits, as the Claude app shows them, over time.</p>
        </div>
        <div className="flex rounded-lg border border-white/[0.06] p-0.5">
          {(Object.keys(RANGES) as Range[]).map((r) => (
            <button
              key={r}
              onClick={() => setRange(r)}
              className={`rounded-md px-3 py-1 text-xs ${range === r ? "bg-white/[0.08] text-white" : "text-slate-500 hover:text-slate-300"}`}
            >
              {r}
            </button>
          ))}
        </div>
      </div>

      <div className="grid gap-4 lg:grid-cols-3">
        <div className="lg:col-span-2">
          {latest?.updatedAt ? (
            <PlanLimits view={latest} showSubscription={false} />
          ) : (
            <div className="card p-5 text-xs text-slate-500">
              No readings yet. Log in to Claude Code once (<code>claude</code>, then <code>/login</code>) on a machine with the agent,
              or run <code>cc-telemetry setup-statusline</code>.
            </div>
          )}
        </div>

        <div className="space-y-4">
        <SubscriptionCard sub={latest?.subscription ?? null} />
        <div className="card p-5">
          <h3 className="text-sm font-medium text-white">Weekly pace</h3>
          {pace && latest?.weeklyResetsAt ? (
            <div className="mt-3 space-y-3 text-xs">
              <div>
                <p className="text-slate-500">At this pace, by the reset ({resetLabel(latest.weeklyResetsAt)})</p>
                <p className={`mt-1 font-mono text-2xl font-semibold tabular-nums ${pace.projected >= 100 ? "text-rose-400" : pace.projected >= 85 ? "text-amber-400" : "text-emerald-400"}`}>
                  {Math.round(pace.projected)}%
                </p>
              </div>
              <p className="text-slate-400">
                {pace.fullAt
                  ? `You would hit the weekly limit ${resetLabel(pace.fullAt)}, before it resets.`
                  : "You should stay under the weekly limit until it resets."}
              </p>
              <p className="text-[11px] text-slate-600">
                Based on {Math.round(latest.weekly ?? 0)}% used since the week started; the pace changes as you work.
              </p>
            </div>
          ) : (
            <p className="mt-3 text-xs text-slate-500">Needs a current weekly reading from Claude (with its reset time).</p>
          )}
        </div>
        </div>
      </div>

      <div className="card p-5">
        <div className="mb-3 flex items-baseline justify-between">
          <h3 className="text-sm font-medium text-white">History</h3>
          <span className="text-[11px] text-slate-500">{loading ? "Loading…" : `${points.length} readings`}</span>
        </div>
        {points.length > 1 ? (
          <ResponsiveContainer width="100%" height={280}>
            <LineChart data={points} margin={{ top: 8, right: 8, left: 0, bottom: 0 }}>
              <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
              <XAxis dataKey="label" tick={AXIS_TICK} axisLine={false} tickLine={false} minTickGap={40} />
              <YAxis domain={[0, 100]} tick={AXIS_TICK} width={40} tickFormatter={(v: number) => `${v}%`} axisLine={false} tickLine={false} />
              <ReferenceLine y={100} stroke="rgb(244 63 94 / 0.5)" strokeDasharray="4 4" />
              <Tooltip content={<ChartTooltip format={(v) => `${v.toFixed(1)}%`} />} />
              <Legend wrapperStyle={{ fontSize: 11 }} />
              <Line type="stepAfter" dataKey="session" name="Session (5h)" stroke="#38bdf8" strokeWidth={2} dot={false} connectNulls />
              <Line type="monotone" dataKey="weekly" name="Weekly · all models" stroke="#f59e0b" strokeWidth={2} dot={false} connectNulls />
            </LineChart>
          </ResponsiveContainer>
        ) : (
          <p className="py-10 text-center text-xs text-slate-500">
            {loading ? "Loading…" : "Not enough readings in this range yet. Each sync adds one."}
          </p>
        )}
      </div>
    </div>
  );
}
