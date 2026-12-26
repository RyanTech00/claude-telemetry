import { useMemo, useState, useEffect } from "react";
import { useUsageData } from "../hooks/useUsageData";
import { useAlertThresholds } from "../hooks/useAlertThresholds";
import { usePreferences } from "../hooks/usePreferences";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { EmptyState } from "../components/EmptyState";
import {
  IconAlert, IconBulb, IconDollar, IconGauge, IconMonitor, IconOver, IconPiggy, IconTrendDown,
  type IconProps,
} from "../components/icons";
import { EmptyInsights } from "../components/illustrations/EmptyInsights";
import { useLatestRateLimit } from "../hooks/useLatestRateLimit";
import { fetchTrends, fetchComparePeriods, type TrendsData, type ComparePeriodsData } from "../lib/api";
import { daysAgo, today } from "../lib/dateUtils";
import { weeklyPace } from "../lib/rateLimits";
import { InsightsChat } from "../components/InsightsChat";
import { useWeeklyAdvice } from "../components/WeeklyLimit";
import {
  AreaChart, Area, XAxis, YAxis, CartesianGrid,
  Tooltip, ResponsiveContainer, ReferenceDot, ReferenceLine,
} from "recharts";

// --- Recommendations: one line each, the most urgent first ---

interface InsightCardProps {
  icon: (p: IconProps) => JSX.Element;
  title: string;
  text: string;
  color: "amber" | "rose" | "sky" | "emerald" | "violet";
}

const TONE: Record<InsightCardProps["color"], string> = {
  rose: "text-rose-400", amber: "text-amber-400", sky: "text-sky-400", violet: "text-violet-400", emerald: "text-emerald-400",
};
const URGENCY: InsightCardProps["color"][] = ["rose", "amber", "sky", "violet", "emerald"];

function Recommendations({ items }: { items: InsightCardProps[] }) {
  const sorted = [...items].sort((a, b) => URGENCY.indexOf(a.color) - URGENCY.indexOf(b.color));
  return (
    <div className="card flex flex-col p-4 lg:max-h-[330px]">
      <h3 className="mb-2 text-sm font-medium">Worth knowing</h3>
      {sorted.length === 0 && <p className="text-xs text-slate-500">Nothing needs your attention.</p>}
      <ul className="-mr-2 min-h-0 divide-y divide-white/[0.04] overflow-y-auto pr-2">
        {sorted.map(({ icon: Icon, title, text, color }, i) => (
          <li key={i} className="flex gap-3 py-2.5">
            <Icon size={16} className={`mt-0.5 shrink-0 ${TONE[color]}`} />
            <div className="min-w-0">
              <p className={`text-xs font-medium ${TONE[color]}`}>{title}</p>
              <p className="mt-0.5 text-[11px] leading-relaxed text-slate-400">{text}</p>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}

// --- The four numbers at the top ---

function Tile({ label, value, sub, tone = "text-slate-500" }: { label: string; value: string; sub: string; tone?: string }) {
  return (
    <div className="card px-4 py-3">
      <p className="text-[11px] text-slate-500">{label}</p>
      <p className="mt-1 font-mono text-xl font-semibold tabular-nums text-white">{value}</p>
      <p className={`mt-0.5 text-[11px] ${tone}`}>{sub}</p>
    </div>
  );
}

const signed = (n: number) => `${n > 0 ? "+" : ""}${n.toFixed(0)}%`;
const upIsBad = (n: number) => (n > 10 ? "text-rose-400" : n < -10 ? "text-emerald-400" : "text-slate-500");

// --- Cost Chart with anomalies + forecast ---

function CostChartWithForecast({ trends }: { trends: TrendsData }) {
  if (trends.error || !trends.daily_data?.length) return null;

  const chartData = [
    ...trends.daily_data.map((d) => ({
      date: d.date.slice(5),
      cost: d.cost,
      isAnomaly: d.is_anomaly,
      type: "actual" as const,
    })),
    ...trends.forecast.map((f) => {
      const d = new Date();
      d.setDate(d.getDate() + f.day);
      return {
        date: d.toISOString().slice(5, 10),
        forecast: f.predicted,
        type: "forecast" as const,
      };
    }),
  ];

  const anomalies = trends.daily_data.filter((d) => d.is_anomaly);

  return (
    <div className="card p-4">
      <h3 className="mb-3 text-sm font-medium">Daily cost and forecast</h3>
      <ResponsiveContainer width="100%" height={225}>
        <AreaChart data={chartData} margin={{ top: 5, right: 5, left: -20, bottom: 0 }}>
          <CartesianGrid strokeDasharray="3 3" stroke="rgba(148,163,184,0.1)" />
          <XAxis dataKey="date" tick={{ fontSize: 10, fill: "#94a3b8" }} />
          <YAxis tick={{ fontSize: 10, fill: "#94a3b8" }} tickFormatter={(v: number) => `$${v}`} />
          <Tooltip
            contentStyle={{ backgroundColor: "#0f172a", border: "1px solid rgb(51,65,85)", borderRadius: 8, fontSize: 12 }}
            formatter={(v: number, name: string) => [`$${v.toFixed(2)}`, name === "forecast" ? "Forecast" : "Cost"]}
          />
          <Area type="monotone" dataKey="cost" stroke="#38bdf8" fill="#38bdf8" fillOpacity={0.2} strokeWidth={2} />
          <Area type="monotone" dataKey="forecast" stroke="#8b5cf6" fill="#8b5cf6" fillOpacity={0.1} strokeWidth={2} strokeDasharray="6 3" />
          <ReferenceLine y={trends.avg} stroke="#64748b" strokeDasharray="3 3" label={{ value: "avg", fill: "#64748b", fontSize: 10, position: "right" }} />
          {anomalies.map((a) => (
            <ReferenceDot key={a.date} x={a.date.slice(5)} y={a.cost} r={5} fill="#ef4444" stroke="#ef4444" />
          ))}
        </AreaChart>
      </ResponsiveContainer>
      {anomalies.length > 0 && (
        <p className="mt-2 text-[10px] text-rose-400">
          {anomalies.length} anomal{anomalies.length === 1 ? "y" : "ies"} detected (red dots = &gt;2 std deviations from mean)
        </p>
      )}
    </div>
  );
}

// --- Bottom row ---

function Movers({ comparison }: { comparison: ComparePeriodsData }) {
  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">What changed this week</h3>
      <p className="mb-2 text-[11px] text-slate-500">Projects, against last week</p>
      {comparison.movers.length === 0 && <p className="text-xs text-slate-500">No usage in either week yet.</p>}
      {comparison.movers.slice(0, 5).map((m) => (
        <div key={m.project} className="flex items-center justify-between gap-3 py-1 text-xs">
          <span className="min-w-0 truncate text-slate-300" title={m.project}>{m.project}</span>
          <span className={`shrink-0 font-mono tabular-nums ${m.diff > 0 ? "text-rose-400" : "text-emerald-400"}`}>
            {m.diff > 0 ? "+" : "-"}${Math.abs(m.diff).toFixed(2)}
          </span>
        </div>
      ))}
    </div>
  );
}

function Weeks({ weeks }: { weeks: Array<{ week_start: string; week_cost: number }> }) {
  const shown = weeks.slice(0, 5);
  const max = Math.max(...shown.map((w) => w.week_cost), 1);
  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">Cost per week</h3>
      <p className="mb-2 text-[11px] text-slate-500">At API prices, by the day the week starts</p>
      {shown.map((w) => (
        <div key={w.week_start} className="flex items-center gap-3 py-1">
          <span className="w-10 shrink-0 font-mono text-[11px] text-slate-500">{w.week_start.slice(5)}</span>
          <div className="h-2.5 flex-1 rounded-full bg-white/[0.04]">
            <div className="h-2.5 rounded-full bg-sky-500" style={{ width: `${(w.week_cost / max) * 100}%` }} />
          </div>
          <span className="w-14 shrink-0 text-right font-mono text-xs tabular-nums">${w.week_cost.toFixed(0)}</span>
        </div>
      ))}
    </div>
  );
}

function Anomalies({ trends }: { trends: TrendsData }) {
  const days = (trends.daily_data ?? []).filter((d) => d.is_anomaly).reverse();
  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">Unusual days</h3>
      <p className="mb-2 text-[11px] text-slate-500">Far from your average of ${trends.avg.toFixed(2)} a day</p>
      {days.length === 0 && <p className="text-xs text-slate-500">None in the last {trends.days} days.</p>}
      {days.slice(0, 5).map((a) => {
        const diff = a.cost - trends.avg;
        return (
          <div key={a.date} className="flex items-center justify-between gap-3 py-1 text-xs">
            <span className="font-mono text-slate-400">{a.date}</span>
            <span className="font-mono tabular-nums">
              ${a.cost.toFixed(2)}
              <span className={`ml-2 ${diff > 0 ? "text-rose-400" : "text-emerald-400"}`}>{diff > 0 ? "+" : "-"}${Math.abs(diff).toFixed(2)}</span>
            </span>
          </div>
        );
      })}
    </div>
  );
}

// --- Main Insights page ---

export function Insights() {
  const dateRange14 = useMemo(() => ({ start: daysAgo(14), end: today() }), []);
  const { summary, projects, machines, weeklyRates, loading } = useUsageData(dateRange14);
  const thresholdAlerts = useAlertThresholds(summary);
  const { prefs } = usePreferences();
  const { machineId } = useMachineFilter();

  const { view: rateLimits } = useLatestRateLimit(machineId);
  const advice = useWeeklyAdvice(rateLimits);
  const [trends, setTrends] = useState<TrendsData | null>(null);
  const [comparison, setComparison] = useState<ComparePeriodsData | null>(null);
  const [trendDays, setTrendDays] = useState(30);

  useEffect(() => {
    fetchTrends(trendDays, machineId)
      .then(setTrends)
      .catch((e) => { console.warn("Trends unavailable:", e.message); });
  }, [trendDays, machineId]);

  useEffect(() => {
    fetchComparePeriods("last_week", "this_week", machineId)
      .then(setComparison)
      .catch((e) => { console.warn("Comparison unavailable:", e.message); });
  }, [machineId]);

  // Build insight cards (existing logic)
  const insights: InsightCardProps[] = [];

  if (prefs.plan_cost != null && prefs.plan_cost > 0) {
    const activeDays14 = summary.length;
    const totalCost14 = summary.reduce((s, r) => s + r.total_cost, 0);
    const apiEquiv = activeDays14 > 0 ? (totalCost14 / activeDays14) * 30 : totalCost14;
    const savings = apiEquiv - prefs.plan_cost;
    const savingsPct = apiEquiv > 0 ? (savings / apiEquiv) * 100 : 0;
    if (savingsPct > 50) {
      insights.push({ icon: IconPiggy, title: "Great Plan Value", text: `Saving ${savingsPct.toFixed(0)}% vs API pricing ($${apiEquiv.toFixed(0)} API equiv vs $${prefs.plan_cost}/mo plan).`, color: "emerald" });
    } else if (savingsPct > 20) {
      insights.push({ icon: IconPiggy, title: "Decent Plan Value", text: `Saving ${savingsPct.toFixed(0)}% vs API pricing. Your plan is paying off.`, color: "sky" });
    } else if (savings > 0) {
      insights.push({ icon: IconBulb, title: "Low Plan Utilization", text: `Only saving ${savingsPct.toFixed(0)}% vs API. Consider if your plan tier matches your usage.`, color: "amber" });
    } else {
      insights.push({ icon: IconTrendDown, title: "Under Plan Cost", text: `API equivalent ($${apiEquiv.toFixed(0)}/mo) is less than your plan ($${prefs.plan_cost}/mo). Consider downgrading.`, color: "rose" });
    }
  }

  if (rateLimits) {
    if (rateLimits.fiveHour != null && rateLimits.fiveHour > 70) {
      insights.push({ icon: IconGauge, title: "5-Hour Limit Warning", text: `5-hour rate limit at ${rateLimits.fiveHour.toFixed(0)}%. Consider switching to Sonnet for routine tasks.`, color: rateLimits.fiveHour > 90 ? "rose" : "amber" });
    }
  } else {
    insights.push({ icon: IconBulb, title: "Enable Rate Limit Tracking", text: "Run cc-telemetry setup-statusline to enable 5-hour and weekly rate limit monitoring.", color: "sky" });
  }

  if (advice && advice.level !== "ok") {
    insights.push({ icon: IconAlert, title: advice.title, text: [advice.text, ...advice.tips.slice(0, 1)].join(" "), color: advice.level === "over" ? "rose" : "amber" });
  }

  for (const alert of thresholdAlerts) {
    insights.push({ icon: IconDollar, title: alert.type === "daily" ? "Daily Cost Alert" : "Weekly Cost Alert", text: alert.message, color: "rose" });
  }

  if (prefs.project_budgets && Object.keys(prefs.project_budgets).length > 0) {
    for (const proj of projects) {
      const budget = prefs.project_budgets[proj.project];
      if (!budget) continue;
      const pct = (proj.total_cost / budget) * 100;
      if (pct > 100) {
        insights.push({ icon: IconOver, title: "Over Budget", text: `${proj.project} over budget by $${(proj.total_cost - budget).toFixed(2)} ($${proj.total_cost.toFixed(2)}/$${budget})`, color: "rose" });
      } else if (pct > 90) {
        insights.push({ icon: IconAlert, title: "Budget Warning", text: `${proj.project} at ${pct.toFixed(0)}% of monthly budget ($${proj.total_cost.toFixed(2)}/$${budget})`, color: "amber" });
      }
    }
  }

  const opusCost = summary.reduce((s, r) => s + r.opus_cost, 0);
  const totalCost14 = summary.reduce((s, r) => s + r.total_cost, 0);
  const opusPct = totalCost14 > 0 ? (opusCost / totalCost14) * 100 : 0;
  const activeDays14 = summary.length;
  if (opusPct > 70 && activeDays14 > 0) {
    const weeklySavings = (opusCost / activeDays14) * 7 * 0.5 * 0.8;
    insights.push({ icon: IconBulb, title: "Model Optimization", text: `Opus accounts for ${opusPct.toFixed(0)}% of costs. Use /model sonnet for routine tasks. Est. savings: $${weeklySavings.toFixed(2)}/week.`, color: "amber" });
  }

  if (machines.length > 1) {
    const sorted = [...machines].sort((a, b) => b.total_cost - a.total_cost);
    const top = sorted[0];
    const active = machines.filter((m) => m.days_active > 0);
    const daily = active.reduce((s, m) => s + m.total_cost / Math.max(1, m.days_active), 0);
    insights.push({ icon: IconMonitor, title: "Cross-Machine Usage", text: `$${daily.toFixed(2)}/day across ${active.length} machines. Top: "${top.machine_name}" ($${top.total_cost.toFixed(2)}).`, color: "sky" });
  }

  const good = trends && !trends.error ? trends : null;
  const weekly = rateLimits ? weeklyPace(rateLimits) : null;

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">Insights</h2>
          <p className="text-xs text-slate-500">Analytics, trends, and recommendations</p>
        </div>
        <div className="flex items-center gap-1 rounded-lg border border-white/[0.06] bg-white/[0.02] p-1">
          {[7, 30, 90].map((d) => (
            <button
              key={d}
              onClick={() => setTrendDays(d)}
              className={`rounded-md px-3 py-1 text-xs font-medium transition-colors ${trendDays === d ? "bg-white/[0.08] text-white" : "text-slate-400 hover:text-slate-200"}`}
            >
              {d}d
            </button>
          ))}
        </div>
      </div>

      {loading && (
        <div className="flex items-center gap-2 text-xs text-slate-500">
          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
          Analyzing...
        </div>
      )}

      <InsightsChat />

      {(good || comparison) && (
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          {good && <Tile label={`Average a day, last ${good.days} days`} value={`$${good.avg.toFixed(2)}`} sub={good.direction === "stable" ? "Steady" : `${good.direction === "up" ? "Going up" : "Going down"}: ${signed(good.half_change_pct)} in the second half`} tone={good.direction === "up" ? "text-rose-400" : good.direction === "down" ? "text-emerald-400" : undefined} />}
          {comparison && <Tile label="This week" value={`$${comparison.period_b.cost.toFixed(2)}`} sub={`${signed(comparison.cost_change_pct)} against last week ($${comparison.period_a.cost.toFixed(0)})`} tone={upIsBad(comparison.cost_change_pct)} />}
          {good && <Tile label="Next 7 days, expected" value={`$${good.forecast_total.toFixed(2)}`} sub={`Between $${good.forecast_low.toFixed(0)} and $${good.forecast_high.toFixed(0)}`} />}
          {rateLimits?.weekly != null && <Tile label="Weekly limit used" value={`${Math.round(rateLimits.weekly)}%`} sub={weekly ? `About ${Math.round(weekly.projected)}% by the reset, at this pace` : "Of your Claude plan"} tone={weekly && weekly.projected >= 100 ? "text-rose-400" : weekly && weekly.projected >= 90 ? "text-amber-400" : undefined} />}
        </div>
      )}

      <div className="grid gap-4 lg:grid-cols-3">
        {good && <div className="min-w-0 lg:col-span-2"><CostChartWithForecast trends={good} /></div>}
        {!loading && <Recommendations items={insights} />}
      </div>

      <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
        {comparison && <Movers comparison={comparison} />}
        {weeklyRates.length > 0 && <Weeks weeks={weeklyRates} />}
        {good && <Anomalies trends={good} />}
      </div>

      {insights.length === 0 && !loading && !trends && (
        <EmptyState
          illustration={<EmptyInsights />}
          title="Insights coming soon"
          description="Available after 3+ days of usage data. Keep syncing and check back."
        />
      )}

    </div>
  );
}
