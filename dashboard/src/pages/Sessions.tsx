import { useState, useEffect, useRef, useMemo } from "react";
import { fetchSessions, type PaginatedSessions, type SessionRow } from "../lib/api";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { ModelBadge } from "../components/ModelBadge";
import { formatDateTime } from "../lib/machineStatus";
import { formatTokens, rangeToDate } from "../lib/dateUtils";
import { getProjectCosts } from "../lib/queries";
import { PageHeader } from "../components/PageHeader";
import { EmptyState } from "../components/EmptyState";
import { EmptyChat } from "../components/illustrations/EmptyChat";

export function Sessions() {
  const { machineId, machines } = useMachineFilter();
  const [data, setData] = useState<SessionRow[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [perPage] = useState(20);
  const [sort, setSort] = useState("cost_usd");
  const [order, setOrder] = useState<"asc" | "desc">("desc");
  const [projectFilter, setProjectFilter] = useState("");
  const [subagentFilter, setSubagentFilter] = useState<string | undefined>();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const requestVersion = useRef(0);

  // Machine name lookup map
  const machineNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const m of machines) {
      map.set(m.id, m.name);
    }
    return map;
  }, [machines]);

  // Reset page when filters change
  const prevMachineId = useRef(machineId);
  useEffect(() => {
    if (prevMachineId.current !== machineId) {
      setPage(1);
      prevMachineId.current = machineId;
    }
  }, [machineId]);

  useEffect(() => {
    const version = ++requestVersion.current;
    setLoading(true);
    setError(null);
    fetchSessions({
      machineId,
      project: projectFilter || undefined,
      isSubagent: subagentFilter,
      page,
      perPage,
      sort,
      order,
    })
      .then((result: PaginatedSessions) => {
        if (version !== requestVersion.current) return;
        setData(result.data);
        setTotal(result.total);
      })
      .catch((err) => {
        if (version !== requestVersion.current) return;
        setError(err.message);
      })
      .finally(() => {
        if (version === requestVersion.current) setLoading(false);
      });
  }, [machineId, page, perPage, sort, order, projectFilter, subagentFilter]);

  const totalPages = Math.ceil(total / perPage);

  const handleSort = (col: string) => {
    if (sort === col) {
      setOrder((o) => (o === "asc" ? "desc" : "asc"));
    } else {
      setSort(col);
      setOrder("desc");
    }
    setPage(1);
  };

  const sortIcon = (col: string) => {
    if (sort !== col) return "";
    return order === "asc" ? " \u2191" : " \u2193";
  };

  // Every project of the last 90 days, not only the ones on this page of the table.
  const [projectNames, setProjectNames] = useState<string[]>([]);
  useEffect(() => {
    let gone = false;
    const { start, end } = rangeToDate("90d");
    getProjectCosts(start, end, machineId)
      .then((rows) => { if (!gone) setProjectNames(rows.map((r) => r.project)); })
      .catch(() => {}); // the ones on the page still work
    return () => { gone = true; };
  }, [machineId]);
  const projects = [...new Set([...projectNames, ...data.map((s) => s.project), ...(projectFilter ? [projectFilter] : [])])]
    .sort((a, b) => a.localeCompare(b));
  const filtering = !!(projectFilter || subagentFilter);

  const sortHeader = (col: string, label: string, className = "") => (
    <th className={`px-3 py-2.5 text-right font-medium ${className}`} aria-sort={sort === col ? (order === "asc" ? "ascending" : "descending") : "none"}>
      <button onClick={() => handleSort(col)} className={`whitespace-nowrap hover:text-white ${sort === col ? "text-slate-200" : ""}`}>
        {label}{sortIcon(col)}
      </button>
    </th>
  );

  return (
    <div className="space-y-4">
      <PageHeader title="Sessions" sub={total > 0 ? `${total.toLocaleString()} session${total === 1 ? "" : "s"}, costs at API prices` : "Each Claude Code session, at API prices"} loading={loading}>
          <select
            value={projectFilter}
            onChange={(e) => { setProjectFilter(e.target.value); setPage(1); }}
            aria-label="Filter by project"
            className="rounded-lg border border-white/[0.06] bg-slate-800 max-w-[180px] px-2 py-1.5 text-xs text-white outline-none"
          >
            <option value="">All Projects</option>
            {projects.map((p) => (
              <option key={p} value={p}>{p}</option>
            ))}
          </select>
          <select
            value={subagentFilter || ""}
            onChange={(e) => { setSubagentFilter(e.target.value || undefined); setPage(1); }}
            aria-label="Filter by type"
            className="rounded-lg border border-white/[0.06] bg-slate-800 max-w-[180px] px-2 py-1.5 text-xs text-white outline-none"
          >
            <option value="">All Types</option>
            <option value="false">Regular</option>
            <option value="true">Subagent</option>
          </select>
      </PageHeader>

      {error && (
        <div className="rounded-lg border border-rose-500/20 bg-rose-500/5 p-3">
          <p className="text-xs text-rose-400">Failed to load sessions: {error}</p>
        </div>
      )}

      {!loading && !error && data.length === 0 && filtering && (
        <div className="card p-8 text-center text-xs text-slate-500">No sessions match these filters.</div>
      )}
      {!loading && !error && data.length === 0 && !filtering && (
        <EmptyState
          illustration={<EmptyChat />}
          title="No sessions synced yet"
          description="Each Claude Code session will be tracked here after syncing."
        />
      )}

      {/* Sessions table */}
      {data.length > 0 && (
      <div className={`card overflow-hidden transition-opacity ${loading ? "opacity-60" : ""}`}>
        <div className="overflow-x-auto">
          <table className="w-full text-xs">
            <thead>
              <tr className="border-b border-white/[0.06] text-slate-500">
                <th className="py-2.5 pl-5 pr-3 text-left font-medium">Project</th>
                <th className="hidden px-3 py-2.5 text-left font-medium lg:table-cell">Machine</th>
                <th className="hidden px-3 py-2.5 text-left font-medium md:table-cell">Models</th>
                {sortHeader("input_tokens", "Input", "hidden xl:table-cell")}
                {sortHeader("output_tokens", "Output", "hidden sm:table-cell")}
                <th className="hidden px-3 py-2.5 text-right font-medium xl:table-cell">Cache</th>
                {sortHeader("cost_usd", "Cost")}
                {sortHeader("last_activity_at", "Last activity", "pr-5")}
              </tr>
            </thead>
            <tbody>
              {data.map((s) => (
                <tr
                  key={s.id}
                  className="border-b border-white/[0.03] hover:bg-white/[0.02]"
                >
                  <td className="w-full max-w-0 py-2 pl-5 pr-3">
                    <span className="flex items-center gap-2">
                      <span className="truncate font-medium text-slate-100" title={s.project}>{s.project}</span>
                      {s.is_subagent && (
                        <span className="shrink-0 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-400">subagent</span>
                      )}
                    </span>
                  </td>
                  <td className="hidden max-w-[140px] truncate px-3 py-2 text-slate-400 lg:table-cell">
                    {machineNameMap.get(s.machine_id) || s.machine_id.slice(0, 8)}
                  </td>
                  <td className="hidden px-3 py-2 md:table-cell">
                    <div className="flex gap-1">
                      {s.models.map((m) => <ModelBadge key={m} model={m} />)}
                    </div>
                  </td>
                  <td className="hidden px-3 py-2 text-right font-mono text-slate-400 xl:table-cell">{formatTokens(s.input_tokens)}</td>
                  <td className="hidden px-3 py-2 text-right font-mono text-slate-400 sm:table-cell">{formatTokens(s.output_tokens)}</td>
                  <td className="hidden px-3 py-2 text-right font-mono text-slate-400 xl:table-cell">{formatTokens(s.cache_read_tokens)}</td>
                  <td className="px-3 py-2 text-right font-mono font-medium tabular-nums">${s.cost_usd.toFixed(2)}</td>
                  <td className="whitespace-nowrap py-2 pl-3 pr-5 text-right font-mono text-slate-500">
                    {formatDateTime(s.last_activity_at)?.slice(0, 16) || "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        {/* Pagination */}
        <div className="flex items-center justify-between border-t border-white/[0.06] px-5 py-2.5">
          <span className="text-xs text-slate-500">
            {(page - 1) * perPage + 1}–{Math.min(page * perPage, total)} of {total.toLocaleString()}
          </span>
          <div className="flex items-center gap-2">
            <button
              onClick={() => setPage((p) => Math.max(1, p - 1))}
              disabled={page <= 1}
              className="rounded px-2 py-1 text-xs text-slate-400 hover:bg-white/[0.04] disabled:opacity-30"
            >
              Prev
            </button>
            <span className="text-xs text-slate-400">
              {page} / {totalPages || 1}
            </span>
            <button
              onClick={() => setPage((p) => Math.min(totalPages, p + 1))}
              disabled={page >= totalPages}
              className="rounded px-2 py-1 text-xs text-slate-400 hover:bg-white/[0.04] disabled:opacity-30"
            >
              Next
            </button>
          </div>
        </div>
      </div>
      )}
    </div>
  );
}
