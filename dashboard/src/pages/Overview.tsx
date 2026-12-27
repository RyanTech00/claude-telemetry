import { useState, useMemo, type ReactNode } from "react";
import { MetricCard } from "../components/cards/MetricCard";
import { DailyCostChart } from "../components/charts/DailyCostChart";
import { ModelBreakdown } from "../components/charts/ModelBreakdown";
import { EmptyState } from "../components/EmptyState";
import { EmptyDashboard } from "../components/illustrations/EmptyDashboard";
import { BarList } from "../components/BarList";
import { PageHeader } from "../components/PageHeader";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import { useUsageData } from "../hooks/useUsageData";
import { usePreferences } from "../hooks/usePreferences";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { useLatestRateLimit } from "../hooks/useLatestRateLimit";
import { PlanLimits } from "../components/PlanLimits";
import { rangeToDate, formatTokens } from "../lib/dateUtils";
import type { MachineSummaryRow, UsageSummaryRow } from "../lib/queries";
import { formatDateTime, formatRelative, getStatusDisplay } from "../lib/machineStatus";
import { useModelUsage } from "../hooks/useModelUsage";
import { byFamily, byModel } from "../lib/models";
import { IconActivity, IconCalendar, IconChip, IconDollar, IconFolder, IconLayers, IconPiggy } from "../components/icons";

export function Overview() {
  const [range, setRange] = useState("30d");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { summary, projects, machines, loading, error } = useUsageData(dateRange);
  const { prefs } = usePreferences();
  const { machineId } = useMachineFilter();

  // Refreshed in place while the page is open.
  const { view: rateLimits } = useLatestRateLimit(machineId);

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

  // Wait for usage data, otherwise it briefly shows "$200 · 0% over".
  const planCost = prefs.plan_cost != null && prefs.plan_cost > 0 && daysActive > 0 ? prefs.plan_cost : null;
  const apiEquiv = daysActive > 0 ? (totalCost / daysActive) * 30 : totalCost;
  const savings = apiEquiv - (planCost ?? 0);
  const savingsPct = apiEquiv > 0 ? (savings / apiEquiv) * 100 : 0;
  // Shown even when stale, so an old number is never mistaken for a current one.
  const hasLimits = !!rateLimits?.updatedAt;
  const months = byMonth(summary);
  const empty = !loading && machines.length === 0;

  return (
    <div className="space-y-4">
      <PageHeader title="Usage Overview" sub={`Aggregated across ${machineCount} machine${machineCount !== 1 ? "s" : ""}`} loading={loading}>
        <DateRangePicker value={range} onChange={setRange} />
      </PageHeader>

      {empty && (
        <EmptyState
          illustration={<EmptyDashboard />}
          title="No usage data yet"
          description="Install the agent on your first machine to see real-time data here."
          action={{ label: "View install guide", href: "#deploy" }}
        />
      )}

      <div className="grid grid-cols-2 gap-3 md:grid-cols-3 2xl:grid-cols-6">
        <MetricCard label="Total Cost" value={`$${totalCost.toFixed(2)}`} sub={`at API prices, ${range}`} icon={<IconDollar size={14} />} accent="sky" />
        <MetricCard label="Avg Daily" value={`$${avgDaily.toFixed(2)}`} sub={`${daysActive} of ${range.replace("d", "")} days active`} icon={<IconActivity size={14} />} accent="violet" />
        {planCost != null ? (
          <MetricCard
            label="Plan Savings"
            value={`${savings < 0 ? "-" : ""}$${Math.abs(savings).toFixed(0)}/mo`}
            sub={`$${planCost} plan vs ~$${apiEquiv.toFixed(0)}`}
            trend={savings > 0 ? `${savingsPct.toFixed(0)}%` : undefined}
            trendUp={savings > 0}
            icon={<IconPiggy size={14} />}
            accent="emerald"
          />
        ) : (
          <MetricCard label="Days Active" value={String(daysActive)} sub={`of ${range.replace("d", "")} days`} icon={<IconCalendar size={14} />} accent="amber" />
        )}
        <MetricCard label="Total Tokens" value={formatTokens(totalTokens)} sub="all models" icon={<IconLayers size={14} />} accent="emerald" />
        <MetricCard label="Top Project" value={topProject} textValue sub={projects.length > 0 ? `$${projects[0].total_cost.toFixed(2)}` : ""} icon={<IconFolder size={14} />} accent="slate" />
        <MetricCard label="Top Model" value={topModel ? topModel.label : "—"} textValue sub={topFamily ? `${topFamily.label}: ${(topFamily.share * 100).toFixed(0)}% of cost` : ""} icon={<IconChip size={14} />} accent="rose" />
      </div>

      <div className="grid gap-4 lg:grid-cols-3">
        <div className="min-w-0 lg:col-span-2 [&>.card]:h-full">
          <DailyCostChart rows={modelRows} height={290} />
        </div>
        <ModelBreakdown rows={modelRows} />
      </div>

      <div className="grid gap-4 lg:grid-cols-3">
        {hasLimits && rateLimits && (
          <div className="min-w-0 lg:col-span-2 [&>.card]:h-full">
            <PlanLimits view={rateLimits} showLink />
          </div>
        )}
        {/* Next to the limits these two share a column; without them, each has its own. */}
        <div className={hasLimits ? "flex min-w-0 flex-col gap-4" : "contents"}>
        <Panel title="Machines" href="#machines">
          <ul className="space-y-3">
            {machines.slice(0, 5).map((m) => (
              <MachineRow key={m.machine_id} machine={m} />
            ))}
            {machines.length === 0 && <li className="text-xs text-slate-500">None yet.</li>}
          </ul>
        </Panel>
        <Panel title="Cost per month" className="flex-1" note={`last ${range}`}>
          <BarList items={months.map(([month, cost]) => ({ key: month, label: monthLabel(month), value: cost, text: `$${cost.toFixed(2)}`, color: "#38bdf8" }))} />
          {months.length > 1 && <p className="mt-3 text-[11px] text-slate-500">The first and last month may be incomplete.</p>}
        </Panel>
        </div>
        <Panel title="Top projects" href="#projects" className={hasLimits ? "lg:col-span-3" : ""}>
          <BarList
            items={projects.slice(0, 5).map((p) => ({
              key: p.project,
              label: p.project,
              value: p.total_cost,
              text: `$${p.total_cost.toFixed(2)}`,
              note: totalCost > 0 ? `${((p.total_cost / totalCost) * 100).toFixed(0)}%` : "",
              title: p.project,
            }))}
          />
        </Panel>
      </div>
    </div>
  );
}

function Panel({ title, href, note, className = "", children }: { title: string; href?: string; note?: string; className?: string; children: ReactNode }) {
  return (
    <div className={`card min-w-0 p-5 ${className}`}>
      <div className="mb-4 flex items-baseline justify-between gap-3">
        <h3 className="card-title">{title}</h3>
        {href && <a href={href} className="text-[11px] text-sky-400 hover:text-sky-300">Details →</a>}
        {note && <span className="text-[11px] text-slate-500">{note}</span>}
      </div>
      {children}
    </div>
  );
}

function MachineRow({ machine: m }: { machine: MachineSummaryRow }) {
  const badge = m.last_sync_at
    ? getStatusDisplay(m.last_sync_at, undefined, m.sync_interval_minutes)
    : { color: "bg-slate-600", label: m.last_activity ? "Unknown" : "Never synced" };
  return (
    <li className="flex items-center gap-3 text-xs">
      <span className={`h-2 w-2 shrink-0 rounded-full ${badge.color}`} title={badge.label} />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium text-slate-200">{m.machine_name}</span>
        <span className="block truncate text-[11px] text-slate-500" title={m.last_sync_at ? formatDateTime(m.last_sync_at) ?? "" : ""}>
          {badge.label}
          {m.last_sync_at && ` · synced ${formatRelative(m.last_sync_at)}`}
        </span>
      </span>
      <span className="shrink-0 text-right">
        <span className="block font-mono tabular-nums text-slate-100">${m.total_cost.toFixed(2)}</span>
        <span className="block font-mono text-[11px] text-slate-500">{formatTokens(m.total_tokens)}</span>
      </span>
    </li>
  );
}

function byMonth(rows: UsageSummaryRow[]): Array<[string, number]> {
  const months = new Map<string, number>();
  for (const r of rows) months.set(r.date.slice(0, 7), (months.get(r.date.slice(0, 7)) ?? 0) + r.total_cost);
  return [...months.entries()].sort(([a], [b]) => b.localeCompare(a));
}

const monthLabel = (month: string) =>
  new Date(`${month}-15T12:00:00`).toLocaleDateString("en-GB", { month: "long", year: "numeric" });
