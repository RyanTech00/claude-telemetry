import { useState, type FormEvent } from "react";
import { usePreferences } from "../hooks/usePreferences";
import { planRenewal, renewalDay, subscriptionProblem, untilLabel, type Subscription } from "../lib/subscription";

const dayLabel = (d: Date) => d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });

/** One line for the Plan usage limits card: "Max 5x · renews Mon 7 Dec (in 3 days)". */
export function SubscriptionLine({ sub }: { sub: Subscription }) {
  const { prefs } = usePreferences();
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
  const renewal = planRenewal(sub, prefs.notifications?.renewal_day);
  return (
    <p className="mt-4 text-[11px] text-slate-500">
      {sub.plan ?? "Claude plan"}
      {renewal && ` · renews ${dayLabel(renewal.at)} (${untilLabel(renewal.at)}${renewal.estimated ? ", estimated" : ""})`}
    </p>
  );
}

/** The plan, its state and the estimated renewal, for the Limits page. */
export function SubscriptionCard({ sub }: { sub: Subscription | null }) {
  const { prefs, save } = usePreferences();
  const [editing, setEditing] = useState(false);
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
  const next = planRenewal(sub, prefs.notifications?.renewal_day);
  const renewal = next?.at ?? null;
  const setDay = async (day: number | null) => {
    await save({ notifications: { ...prefs.notifications, renewal_day: day } });
    setEditing(false);
  };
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
          {editing ? (
            <RenewalForm current={renewal} given={!next?.estimated} onSave={setDay} onCancel={() => setEditing(false)} />
          ) : (
            <p className="text-[11px] text-slate-500">
              {next?.estimated
                ? "An estimate, from the day you subscribed: Claude doesn't share the payment date. "
                : `On day ${renewalDay(prefs.notifications?.renewal_day)} of each month, as you set it. `}
              <button onClick={() => setEditing(true)} className="text-sky-400 hover:text-sky-300">
                {next?.estimated ? "Not right? Set the date" : "Change"}
              </button>
            </p>
          )}
        </div>
      ) : null}
    </div>
  );
}

/** Asks for the date claude.ai shows, and keeps its day of the month. */
function RenewalForm({ current, given, onSave, onCancel }: { current: Date; given: boolean; onSave: (day: number | null) => Promise<void>; onCancel: () => void }) {
  const [value, setValue] = useState(current.toISOString().slice(0, 10));
  const [busy, setBusy] = useState(false);
  const run = async (day: number | null) => {
    setBusy(true);
    await onSave(day).finally(() => setBusy(false));
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const day = renewalDay(Number(value.slice(8, 10)));
    if (day) void run(day);
  };
  return (
    <form onSubmit={submit} className="space-y-2">
      <label className="block text-[11px] text-slate-400">
        Next renewal, as in{" "}
        <a href="https://claude.ai/settings/billing" target="_blank" rel="noreferrer" className="text-sky-400 hover:text-sky-300">
          claude.ai → Settings → Billing
        </a>
        <input
          type="date"
          required
          value={value}
          onChange={(e) => setValue(e.target.value)}
          className="mt-1 block w-full rounded-lg border border-white/[0.08] bg-white/[0.02] px-3 py-1.5 text-xs text-white outline-none focus:border-sky-500/50"
        />
      </label>
      <div className="flex flex-wrap items-center gap-3 text-[11px]">
        <button type="submit" disabled={busy} className="rounded-lg bg-sky-500 px-3 py-1.5 font-medium text-white hover:bg-sky-600 disabled:opacity-40">
          {busy ? "Saving..." : "Save"}
        </button>
        <button type="button" onClick={onCancel} className="text-slate-400 hover:text-slate-200">Cancel</button>
        {given && (
          <button type="button" disabled={busy} onClick={() => void run(null)} className="ml-auto text-slate-500 hover:text-slate-300">
            Use the estimate
          </button>
        )}
      </div>
    </form>
  );
}
