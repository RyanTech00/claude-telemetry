import { useState, useMemo, useEffect } from "react";
import { IconAlert } from "../components/icons";
import { useUsageData } from "../hooks/useUsageData";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { fetchStatsExtra } from "../lib/api";
import { MetricCard } from "../components/cards/MetricCard";
import { BarList } from "../components/BarList";
import { PageHeader } from "../components/PageHeader";
import { formatTokens, rangeToDate, groupByWeek, getISOWeekStart, getISOWeekLabel } from "../lib/dateUtils";
import { useModelUsage } from "../hooks/useModelUsage";
import { byFamily, familyCostByDate, familyCostByWeek } from "../lib/models";
import { ChartTooltip, AXIS_TICK, GRID_STROKE } from "../components/charts/chartTheme";
import { EmptyState } from "../components/EmptyState";
import { EmptyChart } from "../components/illustrations/EmptyChart";
import { usePreferences } from "../hooks/usePreferences";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import {
  AreaChart,
  Area,
  BarChart,
  Bar,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  Legend,
} from "recharts";

export function Daily() {
  const [range, setRange] = useState("30d");
  const [view, setView] = useState<"daily" | "weekly">("daily");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { summary, loading } = useUsageData(dateRange);
  const { machineId, machines } = useMachineFilter();
  const { prefs } = usePreferences();
  const { rows: modelRows } = useModelUsage(dateRange);
  const families = useMemo(() => byFamily(modelRows).filter((f) => f.cost > 0), [modelRows]);
  const dailyByFamily = useMemo(() => familyCostByDate(modelRows), [modelRows]);
  const weeklyByFamily = useMemo(
    () => familyCostByWeek(modelRows, (d) => getISOWeekStart(d, prefs.week_start_day), getISOWeekLabel),
    [modelRows, prefs.week_start_day],
  );

  const weeklyData = useMemo(
    () => groupByWeek(summary, prefs.week_start_day),
    [summary, prefs.week_start_day],
  );

  // Alert: current week vs average of last 4
  const weeklyAlert = useMemo(() => {
    if (weeklyData.length < 2) return null;
    const current = weeklyData[weeklyData.length - 1];
    const prev = weeklyData.slice(0, -1).slice(-4);
    const avg = prev.reduce((s, w) => s + w.totalCost, 0) / prev.length;
    if (current.totalCost > avg * 1.2) {
      return `This week ($${current.totalCost.toFixed(2)}) is ${((current.totalCost / avg - 1) * 100).toFixed(0)}% above your 4-week average ($${avg.toFixed(2)})`;
    }
    return null;
  }, [weeklyData]);

  const totalCost = summary.reduce((t, d) => t + d.total_cost, 0);
  const lastDay = summary.reduce<(typeof summary)[number] | null>((a, d) => (!a || d.date > a.date ? d : a), null);

  const [hourCounts, setHourCounts] = useState<Record<string, number> | null>(null);

  const [statsError, setStatsError] = useState<string | null>(null);

  useEffect(() => {
    setStatsError(null);
    fetchStatsExtra(machineId)
      .then((data) => {
        const arr = data as Array<{ hour_counts?: Record<string, number> }>;
        if (arr.length > 0 && arr[0].hour_counts) {
          setHourCounts(arr[0].hour_counts);
        } else {
          setHourCounts(null);
        }
      })
      .catch((err) => {
        setStatsError(err.message);
      });
  }, [machineId]);

  const topDays = [...summary].sort((a, b) => b.total_cost - a.total_cost).slice(0, 7);

  const hours = useMemo(() => {
    if (!hourCounts) return [];
    return Array.from({ length: 24 }, (_, i) => ({
      hour: `${String(i).padStart(2, "0")}:00`,
      count: hourCounts[String(i)] || 0,
    }));
  }, [hourCounts]);

  const busiest = hours.reduce((a, h) => (h.count > a.count ? h : a), { hour: "", count: 0 });

  return (
    <div className="space-y-4">
      <PageHeader title="Usage" sub="What each day and week would cost at API prices" loading={loading}>
        <div className="flex items-center rounded-lg border border-white/[0.06] bg-white/[0.02] p-1">
          {(["daily", "weekly"] as const).map((v) => (
            <button
              key={v}
              onClick={() => setView(v)}
              className={`rounded-md px-3 py-1 text-xs font-medium transition-colors ${
                view === v ? "bg-white/[0.08] text-white" : "text-slate-400 hover:text-slate-200"
              }`}
            >
              {v.charAt(0).toUpperCase() + v.slice(1)}
            </button>
          ))}
        </div>
        <DateRangePicker value={range} onChange={setRange} />
      </PageHeader>

      {summary.length > 0 && (
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          <MetricCard label="Total" value={`$${totalCost.toFixed(2)}`} sub={`last ${range}`} />
          <MetricCard label="Average a day" value={`$${(totalCost / summary.length).toFixed(2)}`} sub={`${summary.length} active days`} />
          <MetricCard label="Most expensive day" value={`$${topDays[0].total_cost.toFixed(2)}`} sub={dayLabel(topDays[0].date)} />
          {lastDay && <MetricCard label="Latest day" value={`$${lastDay.total_cost.toFixed(2)}`} sub={dayLabel(lastDay.date)} />}
        </div>
      )}

      {/* Weekly alert */}
      {view === "weekly" && weeklyAlert && (
        <div className="rounded-lg border border-amber-500/20 bg-amber-500/5 p-3">
          <p className="flex items-center gap-2 text-xs text-amber-400"><IconAlert size={14} className="shrink-0" /> {weeklyAlert}</p>
        </div>
      )}

      {/* Chart */}
      {!loading && summary.length === 0 && (
        <EmptyState
          illustration={<EmptyChart />}
          title="No daily usage yet"
          description="Daily charts will appear once your agent syncs data."
          action={{ label: "View install guide", href: "#deploy" }}
        />
      )}
      <div className="card p-5" style={!loading && summary.length === 0 ? { display: "none" } : {}}>
        <h3 className="card-title mb-4">
          {view === "daily" ? "Daily Cost by Model" : "Weekly Cost by Model"}
        </h3>
        <ResponsiveContainer width="100%" height={280}>
          {view === "daily" ? (
            <AreaChart data={dailyByFamily} margin={{ top: 4, right: 8, left: 0, bottom: 0 }}>
              <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
              <XAxis dataKey="date" tick={AXIS_TICK} tickFormatter={(v: string) => v.slice(5)} axisLine={false} tickLine={false} minTickGap={12} />
              <YAxis tick={AXIS_TICK} width={48} tickFormatter={(v: number) => `$${v}`} axisLine={false} tickLine={false} />
              <Tooltip content={<ChartTooltip money showTotal />} />
              <Legend wrapperStyle={{ fontSize: 11, paddingTop: 8 }} iconType="circle" iconSize={8} />
              {families.map((f) => (
                <Area key={f.family} type="monotone" dataKey={f.family} name={f.label} stackId="1" stroke={f.color} fill={f.color} fillOpacity={0.4} />
              ))}
            </AreaChart>
          ) : (
            <BarChart data={weeklyByFamily} margin={{ top: 4, right: 8, left: 0, bottom: 0 }}>
              <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
              <XAxis dataKey="week" tick={AXIS_TICK} axisLine={false} tickLine={false} />
              <YAxis tick={AXIS_TICK} width={48} tickFormatter={(v: number) => `$${v}`} axisLine={false} tickLine={false} />
              <Tooltip content={<ChartTooltip money showTotal />} cursor={{ fill: "rgba(148,163,184,0.06)" }} />
              <Legend wrapperStyle={{ fontSize: 11, paddingTop: 8 }} iconType="circle" iconSize={8} />
              {families.map((f, i) => (
                <Bar key={f.family} dataKey={f.family} name={f.label} stackId="1" fill={f.color} radius={i === families.length - 1 ? [3, 3, 0, 0] : [0, 0, 0, 0]} />
              ))}
            </BarChart>
          )}
        </ResponsiveContainer>
      </div>

      <div className="grid gap-4 lg:grid-cols-5" style={!loading && summary.length === 0 ? { display: "none" } : {}}>
        <div className="card p-5 lg:col-span-2">
          <h3 className="card-title mb-4">Most expensive days</h3>
          <BarList
            items={topDays.map((d) => ({
              key: d.date,
              label: dayLabel(d.date),
              value: d.total_cost,
              text: `$${d.total_cost.toFixed(2)}`,
              note: formatTokens(d.total_tokens),
              title: d.date,
            }))}
          />
        </div>

        <div className="card flex min-w-0 flex-col p-5 lg:col-span-3">
          <div className="mb-4 flex flex-wrap items-baseline justify-between gap-x-3">
            <h3 className="card-title">Activity by hour</h3>
            {busiest.count > 0 && (
              <span className="text-[11px] text-slate-500">
                Busiest at {busiest.hour}. All time{!machineId && machines.length > 1 ? ", on the machine that synced last" : ""}
              </span>
            )}
          </div>
          {hours.length > 0 ? (
            <div className="min-h-[220px] flex-1">
              <ResponsiveContainer width="100%" height="100%">
                <BarChart data={hours} margin={{ top: 4, right: 0, left: 0, bottom: 0 }}>
                  <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
                  <XAxis dataKey="hour" tick={AXIS_TICK} tickFormatter={(v: string) => v.slice(0, 2)} axisLine={false} tickLine={false} minTickGap={4} />
                  <YAxis tick={AXIS_TICK} width={40} axisLine={false} tickLine={false} allowDecimals={false} />
                  <Tooltip content={<ChartTooltip />} cursor={{ fill: "rgba(148,163,184,0.06)" }} />
                  <Bar dataKey="count" name="Messages" fill="#38bdf8" radius={[3, 3, 0, 0]} />
                </BarChart>
              </ResponsiveContainer>
            </div>
          ) : statsError ? (
            <p className="text-xs text-rose-400">Failed to load: {statsError}</p>
          ) : (
            <p className="text-xs text-slate-500">No hour data yet. It comes from Claude Code's own statistics file.</p>
          )}
        </div>
      </div>
    </div>
  );
}

const dayLabel = (date: string) =>
  new Date(`${date}T12:00:00`).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
