import { useState, useMemo, useCallback, useEffect } from "react";
import { useUsageData } from "../hooks/useUsageData";
import { deleteMachine, fetchMachines } from "../lib/api";
import { rangeToDate, formatTokens } from "../lib/dateUtils";
import { getStatusDisplay, formatDateTime, formatRelative } from "../lib/machineStatus";
import { DateRangePicker } from "../components/filters/DateRangePicker";
import { ConfirmDeleteModal } from "../components/ConfirmDeleteModal";
import { PageHeader } from "../components/PageHeader";
import { MetricCard } from "../components/cards/MetricCard";

// One colour per machine, the same in the bar and on its card.
const COLORS = ["#8b5cf6", "#38bdf8", "#34d399", "#f59e0b", "#ec4899", "#06b6d4", "#a3e635", "#fb923c"];

export function Machines() {
  const [range, setRange] = useState("30d");
  const dateRange = useMemo(() => rangeToDate(range), [range]);
  const { machines, loading } = useUsageData(dateRange);
  const [deleteTarget, setDeleteTarget] = useState<{ id: string; name: string } | null>(null);
  const [, setRefresh] = useState(0);

  // last_sync_at (TIMESTAMPTZ) + sync interval from the machines table. Since
  // migration 007 get_machine_summary returns them too; this keeps older
  // databases working.
  const [syncMap, setSyncMap] = useState<Map<string, { at: string; interval: number | null }>>(new Map());
  useEffect(() => {
    fetchMachines(false)
      .then((rows) => {
        const map = new Map<string, { at: string; interval: number | null }>();
        for (const r of rows as Array<{ id: string; last_sync_at: string | null; sync_interval_minutes?: number | null }>) {
          if (r.last_sync_at) map.set(r.id, { at: r.last_sync_at, interval: r.sync_interval_minutes ?? null });
        }
        setSyncMap(map);
      })
      .catch(() => {});
  }, []);

  const totalCost = machines.reduce((s, m) => s + m.total_cost, 0);

  const handleDelete = useCallback(async () => {
    if (!deleteTarget) return;
    try {
      await deleteMachine(deleteTarget.id);
      setDeleteTarget(null);
      setRefresh((n) => n + 1);
      window.location.reload();
    } catch {
      // Error handled by api.ts
    }
  }, [deleteTarget]);

  const rows = [...machines]
    .sort((a, b) => b.total_cost - a.total_cost)
    .map((m, i) => {
      const sync = syncMap.get(m.machine_id);
      const lastSyncAt = sync?.at ?? m.last_sync_at ?? null;
      return {
        m,
        lastSyncAt,
        color: COLORS[i % COLORS.length],
        share: totalCost > 0 ? (m.total_cost / totalCost) * 100 : 0,
        badge: getStatusDisplay(lastSyncAt, undefined, sync?.interval ?? m.sync_interval_minutes),
      };
    });
  const totalTokens = machines.reduce((s, m) => s + m.total_tokens, 0);
  const online = rows.filter((r) => r.badge.label === "Online").length;

  return (
    <div className="space-y-4">
      <PageHeader title="Machines" sub="Each computer with the agent, and what it used" loading={loading}>
        <DateRangePicker value={range} onChange={setRange} />
        <a href="#deploy" className="rounded-lg bg-sky-500 px-3 py-2 text-xs font-medium text-white hover:bg-sky-600">
          + Add Machine
        </a>
      </PageHeader>

      {rows.length > 0 && (
        <>
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <MetricCard label="Online now" value={`${online} of ${rows.length}`} sub="synced on time" />
            <MetricCard label="Total cost" value={`$${totalCost.toFixed(2)}`} sub={`at API prices, ${range}`} />
            <MetricCard label="Total tokens" value={formatTokens(totalTokens)} sub="all machines" />
            <MetricCard label="Used the most" value={rows[0].m.machine_name} textValue sub={`${rows[0].share.toFixed(0)}% of the cost`} />
          </div>

          {rows.length > 1 && totalCost > 0 && (
            <div className="card p-5">
              <h3 className="card-title mb-3">Cost by machine</h3>
              <div className="flex h-3 gap-0.5 overflow-hidden rounded-full bg-white/[0.05]">
                {rows.filter((r) => r.share > 0).map((r) => (
                  <div key={r.m.machine_id} style={{ width: `${r.share}%`, backgroundColor: r.color }} title={`${r.m.machine_name}: $${r.m.total_cost.toFixed(2)}`} />
                ))}
              </div>
              <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1.5 text-xs">
                {rows.map((r) => (
                  <span key={r.m.machine_id} className="flex items-center gap-1.5 text-slate-300">
                    <span className="h-2 w-2 rounded-full" style={{ backgroundColor: r.color }} />
                    {r.m.machine_name} <span className="font-mono text-slate-500">{r.share.toFixed(0)}%</span>
                  </span>
                ))}
              </div>
            </div>
          )}
        </>
      )}

      <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
        {rows.map(({ m, lastSyncAt, color, badge }) => (
          <div key={m.machine_id} className="card min-w-0 p-5">
            <div className="flex items-center gap-2">
              <span className="h-2.5 w-2.5 shrink-0 rounded-sm" style={{ backgroundColor: color }} />
              <h3 className="min-w-0 truncate text-sm font-medium text-white" title={m.machine_name}>{m.machine_name}</h3>
              <span className="ml-auto flex shrink-0 items-center gap-1.5 text-[11px] text-slate-400">
                <span className={`h-2 w-2 rounded-full ${badge.color}`} /> {badge.label}
              </span>
            </div>
            <p className="mt-3 font-mono text-2xl font-semibold tabular-nums text-white">${m.total_cost.toFixed(2)}</p>
            <p className="text-xs text-slate-500">{formatTokens(m.total_tokens)} tokens</p>
            <dl className="mt-4 space-y-1.5 border-t border-white/[0.06] pt-3 text-xs">
              {[
                ["Top project", m.top_project || "—"],
                ["Active days", `${m.days_active}, $${m.days_active > 0 ? (m.total_cost / m.days_active).toFixed(2) : "0.00"} a day`],
                ["Last sync", formatRelative(lastSyncAt) ?? m.last_activity ?? "never"],
              ].map(([k, v]) => (
                <div key={k} className="flex justify-between gap-3">
                  <dt className="shrink-0 text-slate-500">{k}</dt>
                  <dd className="min-w-0 truncate text-slate-200" title={k === "Last sync" ? formatDateTime(lastSyncAt) ?? v : v}>{v}</dd>
                </div>
              ))}
            </dl>
            <div className="mt-3 text-right">
              <button
                onClick={() => setDeleteTarget({ id: m.machine_id, name: m.machine_name })}
                aria-label={`Delete ${m.machine_name}`}
                className="rounded-md px-2 py-1 text-[11px] text-slate-500 transition-colors hover:bg-rose-500/10 hover:text-rose-400"
              >
                Delete
              </button>
            </div>
          </div>
        ))}
      </div>

      {machines.length === 0 && !loading && (
        <div className="card p-8 text-center">
          <p className="text-sm text-slate-400">No machines registered yet</p>
          <p className="mt-1 text-xs text-slate-600">
            Go to Deploy to add your first machine
          </p>
        </div>
      )}

      <ConfirmDeleteModal
        machineName={deleteTarget?.name || ""}
        isOpen={!!deleteTarget}
        onConfirm={handleDelete}
        onCancel={() => setDeleteTarget(null)}
      />
    </div>
  );
}
