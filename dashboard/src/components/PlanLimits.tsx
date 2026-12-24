import { useEffect, useState } from "react";
import { ago, resetLabel, type PlanLimit, type RateLimitView } from "../lib/rateLimits";
import { SubscriptionLine } from "./Subscription";

const SEVERITY_BAR: Record<string, string> = {
  normal: "bg-sky-500",
  warning: "bg-amber-500",
  critical: "bg-rose-500",
};

function barColor(l: Pick<PlanLimit, "severity" | "percent">): string {
  if (l.severity && SEVERITY_BAR[l.severity]) return SEVERITY_BAR[l.severity];
  const p = l.percent ?? 0;
  return p >= 90 ? "bg-rose-500" : p >= 75 ? "bg-amber-500" : "bg-sky-500";
}

const SHARE_COLORS = ["bg-sky-500", "bg-violet-500", "bg-emerald-500", "bg-amber-500", "bg-rose-500"];

function LimitRow({ limit }: { limit: PlanLimit }) {
  return (
    <div>
      <div className="flex items-baseline justify-between gap-3 text-xs">
        <span className="text-slate-200">{limit.label}</span>
        <span className="shrink-0 text-slate-500">
          {limit.resetsAt && (limit.hasReset ? "Reset " : "Resets ")}
          {limit.resetsAt && resetLabel(limit.resetsAt)}
          <span className="ml-2 font-mono text-sm font-semibold tabular-nums text-white">
            {limit.percent == null ? "—" : `${Math.round(limit.percent)}%`}
          </span>
        </span>
      </div>
      <div className="mt-1.5 h-2 overflow-hidden rounded-full bg-white/[0.06]">
        {limit.percent != null && (
          <div className={`h-2 rounded-full ${barColor(limit)} transition-all`} style={{ width: `${Math.min(100, limit.percent)}%` }} />
        )}
      </div>
    </div>
  );
}

/** "3 min ago" that keeps itself current, without redrawing the card around it. */
function Ago({ date }: { date: Date }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, [date]);
  return <span title={date.toLocaleString()}>{ago(date, now)}</span>;
}

/** The Claude app's "Plan usage limits", plus where this week's usage went. */
export function PlanLimits({
  view,
  showLink = false,
  showSubscription = true,
}: {
  view: RateLimitView;
  showLink?: boolean;
  showSubscription?: boolean;
}) {
  const limits: PlanLimit[] = view.limits.length
    ? view.limits
    : ([
        ["session", "Current session · 5h", view.fiveHour, view.fiveHourResetsAt],
        ["weekly_all", "Weekly · all models", view.weekly, view.weeklyResetsAt],
      ] as const).map(([kind, label, percent, resetsAt]) => ({
        kind, group: kind === "session" ? "session" : "weekly", label, percent,
        severity: null, resetsAt, hasReset: resetsAt ? Date.now() >= resetsAt.getTime() : false,
      }));
  const shares = view.breakdown.filter((s) => s.percent > 0);

  return (
    <div className="card p-5">
      <div className="mb-4 flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium text-white">Plan usage limits</h3>
        <span className="text-[11px] text-slate-500">
          {view.fromClaude ? "from Claude" : "from the status line"}
          {view.updatedAt && <> · updated <Ago date={view.updatedAt} /></>}
          {showLink && (
            <a href="#limits" className="ml-2 text-sky-400 hover:text-sky-300">
              Details →
            </a>
          )}
        </span>
      </div>

      {view.loginExpiredAt && (
        <p role="alert" className="mb-4 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-300">
          These limits stopped updating: the Claude login the agent reads them with has expired. On that computer, run{" "}
          <code className="font-mono">claude auth login</code> in a terminal, with the account you use in the Claude app.
        </p>
      )}

      <div className="space-y-4">
        {limits.map((l) => (
          <LimitRow key={l.label} limit={l} />
        ))}
      </div>

      {!view.fromClaude && !view.loginExpiredAt && limits.some((l) => l.percent == null) && (
        <p className="mt-3 text-[11px] text-slate-500">
          No reading in the current window. Log in to Claude Code once (<code>claude auth login</code>) and the agent
          reads these straight from Claude, like the app.
        </p>
      )}

      {shares.length > 0 && (
        <div className="mt-5 border-t border-white/[0.06] pt-4">
          <p className="mb-2 text-[11px] font-medium uppercase tracking-[0.08em] text-slate-500">This week's usage by product</p>
          <div className="flex h-2 overflow-hidden rounded-full bg-white/[0.06]">
            {shares.map((s, i) => (
              <div key={s.key} className={SHARE_COLORS[i % SHARE_COLORS.length]} style={{ width: `${s.percent}%` }} title={`${s.name} ${s.percent}%`} />
            ))}
          </div>
          <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-[11px] text-slate-400">
            {view.breakdown.map((s) => {
              const i = shares.findIndex((x) => x.key === s.key);
              return (
                <span key={s.key} className="flex items-center gap-1.5">
                  <span className={`inline-block h-2 w-2 rounded-full ${i >= 0 ? SHARE_COLORS[i % SHARE_COLORS.length] : "bg-slate-600"}`} />
                  {s.name} <span className="font-mono text-slate-300">{s.percent}%</span>
                  {s.percentOfLimit != null && s.percent > 0 && <span className="text-slate-600">({s.percentOfLimit}% of the limit)</span>}
                </span>
              );
            })}
          </div>
        </div>
      )}

      {view.extraUsageEnabled != null && (
        <p className="mt-4 text-[11px] text-slate-500">
          Extra usage: {view.extraUsageEnabled ? "on (pay as you go past the limits)" : "off"}
        </p>
      )}

      {showSubscription && view.subscription && <SubscriptionLine sub={view.subscription} />}
    </div>
  );
}
