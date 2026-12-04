import { useState, useMemo, useEffect } from "react";
import { MetricCard } from "../components/cards/MetricCard";
import { MachineCard } from "../components/cards/MachineCard";
import { DailyCostChart } from "../components/charts/DailyCostChart";
import { ModelBreakdown } from "../components/charts/ModelBreakdown";
import { EmptyState } from "../components/EmptyState";
import { EmptyDashboard } from "../components/illustrations/EmptyDashboard";
import { MonthlyCostChart } from "../components/charts/MonthlyCostChart";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import { useUsageData } from "../hooks/useUsageData";
import { usePreferences } from "../hooks/usePreferences";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { fetchRateLimits } from "../lib/api";
import { ago, rateLimitView, type RateLimitView } from "../lib/rateLimits";
import { rangeToDate, formatTokens } from "../lib/dateUtils";
import { useModelUsage } from "../hooks/useModelUsage";
import { byFamily, byModel } from "../lib/models";
import { IconActivity, IconCalendar, IconChip, IconDollar, IconFolder, IconLayers, IconPiggy } from "../components/icons";

export function Overview() {
  const [range, setRange] = useState("30d");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { summary, projects, machines, loading, error } = useUsageData(dateRange);
  const { prefs } = usePreferences();
  const { machineId } = useMachineFilter();

  const [rateLimits, setRateLimits] = useState<RateLimitView | null>(null);

  useEffect(() => {
    fetchRateLimits(machineId, "1")
      .then((data) => {
        const arr = data as Array<Record<string, unknown>>;
        setRateLimits(arr.length > 0 ? rateLimitView(arr[0]) : null);
      })
      .catch((e) => { console.warn("Rate limits unavailable:", e.message); });
  }, [machineId]);

  const totalCost = summary.reduce((s, r) => s + r.total_cost, 0);
  const totalTokens = summary.reduce((s, r) => s + r.total_tokens, 0);
  const daysActive = summary.length;
  const avgDaily = daysActive > 0 ? totalCost / daysActive : 0;
  const topProject = projects.length > 0 ? projects[0].project : "—";
  const machineCount = machines.length;

  const { rows: modelRows } = useModelUsage(dateRange);
  const topFamily = byFamily(modelRows)[0];
  const topModel = byModel(modelRows)[0];

  if (error) {
    return (
      <div className="flex h-full items-center justify-center">
        <div className="rounded-xl border border-rose-500/20 bg-rose-500/5 p-6 text-center">
          <p className="text-sm text-rose-400">Failed to load data</p>
          <p className="mt-1 text-xs text-slate-500">{error}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-6">
      {/* Header row */}
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">Usage Overview</h2>
          <p className="text-xs text-slate-500">
            Aggregated across {machineCount} machine{machineCount !== 1 ? "s" : ""}
          </p>
        </div>
        <DateRangePicker value={range} onChange={setRange} />
      </div>

      {/* Loading overlay */}
      {loading && (
        <div className="flex items-center gap-2 text-xs text-slate-500">
          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
          Loading...
        </div>
      )}

      {/* Metric cards */}
      <div className="grid grid-cols-2 gap-4 md:grid-cols-3 xl:grid-cols-6">
        <MetricCard
          label="Total Cost"
          value={`$${totalCost.toFixed(2)}`}
          sub={`${range} period`}
          icon={<IconDollar size={14} />}
          accent="sky"
        />
        <MetricCard
          label="Avg Daily"
          value={`$${avgDaily.toFixed(2)}`}
          sub={`${daysActive} active days`}
          icon={<IconActivity size={14} />}
          accent="violet"
        />
        <MetricCard
          label="Total Tokens"
          value={formatTokens(totalTokens)}
          sub="all models"
          icon={<IconLayers size={14} />}
          accent="emerald"
        />
        <MetricCard
          label="Days Active"
          value={String(daysActive)}
          sub={`of ${range.replace("d", "")} days`}
          icon={<IconCalendar size={14} />}
          accent="amber"
        />
        <MetricCard
          label="Top Project"
          value={topProject}
          textValue
          sub={projects.length > 0 ? `$${projects[0].total_cost.toFixed(2)}` : ""}
          icon={<IconFolder size={14} />}
          accent="slate"
        />
        <MetricCard
          label="Top Model"
          value={topModel ? topModel.label : "—"}
          textValue
          sub={topFamily ? `${topFamily.label} family · ${(topFamily.share * 100).toFixed(0)}% of cost` : ""}
          icon={<IconChip size={14} />}
          accent="rose"
        />
      </div>

      {/* Plan savings + rate limits */}
      {(() => {
        // Wait for usage data, otherwise it briefly shows "$200 · 0% over".
        const hasPlan = prefs.plan_cost != null && prefs.plan_cost > 0 && daysActive > 0;
        // Shown even when stale, so an old number is never mistaken for a current one.
        const limits: Array<[string, number | null]> = rateLimits?.updatedAt
          ? [
              ["Rate limit · 5h window", rateLimits.fiveHour],
              ["Rate limit · weekly", rateLimits.weekly],
            ]
          : [];
        const seen = rateLimits?.updatedAt ? ago(rateLimits.updatedAt) : "";
        if (!hasPlan && limits.length === 0) return null;
        const apiEquiv = daysActive > 0 ? (totalCost / daysActive) * 30 : totalCost;
        const savings = apiEquiv - (prefs.plan_cost ?? 0);
        const savingsPct = apiEquiv > 0 ? (savings / apiEquiv) * 100 : 0;
        return (
          <div className="grid gap-4 md:grid-cols-3">
            {hasPlan && (
              <MetricCard
                label="Plan Savings"
                value={`$${Math.abs(savings).toFixed(0)}`}
                sub={`$${prefs.plan_cost}/mo plan vs ~$${apiEquiv.toFixed(0)}/mo at API prices`}
                trend={savings > 0 ? `${savingsPct.toFixed(0)}% saved` : `${Math.abs(savingsPct).toFixed(0)}% over`}
                trendUp={savings > 0}
                icon={<IconPiggy size={14} />}
                accent="emerald"
              />
            )}
            {limits.map(([label, v]) => {
              if (v == null) {
                return (
                  <div key={label} className="card flex flex-col justify-between p-4">
                    <div className="flex items-baseline justify-between">
                      <p className="text-[11px] font-medium uppercase tracking-[0.08em] text-slate-500">{label}</p>
                      <p className="font-mono text-2xl font-semibold tabular-nums text-slate-600">—</p>
                    </div>
                    <p className="mt-3 text-[11px] text-slate-500">
                      No reading in the current window (last one {seen}). Limits are recorded while Claude Code runs in a terminal.
                    </p>
                  </div>
                );
              }
              const pct = Math.min(100, v);
              const tone =
                pct > 80 ? "from-rose-500 to-rose-400" : pct > 50 ? "from-amber-500 to-amber-400" : "from-emerald-500 to-emerald-400";
              return (
                <div key={label} className="card flex flex-col justify-between p-4">
                  <div className="flex items-baseline justify-between">
                    <p className="text-[11px] font-medium uppercase tracking-[0.08em] text-slate-500">{label}</p>
                    <p className="font-mono text-2xl font-semibold tabular-nums text-white">{v.toFixed(1)}%</p>
                  </div>
                  <div className="mt-3 h-2 overflow-hidden rounded-full bg-white/[0.06]">
                    <div className={`h-2 rounded-full bg-gradient-to-r ${tone} transition-all`} style={{ width: `${pct}%` }} />
                  </div>
                  <p className="mt-2 text-[11px] text-slate-500">Updated {seen}</p>
                </div>
              );
            })}
          </div>
        );
      })()}

      {/* Charts row */}
      <div className="grid gap-4 lg:grid-cols-3">
        <div className="lg:col-span-2">
          <DailyCostChart rows={modelRows} />
        </div>
        <ModelBreakdown rows={modelRows} />
      </div>

      {/* Monthly + Machines */}
      <div className="grid gap-4 lg:grid-cols-2">
        <MonthlyCostChart data={summary} />
        <div>
          <h3 className="mb-3 text-sm font-medium">Machines</h3>
          <div className="grid gap-3 sm:grid-cols-2">
            {machines.map((m) => (
              <MachineCard
                key={m.machine_id}
                name={m.machine_name}
                lastSync={m.last_sync_at}
                lastActivityDate={m.last_activity}
                syncIntervalMinutes={m.sync_interval_minutes}
                cost={m.total_cost}
                tokens={m.total_tokens}
                topProject={m.top_project}
                daysActive={m.days_active}
              />
            ))}
            {machines.length === 0 && !loading && (
              <div className="col-span-2">
                <EmptyState
                  illustration={<EmptyDashboard />}
                  title="No usage data yet"
                  description="Install the agent on your first machine to see real-time data here."
                  action={{ label: "View install guide", href: "#deploy" }}
                />
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
