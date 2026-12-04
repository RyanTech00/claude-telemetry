import type { ReactNode } from "react";

type Accent = "sky" | "violet" | "emerald" | "amber" | "rose" | "slate";

const ACCENT: Record<Accent, string> = {
  sky: "bg-sky-500/10 text-sky-300 ring-sky-500/20",
  violet: "bg-violet-500/10 text-violet-300 ring-violet-500/20",
  emerald: "bg-emerald-500/10 text-emerald-300 ring-emerald-500/20",
  amber: "bg-amber-500/10 text-amber-300 ring-amber-500/20",
  rose: "bg-rose-500/10 text-rose-300 ring-rose-500/20",
  slate: "bg-slate-500/10 text-slate-300 ring-slate-500/20",
};

interface MetricCardProps {
  label: string;
  value: string;
  sub?: string;
  trend?: string;
  trendUp?: boolean;
  icon?: ReactNode;
  accent?: Accent;
  /** Text values (names) use the sans font and truncate instead of wrapping. */
  textValue?: boolean;
}

export function MetricCard({ label, value, sub, trend, trendUp, icon, accent = "sky", textValue }: MetricCardProps) {
  return (
    <div className="card min-w-0 p-4">
      <div className="flex items-center justify-between gap-2">
        <p className="truncate text-[11px] font-medium uppercase tracking-[0.08em] text-slate-500">{label}</p>
        {icon && (
          <span className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg ring-1 ring-inset ${ACCENT[accent]}`}>
            {icon}
          </span>
        )}
      </div>
      <p
        title={value}
        className={`mt-2 truncate font-semibold tracking-tight text-white ${
          textValue ? "text-lg leading-8" : "font-mono text-2xl tabular-nums"
        }`}
      >
        {value}
      </p>
      {(sub || trend) && (
        <div className="mt-1 flex min-w-0 items-center gap-2">
          {trend && (
            <span
              className={`shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-semibold ${
                trendUp ? "bg-emerald-500/10 text-emerald-300" : "bg-rose-500/10 text-rose-300"
              }`}
            >
              {trend}
            </span>
          )}
          {sub && <span className="truncate text-xs text-slate-500" title={sub}>{sub}</span>}
        </div>
      )}
    </div>
  );
}
