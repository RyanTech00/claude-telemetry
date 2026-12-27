import { useEffect, useMemo, useState } from "react";
import { fetchEffortBreakdown, type EffortBreakdownRow } from "../lib/api";
import { today } from "../lib/dateUtils";
import { resetLabel, type RateLimitView } from "../lib/rateLimits";
import { weeklyAdvice, type WeeklyAdvice } from "../lib/weeklyAdvice";
import { useMachineFilter } from "../hooks/useMachineFilter";
import { IconAlert, IconBulb } from "./icons";

/** This week's pace and what would help, from every machine: the limit is the account's. */
export function useWeeklyAdvice(view: RateLimitView | null): WeeklyAdvice | null {
  const { machines } = useMachineFilter();
  const [rows, setRows] = useState<EffortBreakdownRow[]>([]);
  const from = view?.weekStartedAt?.toISOString().slice(0, 10);

  useEffect(() => {
    if (!from) return;
    let gone = false;
    fetchEffortBreakdown(from, today())
      .then((r) => { if (!gone && Array.isArray(r)) setRows(r); })
      .catch(() => {}); // the pace is still worth showing without the tips
    return () => { gone = true; };
  }, [from]);

  return useMemo(() => {
    const names = new Map(machines.map((m) => [m.id, m.name]));
    return view ? weeklyAdvice(view, rows, (id) => names.get(id) ?? "One machine") : null;
  }, [view, rows, machines]);
}

export function LimitBar({ title, percent, resetsAt, note }: { title: string; percent: number; resetsAt: Date; note: string }) {
  return (
    <div className="card p-5">
      <div className="flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium text-white">{title}</h3>
        <p className="text-right text-xs text-slate-400">
          Resets {resetLabel(resetsAt)}
          <span className="ml-3 whitespace-nowrap font-mono text-lg font-semibold tabular-nums text-white">{Math.round(percent)}% used</span>
        </p>
      </div>
      <div className="mt-2 h-3 overflow-hidden rounded-full bg-white/[0.06]">
        <div
          className={`h-3 rounded-full ${percent >= 90 ? "bg-rose-500" : percent >= 75 ? "bg-amber-500" : "bg-sky-500"}`}
          style={{ width: `${Math.min(100, percent)}%` }}
        />
      </div>
      <p className="mt-2 text-[11px] text-slate-500">{note}</p>
    </div>
  );
}

/** Shown only when the week is tight or won't last. */
export function WeeklyWarning({ advice }: { advice: WeeklyAdvice | null }) {
  if (!advice || advice.level === "ok") return null;
  const over = advice.level === "over";
  return (
    <div className={`rounded-xl border p-4 ${over ? "border-rose-500/25 bg-rose-500/5" : "border-amber-500/25 bg-amber-500/5"}`} role="status">
      <div className="flex items-start gap-3">
        <IconAlert size={18} className={`mt-0.5 shrink-0 ${over ? "text-rose-400" : "text-amber-400"}`} />
        <div className="min-w-0">
          <h3 className={`text-sm font-medium ${over ? "text-rose-400" : "text-amber-400"}`}>{advice.title}</h3>
          <p className="mt-1 text-xs leading-relaxed text-slate-300">{advice.text}</p>
          {advice.tips.length > 0 && (
            <ul className="mt-2 space-y-1.5">
              {advice.tips.map((t) => (
                <li key={t} className="flex items-start gap-2 text-xs leading-relaxed text-slate-400">
                  <IconBulb size={14} className="mt-0.5 shrink-0 text-slate-500" /> <span>{t}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}
