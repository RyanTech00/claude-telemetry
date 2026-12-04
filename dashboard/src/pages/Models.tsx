import { useState, useMemo } from "react";
import { rangeToDate, formatTokens } from "../lib/dateUtils";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import { EffortBreakdown } from "../components/charts/EffortBreakdown";
import { useModelUsage } from "../hooks/useModelUsage";
import { byFamily, familyCostByDate, modelsByFamily } from "../lib/models";
import { ChartTooltip, AXIS_TICK, GRID_STROKE } from "../components/charts/chartTheme";
import { AreaChart, Area, XAxis, YAxis, CartesianGrid, Tooltip, ResponsiveContainer, Legend } from "recharts";

export function Models() {
  const [range, setRange] = useState("30d");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { rows, exact, loading } = useModelUsage(dateRange);

  const families = useMemo(() => byFamily(rows).filter((f) => f.cost > 0), [rows]);
  const grouped = useMemo(() => modelsByFamily(rows).filter((g) => g.family.cost > 0), [rows]);
  const totalCost = families.reduce((s, f) => s + f.cost, 0);

  // Share of each family per day, in percent.
  const mixData = useMemo(
    () =>
      familyCostByDate(rows).map((row) => {
        const dayTotal = families.reduce((s, f) => s + ((row[f.family] as number) ?? 0), 0);
        const out: Record<string, number | string> = { date: row.date };
        for (const f of families) out[f.family] = dayTotal > 0 ? (((row[f.family] as number) ?? 0) / dayTotal) * 100 : 0;
        return out;
      }),
    [rows, families],
  );

  // Savings hint: when the Opus family dominates, estimate moving half of it to Sonnet (~1/5 the price).
  const opus = families.find((f) => f.family === "opus");
  const showSavingsAlert = opus != null && opus.share > 0.8;
  const activeDays = mixData.length || 1;
  const weeklySavings = opus ? ((opus.cost * 0.5 * 0.8) / activeDays) * 7 : 0;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">Models</h2>
          <p className="text-xs text-slate-500">Every Claude family and version you used, detected from your data.</p>
        </div>
        <DateRangePicker value={range} onChange={setRange} />
      </div>

      {loading && (
        <div className="flex items-center gap-2 text-xs text-slate-500">
          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
          Loading...
        </div>
      )}

      {!exact && !loading && (
        <div className="card border-amber-500/20 p-3 text-xs text-amber-400">
          Showing only Opus / Sonnet / Haiku totals. Apply migration 007 to see every model and version.
        </div>
      )}

      {/* One card per family */}
      <div className="grid grid-cols-2 gap-4 md:grid-cols-3 xl:grid-cols-4">
        {families.map((f) => (
          <div key={f.family} className="card relative overflow-hidden p-4">
            <span className="absolute inset-x-0 top-0 h-0.5" style={{ backgroundColor: f.color }} />
            <div className="flex items-center gap-2">
              <span className="h-2 w-2 rounded-full" style={{ backgroundColor: f.color }} />
              <p className="text-xs font-medium" style={{ color: f.color }}>
                {f.label}
              </p>
              <span className="ml-auto font-mono text-[11px] text-slate-500">{(f.share * 100).toFixed(0)}%</span>
            </div>
            <p className="mt-2 font-mono text-2xl font-semibold tabular-nums text-white">${f.cost.toFixed(2)}</p>
            <p className="mt-1 text-xs text-slate-500">{formatTokens(f.tokens)} tokens</p>
            <div className="mt-3 h-1 overflow-hidden rounded-full bg-white/[0.06]">
              <div className="h-1 rounded-full" style={{ width: `${f.share * 100}%`, backgroundColor: f.color }} />
            </div>
          </div>
        ))}
        {!loading && families.length === 0 && <p className="text-sm text-slate-500">No usage in this period.</p>}
      </div>

      {showSavingsAlert && opus && (
        <div className="card border-amber-500/20 p-4">
          <h3 className="text-sm font-medium text-amber-400">Model Optimization Opportunity</h3>
          <p className="mt-1 text-xs text-slate-400">
            Opus accounts for {(opus.share * 100).toFixed(0)}% of your costs. If half of those tasks ran on Sonnet, you
            could save about{" "}
            <span className="font-mono font-medium text-amber-400">${weeklySavings.toFixed(2)}/week</span>. Use{" "}
            <code className="text-amber-300">/model sonnet</code> for routine tasks.
          </p>
        </div>
      )}

      <div className="grid gap-4 xl:grid-cols-5">
        {/* Mix over time */}
        <div className="card p-5 xl:col-span-3">
          <h3 className="card-title mb-4">Model Mix Over Time</h3>
          <ResponsiveContainer width="100%" height={300}>
            <AreaChart data={mixData} margin={{ top: 4, right: 8, left: 0, bottom: 0 }}>
              <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
              <XAxis
                dataKey="date"
                tick={AXIS_TICK}
                tickFormatter={(v: string) => v.slice(5)}
                axisLine={false}
                tickLine={false}
                minTickGap={12}
              />
              <YAxis
                tick={AXIS_TICK}
                width={44}
                ticks={[0, 25, 50, 75, 100]}
                tickFormatter={(v: number) => `${Math.round(v)}%`}
                domain={[0, 100]}
                allowDataOverflow
                axisLine={false}
                tickLine={false}
              />
              <Tooltip content={<ChartTooltip format={(v) => `${v.toFixed(1)}%`} />} />
              <Legend wrapperStyle={{ fontSize: 11, paddingTop: 8 }} iconType="circle" iconSize={8} />
              {families.map((f) => (
                <Area
                  key={f.family}
                  type="monotone"
                  dataKey={f.family}
                  name={f.label}
                  stackId="1"
                  stroke={f.color}
                  fill={f.color}
                  fillOpacity={0.55}
                />
              ))}
            </AreaChart>
          </ResponsiveContainer>
        </div>

        {/* Per-version table */}
        <div className="card p-5 xl:col-span-2">
          <h3 className="card-title mb-3">By Version</h3>
          <div className="max-h-[320px] overflow-y-auto pr-1">
            <table className="w-full text-xs">
              <thead>
                <tr className="text-left text-[11px] uppercase tracking-wider text-slate-500">
                  <th className="pb-2 font-medium">Model</th>
                  <th className="pb-2 text-right font-medium">Tokens</th>
                  <th className="pb-2 text-right font-medium">Cost</th>
                  <th className="pb-2 text-right font-medium">Share</th>
                </tr>
              </thead>
              <tbody>
                {grouped.map((g) =>
                  g.models
                    .filter((m) => m.cost > 0 || m.tokens > 0)
                    .map((m, i) => (
                      <tr key={m.key} className={i === 0 ? "border-t border-white/[0.06]" : ""}>
                        <td className="py-1.5">
                          <span className="flex items-center gap-2">
                            <span className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: m.color }} />
                            <span className="text-slate-200">{m.label}</span>
                          </span>
                        </td>
                        <td className="py-1.5 text-right font-mono text-slate-400">{formatTokens(m.tokens)}</td>
                        <td className="py-1.5 text-right font-mono text-slate-200">${m.cost.toFixed(2)}</td>
                        <td className="py-1.5 text-right font-mono text-slate-500">
                          {totalCost > 0 ? ((m.cost / totalCost) * 100).toFixed(1) : "0.0"}%
                        </td>
                      </tr>
                    )),
                )}
              </tbody>
            </table>
          </div>
        </div>
      </div>

      {/* Reasoning effort breakdown */}
      <EffortBreakdown dateRange={dateRange} />
    </div>
  );
}
