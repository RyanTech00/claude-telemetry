import { nextRenewal, subscriptionProblem, untilLabel, type Subscription } from "../lib/subscription";

const dayLabel = (d: Date) => d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });

/** One line for the Plan usage limits card: "Max 5x · renews Mon 7 Dec (in 3 days)". */
export function SubscriptionLine({ sub }: { sub: Subscription }) {
  const problem = subscriptionProblem(sub);
  if (problem) {
    return (
      <p className="mt-4 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-300">
        {sub.plan ?? "Claude plan"}: {problem} Check it on{" "}
        <a href="https://claude.ai/settings/billing" target="_blank" rel="noreferrer" className="underline">
          claude.ai
        </a>
        .
      </p>
    );
  }
  const renewal = sub.startedAt && sub.status === "active" ? nextRenewal(sub.startedAt) : null;
  return (
    <p className="mt-4 text-[11px] text-slate-500">
      {sub.plan ?? "Claude plan"}
      {renewal && ` · renews ${dayLabel(renewal)} (${untilLabel(renewal)}, estimated)`}
    </p>
  );
}

/** The plan, its state and the estimated renewal, for the Limits page. */
export function SubscriptionCard({ sub }: { sub: Subscription | null }) {
  if (!sub) {
    return (
      <div className="card p-5">
        <h3 className="text-sm font-medium text-white">Subscription</h3>
        <p className="mt-3 text-xs text-slate-500">
          Shows up after the agent's next sync from Claude (agent 0.4.0 with Claude Code logged in).
        </p>
      </div>
    );
  }
  const problem = subscriptionProblem(sub);
  const renewal = sub.startedAt && sub.status === "active" ? nextRenewal(sub.startedAt) : null;
  const daysLeft = renewal ? (renewal.getTime() - Date.now()) / 86_400_000 : null;

  return (
    <div className="card p-5">
      <div className="flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium text-white">Subscription</h3>
        <span
          className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
            problem ? "bg-rose-500/20 text-rose-300" : "bg-emerald-500/20 text-emerald-300"
          }`}
        >
          {problem ? "Needs attention" : sub.status === "active" ? "Active" : sub.status ?? "Unknown"}
        </span>
      </div>
      <p className="mt-3 font-mono text-2xl font-semibold text-white">{sub.plan ?? "Claude plan"}</p>

      {problem ? (
        <p className="mt-2 text-xs text-rose-300">
          {problem} Claude may stop working until it's fixed on{" "}
          <a href="https://claude.ai/settings/billing" target="_blank" rel="noreferrer" className="underline">
            claude.ai
          </a>
          .
        </p>
      ) : renewal ? (
        <div className="mt-2 space-y-2 text-xs">
          <p className="text-slate-300">
            Renews <span className="font-medium text-white">{dayLabel(renewal)}</span>{" "}
            <span className={daysLeft != null && daysLeft <= 3 ? "text-amber-400" : "text-slate-500"}>({untilLabel(renewal)})</span>
          </p>
          <p className="text-[11px] text-slate-600">
            Estimated from the day you subscribed ({sub.startedAt?.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" })}),
            assuming monthly billing. Claude doesn't say whether it was set to stop: if you cancelled on claude.ai, the plan
            ends that day instead.
          </p>
        </div>
      ) : null}
    </div>
  );
}
