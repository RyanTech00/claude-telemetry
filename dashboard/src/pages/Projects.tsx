import { useState, useMemo } from "react";
import { useUsageData } from "../hooks/useUsageData";
import { usePreferences } from "../hooks/usePreferences";
import { rangeToDate } from "../lib/dateUtils";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import { MetricCard } from "../components/cards/MetricCard";
import { EmptyState } from "../components/EmptyState";
import { ModelBadge } from "../components/ModelBadge";
import { EmptyFolder } from "../components/illustrations/EmptyFolder";
import { PageHeader } from "../components/PageHeader";
import { ChartTooltip } from "../components/charts/chartTheme";
import { ResponsiveContainer, Tooltip, PieChart, Pie, Cell } from "recharts";

const TOP_N = 10;

// The biggest projects, then grey for all the others together.
const PIE_TOP = 6;
const PIE_COLORS = ["#8b5cf6", "#38bdf8", "#34d399", "#f59e0b", "#ec4899", "#06b6d4"];
const OTHERS_COLOR = "#64748b";

export function Projects() {
  const [range, setRange] = useState("30d");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { projects, loading } = useUsageData(dateRange);

  const { prefs } = usePreferences();
  const totalCost = projects.reduce((s, p) => s + p.total_cost, 0);

  // Table: top 10 by cost by default, searchable, with an "only with budget" filter.
  const [search, setSearch] = useState("");
  const [showAll, setShowAll] = useState(false);
  const [budgetOnly, setBudgetOnly] = useState(false);
  const budgets = useMemo(() => prefs.project_budgets ?? {}, [prefs.project_budgets]);
  const budgetCount = projects.filter((p) => budgets[p.project]).length;
  const overBudget = projects.filter(
    (p) => budgets[p.project] && p.total_cost >= budgets[p.project],
  ).length;
  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return projects.filter(
      (p) =>
        (!q || p.project.toLowerCase().includes(q)) &&
        (!budgetOnly || budgets[p.project]),
    );
  }, [projects, search, budgetOnly, budgets]);
  const filtering = search.trim() !== "" || budgetOnly;
  const tableRows = showAll || filtering ? filtered : filtered.slice(0, TOP_N);

  const pieData = useMemo(() => {
    const data = projects
      .slice(0, PIE_TOP)
      .filter((p) => p.total_cost > 0)
      .map((p, i) => ({ name: p.project, value: p.total_cost, color: PIE_COLORS[i] }));
    const rest = projects.slice(PIE_TOP);
    const restCost = rest.reduce((s, p) => s + p.total_cost, 0);
    if (restCost > 0) data.push({ name: `${rest.length} other${rest.length === 1 ? "" : "s"}`, value: restCost, color: OTHERS_COLOR });
    return data;
  }, [projects]);
  const maxCost = projects[0]?.total_cost || 1;

  return (
    <div className="space-y-4">
      <PageHeader title="Projects" sub="Where your usage went, at API prices" loading={loading}>
        <DateRangePicker value={range} onChange={setRange} />
      </PageHeader>

      {!loading && projects.length === 0 && (
        <EmptyState
          illustration={<EmptyFolder />}
          title="No projects tracked"
          description="Use Claude Code in any project directory and sync to see it here."
        />
      )}

      {/* Metric cards */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <MetricCard label="Total Projects" value={String(projects.length)} />
        <MetricCard label="Total Cost" value={`$${totalCost.toFixed(2)}`} />
        <MetricCard
          label="Top Project"
          textValue
          value={projects.length > 0 ? projects[0].project : "—"}
          sub={projects.length > 0 ? `$${projects[0].total_cost.toFixed(2)}` : ""}
        />
        <MetricCard
          label="Over Budget"
          value={budgetCount > 0 ? String(overBudget) : "—"}
          sub={
            budgetCount > 0
              ? `of ${budgetCount} with a budget`
              : "Set budgets in Settings"
          }
        />
      </div>

      {projects.length > 0 && (
      <div className={`grid gap-4 xl:grid-cols-3 ${tableRows.length > TOP_N || filtering ? "items-start" : ""}`}>
      {/* Full table */}
      <div className="card min-w-0 p-5 xl:col-span-2">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <h3 className="card-title">
            {filtering
              ? `${filtered.length} of ${projects.length} projects`
              : showAll || projects.length <= TOP_N
                ? "All Projects"
                : `Top ${TOP_N} by cost`}
          </h3>
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search projects..."
              aria-label="Search projects"
              className="w-44 rounded-lg border border-white/[0.06] bg-white/[0.02] px-2.5 py-1 text-xs outline-none placeholder:text-slate-600 focus:border-sky-500/50"
            />
            {budgetCount > 0 && (
              <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-slate-400">
                <input
                  type="checkbox"
                  checked={budgetOnly}
                  onChange={(e) => setBudgetOnly(e.target.checked)}
                  className="accent-sky-500"
                />
                With budget
              </label>
            )}
          </div>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-xs">
            <thead>
              <tr className="border-b border-white/[0.06] text-slate-500">
                <th className="pb-2 text-left font-medium">Project</th>
                <th className="pb-2 pl-4 text-right font-medium">Cost</th>
                <th className="hidden pb-2 pl-3 text-right font-medium sm:table-cell">Share</th>
                <th className="hidden whitespace-nowrap pb-2 pl-5 text-left font-medium sm:table-cell">Main model</th>
                <th className="hidden pb-2 pl-3 text-right font-medium md:table-cell">Machines</th>
                {budgetCount > 0 && <th className="pb-2 pl-5 text-left font-medium">Budget</th>}
              </tr>
            </thead>
            <tbody>
              {tableRows.map((p) => {
                const pct = totalCost > 0 ? (p.total_cost / totalCost) * 100 : 0;
                return (
                  <tr
                    key={p.project}
                    className="border-b border-white/[0.03] hover:bg-white/[0.02]"
                  >
                    <td className="w-full max-w-0 py-2">
                      <span className="block truncate font-medium" title={p.project}>{p.project}</span>
                      <span className="mt-1.5 block h-1.5 overflow-hidden rounded-full bg-white/[0.05]">
                        <span className="block h-1.5 rounded-full bg-violet-500" style={{ width: `${Math.max(1, (p.total_cost / maxCost) * 100)}%` }} />
                      </span>
                    </td>
                    <td className="py-2 pl-4 text-right font-mono tabular-nums">${p.total_cost.toFixed(2)}</td>
                    <td className="hidden py-2 pl-3 text-right font-mono tabular-nums text-slate-400 sm:table-cell">{pct.toFixed(1)}%</td>
                    <td className="hidden py-2 pl-5 sm:table-cell"><ModelBadge model={p.primary_model} /></td>
                    <td className="hidden py-2 pl-3 text-right font-mono text-slate-400 md:table-cell">{p.machines_used}</td>
                    {budgetCount > 0 && <td className="py-2 pl-5"><Budget cost={p.total_cost} budget={budgets[p.project]} /></td>}
                  </tr>
                );
              })}
            </tbody>
          </table>
          {filtering && filtered.length === 0 && (
            <p className="py-4 text-center text-xs text-slate-500">No projects match.</p>
          )}
        </div>
        {!filtering && projects.length > TOP_N && (
          <button
            onClick={() => setShowAll((v) => !v)}
            className="mt-3 text-[11px] font-medium text-sky-400 hover:text-sky-300"
          >
            {showAll ? `Show top ${TOP_N}` : `Show all ${projects.length} projects`}
          </button>
        )}
      </div>

      <div className="card p-5">
        <h3 className="card-title mb-2">Distribution</h3>
        <div className="grid items-center gap-4 sm:grid-cols-2 xl:grid-cols-1">
          <div className="relative">
            <ResponsiveContainer width="100%" height={200}>
              <PieChart>
                <Pie data={pieData} cx="50%" cy="50%" innerRadius={62} outerRadius={86} paddingAngle={2} dataKey="value" nameKey="name" stroke="none">
                  {pieData.map((d) => <Cell key={d.name} fill={d.color} />)}
                </Pie>
                <Tooltip content={<ChartTooltip money />} />
              </PieChart>
            </ResponsiveContainer>
            <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
              <span className="font-mono text-lg font-semibold text-white">${totalCost.toFixed(0)}</span>
              <span className="text-[10px] uppercase tracking-wider text-slate-500">total</span>
            </div>
          </div>
          <ul className="space-y-2">
            {pieData.map((d) => (
              <li key={d.name} className="flex items-center gap-2 text-xs">
                <span className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: d.color }} />
                <span className="min-w-0 truncate text-slate-300" title={d.name}>{d.name}</span>
                <span className="ml-auto font-mono text-slate-400">${d.value.toFixed(2)}</span>
                <span className="w-10 shrink-0 text-right font-mono text-slate-500">{((d.value / totalCost) * 100).toFixed(0)}%</span>
              </li>
            ))}
          </ul>
        </div>
      </div>
      </div>
      )}
    </div>
  );
}

function Budget({ cost, budget }: { cost: number; budget?: number }) {
  if (!budget) return <span className="text-slate-600">—</span>;
  const pct = (cost / budget) * 100;
  return (
    <div className="w-24">
      <span className="font-mono text-[11px] text-slate-400">${cost.toFixed(0)} / ${budget}</span>
      <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-white/[0.05]">
        <div
          className={`h-1.5 rounded-full ${pct > 90 ? "bg-rose-500" : pct > 70 ? "bg-amber-500" : "bg-emerald-500"}`}
          style={{ width: `${Math.min(100, pct)}%` }}
        />
      </div>
    </div>
  );
}
