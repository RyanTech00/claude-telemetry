import { useState, useEffect, useCallback } from "react";
import { fetchMachines, deleteMachine, downloadExport, fetchNotificationHistory, fetchProjectCosts, testWebhook } from "../lib/api";
import type { NotificationPrefs, SentAlert, UserPreferences } from "../lib/api";
import { getStatusDisplay, formatDateTime, formatRelative } from "../lib/machineStatus";
import { usePreferences } from "../hooks/usePreferences";
import { PLAN_COSTS, planCost } from "../lib/subscription";
import { daysAgo, today } from "../lib/dateUtils";
import { ConfirmDeleteModal } from "../components/ConfirmDeleteModal";
import { MachineAccess } from "../components/MachineAccess";
import { RetentionSection } from "../components/RetentionSection";
import { DatabaseSection } from "../components/DatabaseSection";
import { VersionsSection } from "../components/VersionsSection";
import { AppearanceSection } from "../components/AppearanceSection";
import { TelegramSetup } from "../components/TelegramSetup";

interface Machine {
  id: string;
  name: string;
  os: string | null;
  hostname: string | null;
  last_sync_at: string | null;
  sync_interval_minutes?: number | null;
  is_active: boolean;
  created_at: string;
  /** Last time it used its own key; null: it still has the project's full key (migration 011) */
  own_key_at?: string | null;
  read_all?: boolean;
}

const DEFAULT_NOTIF: NotificationPrefs = {
  webhook_url: null,
  webhook_enabled: false,
  types: { project_budget: true, rate_limit: true, subscription: true, release: true },
};

const CHANNEL_LABEL: Record<string, string> = { telegram: "Telegram", webhook: "Webhook" };

/** The last alerts that went out, so you can see the checks are running. */
function RecentAlerts() {
  const [history, setHistory] = useState<SentAlert[] | null>(null);
  useEffect(() => {
    fetchNotificationHistory()
      .then((r) => setHistory(Array.isArray(r.history) ? r.history : []))
      .catch(() => setHistory([]));
  }, []);
  if (!history) return null;
  return (
    <div className="rounded-xl border border-white/[0.06] p-3">
      <p className="text-xs font-medium text-slate-200">Recent alerts</p>
      {history.length === 0 ? (
        <p className="mt-1 text-[11px] text-slate-500">None yet. Alerts show here once one goes out.</p>
      ) : (
        <ul className="mt-2 space-y-1">
          {history.slice(0, 8).map((h, i) => (
            <li key={`${h.sent_at}-${i}`} className="flex items-baseline gap-2 text-[11px]">
              <span className="truncate text-slate-300">{h.title || h.type}</span>
              <span className="ml-auto shrink-0 text-slate-500">
                {CHANNEL_LABEL[h.channel] ?? h.channel} · {formatRelative(h.sent_at)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function NotificationsSection({ prefs, save }: { prefs: { notifications?: NotificationPrefs }; save: (data: Record<string, unknown>) => void }) {
  const notif = { ...DEFAULT_NOTIF, ...prefs.notifications };
  const types = { ...DEFAULT_NOTIF.types, ...notif.types };

  const [webhookUrl, setWebhookUrl] = useState(notif.webhook_url || "");
  useEffect(() => setWebhookUrl(notif.webhook_url || ""), [notif.webhook_url]);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; text: string } | null>(null);

  const update = (patch: Partial<NotificationPrefs>) => {
    save({ notifications: { ...notif, ...patch } });
  };

  const handleSave = () => {
    update({ webhook_url: webhookUrl.trim() || null, webhook_enabled: !!webhookUrl.trim(), webhook_error: null, types });
    setTestResult(null);
  };

  const handleTest = async () => {
    if (!webhookUrl.trim()) return;
    setTesting(true);
    setTestResult(null);
    try {
      await testWebhook(webhookUrl.trim());
      setTestResult({ ok: true, text: "Test alert sent. Check the channel." });
    } catch (e) {
      setTestResult({ ok: false, text: e instanceof Error ? e.message : "The test failed. Check the URL." });
    }
    setTesting(false);
  };

  const savedOff = !!notif.webhook_url && !notif.webhook_enabled && notif.webhook_error;

  return (
    <div className="grid items-start gap-5 lg:grid-cols-2">
    <div className="card p-4 space-y-4">
      <div>
        <h3 className="text-sm font-medium">Notifications</h3>
        <p className="mt-0.5 text-xs text-slate-500">Get a message when something needs your attention. Each alert is sent once on each channel.</p>
      </div>

      <div className="space-y-2">
        <p className="text-xs text-slate-400">Send alert when:</p>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={types.project_budget}
            onChange={(e) => update({ types: { ...types, project_budget: e.target.checked } })}
            className="rounded border-white/[0.1] bg-white/[0.05]"
          />
          <span className="text-xs text-slate-300">A project reaches 90% and 100% of its monthly budget</span>
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={types.rate_limit}
            onChange={(e) => update({ types: { ...types, rate_limit: e.target.checked } })}
            className="rounded border-white/[0.1] bg-white/[0.05]"
          />
          <span className="text-xs text-slate-300">A plan limit (5-hour, weekly or a model's weekly) reaches 90% and 100%, or the limits stop updating</span>
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={types.subscription !== false}
            onChange={(e) => update({ types: { ...types, subscription: e.target.checked } })}
            className="rounded border-white/[0.1] bg-white/[0.05]"
          />
          <span className="text-xs text-slate-300">Claude plan renews in 3 days and the day before, or has a payment problem</span>
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            checked={types.release !== false}
            onChange={(e) => update({ types: { ...types, release: e.target.checked } })}
            className="rounded border-white/[0.1] bg-white/[0.05]"
          />
          <span className="text-xs text-slate-300">A new version is released (Telegram adds a button to update the agents)</span>
        </label>
      </div>

      <RecentAlerts />

      <p className="text-[10px] text-slate-600">
        Checked every 15 minutes while an agent (0.5.1 or newer) is running. An external scheduler can also POST to{" "}
        <code className="text-slate-400">/api/cron-check-notifications</code> with the{" "}
        <code className="text-slate-400">X-Cron-Secret</code> header.
      </p>
    </div>

    <div className="card p-4 space-y-4">
      <div>
        <h3 className="text-sm font-medium">Where to send them</h3>
        <p className="mt-0.5 text-xs text-slate-500">Telegram, a webhook, or both.</p>
      </div>
      <TelegramSetup />
      <div className="rounded-xl border border-white/[0.06] p-3 space-y-3">
      <p className="text-xs font-medium text-slate-200">Webhook <span className="font-normal text-slate-500">· Discord, Slack or any JSON endpoint</span></p>
      <div>
        <label className="sr-only">Webhook URL</label>
        <input
          type="url"
          value={webhookUrl}
          onChange={(e) => setWebhookUrl(e.target.value)}
          placeholder="https://discord.com/api/webhooks/..."
          className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-1.5 text-xs font-mono outline-none focus:border-sky-500/50"
        />
      </div>

      <div className="flex gap-2">
        <button
          onClick={handleTest}
          disabled={testing || !webhookUrl.trim()}
          className="rounded-lg border border-white/[0.06] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04] disabled:opacity-50"
        >
          {testing ? "Sending…" : "Send test"}
        </button>
        <button
          onClick={handleSave}
          className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600"
        >
          Save
        </button>
      </div>

      {testResult && (
        <p className={`text-[11px] ${testResult.ok ? "text-emerald-400" : "text-rose-400"}`}>{testResult.text}</p>
      )}
      {savedOff && notif.webhook_error && (
        <p className="text-[11px] text-rose-400">
          Alerts to this webhook stopped {formatRelative(notif.webhook_error.at)}: {notif.webhook_error.message}
        </p>
      )}
      </div>
    </div>
    </div>
  );
}

const TABS = [
  { id: "general", label: "General" },
  { id: "alerts", label: "Alerts" },
  { id: "budgets", label: "Budgets" },
  { id: "machines", label: "Machines & versions" },
  { id: "data", label: "Data" },
] as const;
type Tab = (typeof TABS)[number]["id"];

const HAND_PICKED: Array<{ value: string; label: string; cost: number | null }> = [
  { value: "none", label: "Not selected", cost: null },
  ...Object.entries(PLAN_COSTS).map(([name, cost]) => ({
    value: name.toLowerCase().replace(" ", ""),
    label: `${name} ($${cost}/mo)`,
    cost,
  })),
];

/** What you pay for Claude. It follows the plan Claude reports; a custom price is for anything else. */
function PlanSection({ prefs, save }: { prefs: UserPreferences; save: (data: Partial<UserPreferences>) => void }) {
  const detected = prefs.plan_detected ?? null;
  const price = planCost(detected);
  const custom = prefs.plan_name === "custom";
  // Only while Claude's plan (or its price) isn't known is there something to pick.
  const pick = !custom && price == null;

  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">Your plan</h3>
      <p className="mb-3 mt-0.5 text-xs text-slate-500">Used to compare what you pay with API prices.</p>

      {!custom && price != null && (
        <div className="flex items-baseline justify-between gap-3">
          <p className="font-mono text-xl font-semibold text-white">
            {detected} <span className="text-sm font-normal text-slate-400">${price}/mo</span>
          </p>
          <span className="rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-medium text-emerald-300">Detected</span>
        </div>
      )}

      {pick && (
        <>
          <p className="mb-2 text-xs text-slate-400">
            {detected
              ? `Claude says you're on ${detected}, which has no fixed price here. Enter what you pay.`
              : "Detected from Claude after the agent's next sync. Until then you can pick it:"}
          </p>
          {!detected && (
            <select
              value={prefs.plan_name === "auto" || !prefs.plan_name ? "none" : prefs.plan_name}
              onChange={(e) =>
                save({ plan_name: e.target.value, plan_cost: HAND_PICKED.find((p) => p.value === e.target.value)?.cost ?? null })
              }
              aria-label="Select plan"
              className="w-full rounded-lg border border-white/[0.06] bg-slate-800 px-3 py-1.5 text-sm text-white outline-none"
            >
              {HAND_PICKED.map((p) => (
                <option key={p.value} value={p.value}>{p.label}</option>
              ))}
            </select>
          )}
        </>
      )}

      {custom && (
        <label className="block text-xs text-slate-400">
          What you pay per month ($)
          <input
            type="number"
            min="0"
            step="any"
            defaultValue={prefs.plan_cost ?? ""}
            onBlur={(e) => {
              const val = e.target.value ? parseFloat(e.target.value) : null;
              if (val !== prefs.plan_cost) save({ plan_cost: val });
            }}
            placeholder="150"
            className="mt-1 w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-1.5 text-sm font-mono text-white outline-none focus:border-sky-500/50"
          />
        </label>
      )}

      <button
        onClick={() => save(custom ? { plan_name: "auto", plan_cost: price } : { plan_name: "custom", plan_cost: prefs.plan_cost })}
        className="mt-3 text-[11px] font-medium text-sky-400 hover:text-sky-300"
      >
        {custom ? `Use the detected plan${detected ? ` (${detected})` : ""}` : "I pay a different price"}
      </button>
    </div>
  );
}

export function Settings({ section }: { section?: string }) {
  const tab: Tab = TABS.find((t) => t.id === section)?.id ?? "general";
  const { prefs, save } = usePreferences();
  const [machines, setMachines] = useState<Machine[]>([]);
  const [loading, setLoading] = useState(true);
  const [deleteTarget, setDeleteTarget] = useState<{ id: string; name: string } | null>(null);
  const [dailyThreshold, setDailyThreshold] = useState("");
  const [weeklyThreshold, setWeeklyThreshold] = useState("");

  // Sync local state from preferences
  useEffect(() => {
    setDailyThreshold(String(prefs.alert_thresholds?.daily || 20));
    setWeeklyThreshold(String(prefs.alert_thresholds?.weekly || 100));
  }, [prefs.alert_thresholds]);

  const loadMachines = useCallback(() => {
    setLoading(true);
    fetchMachines(false)
      .then((data) => setMachines(data as Machine[]))
      .catch((e) => { console.warn("Settings fetch failed:", e.message); })
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    loadMachines();
  }, [loadMachines]);

  const handleDelete = useCallback(async () => {
    if (!deleteTarget) return;
    try {
      await deleteMachine(deleteTarget.id);
      setDeleteTarget(null);
      loadMachines();
    } catch {
      // Error handled by api.ts
    }
  }, [deleteTarget, loadMachines]);

  const [allowedEmails, setAllowedEmails] = useState<string[]>([]);

  useEffect(() => {
    fetch("/api/config", {
      headers: { Authorization: `Bearer ${localStorage.getItem("claude_tracker_token") || ""}` },
    })
      .then((r) => (r.ok ? r.json() : null))
      // An error response has no allowed_emails: keep the list empty instead of
      // crashing the whole Settings page on `undefined.length`.
      .then((data: { allowed_emails?: string[] } | null) =>
        setAllowedEmails(Array.isArray(data?.allowed_emails) ? data.allowed_emails : []),
      )
      .catch((e) => { console.warn("Settings fetch failed:", e.message); });
  }, []);

  const saveThresholds = () => {
    save({
      alert_thresholds: {
        daily: parseFloat(dailyThreshold) || 0,
        weekly: parseFloat(weeklyThreshold) || 0,
      },
    });
  };

  // Project budgets
  // Projects from the last 90 days, most expensive first.
  const [projectCosts, setProjectCosts] = useState<Array<{ project: string; total_cost: number }>>([]);
  const [budgets, setBudgets] = useState<Record<string, string>>({});
  const [budgetSearch, setBudgetSearch] = useState("");
  const [showAllBudgets, setShowAllBudgets] = useState(false);

  useEffect(() => {
    const dateRange = { start: daysAgo(90), end: today() };
    fetchProjectCosts(dateRange.start, dateRange.end)
      .then((data) => {
        const arr = (data as Array<{ project: string; total_cost: number }>)
          .map((p) => ({ project: p.project, total_cost: Number(p.total_cost) || 0 }))
          .sort((a, b) => b.total_cost - a.total_cost);
        setProjectCosts(arr);
      })
      .catch((e) => { console.warn("Settings fetch failed:", e.message); });
  }, []);

  // Which rows to show: when searching, every match; otherwise the top 10 by cost
  // plus every project that already has a budget (so none is ever hidden), or all.
  const BUDGET_TOP_N = 10;
  const budgetRows = (() => {
    const q = budgetSearch.trim().toLowerCase();
    const known = new Set(projectCosts.map((p) => p.project));
    // Budgets for projects with no usage in the last 90 days stay editable.
    const all = [
      ...projectCosts,
      ...Object.keys(budgets)
        .filter((name) => !known.has(name))
        .map((name) => ({ project: name, total_cost: 0 })),
    ];
    if (q) return all.filter((p) => p.project.toLowerCase().includes(q));
    if (showAllBudgets) return all;
    return all.filter((p, i) => i < BUDGET_TOP_N || (budgets[p.project] ?? "") !== "");
  })();
  const budgetTotal = projectCosts.length + Object.keys(budgets).filter((n) => !projectCosts.some((p) => p.project === n)).length;

  // Sync budgets from preferences
  useEffect(() => {
    if (prefs.project_budgets) {
      const b: Record<string, string> = {};
      for (const [k, v] of Object.entries(prefs.project_budgets)) {
        b[k] = String(v);
      }
      setBudgets(b);
    }
  }, [prefs.project_budgets]);

  const saveBudgets = () => {
    const parsed: Record<string, number> = {};
    for (const [k, v] of Object.entries(budgets)) {
      const num = parseFloat(v);
      if (num > 0) parsed[k] = num;
    }
    save({ project_budgets: parsed });
  };

  return (
    <div className="mx-auto max-w-5xl space-y-5">
      <h2 className="text-xl font-semibold">Settings</h2>

      <div role="tablist" aria-label="Settings" className="flex gap-1 overflow-x-auto overflow-y-hidden border-b border-white/[0.06]">
        {TABS.map((t) => (
          <a
            key={t.id}
            href={`#settings/${t.id}`}
            role="tab"
            aria-selected={tab === t.id}
            className={`-mb-px shrink-0 border-b-2 px-3 py-2 text-xs font-medium transition-colors ${
              tab === t.id ? "border-sky-400 text-white" : "border-transparent text-slate-400 hover:text-slate-200"
            }`}
          >
            {t.label}
          </a>
        ))}
      </div>

      {tab === "general" && (
        <div className="grid items-start gap-5 lg:grid-cols-2">
          <div className="lg:col-span-2"><AppearanceSection /></div>
          <PlanSection prefs={prefs} save={save} />
      {/* Authorized emails */}
      <div className="card p-4">
        <h3 className="mb-3 text-sm font-medium">Authorized Emails</h3>
        {allowedEmails.length > 0 ? (
          <ul className="space-y-1">
            {allowedEmails.map((email, i) => (
              <li key={i} className="text-xs font-mono text-slate-300">{email}</li>
            ))}
          </ul>
        ) : (
          <p className="text-xs text-slate-500">None found. Without ALLOWED_EMAILS nobody can sign in.</p>
        )}
        <p className="mt-3 text-[10px] text-slate-600">
          To add or remove emails, update the ALLOWED_EMAILS secret in Cloudflare:{" "}
          <code className="text-slate-400">npx wrangler pages secret put ALLOWED_EMAILS</code>
        </p>
      </div>
      {/* About */}
      <div className="card p-4">
        <h3 className="mb-2 text-sm font-medium">About</h3>
        <p className="text-xs text-slate-400">
          Claude Telemetry v{__APP_VERSION__}
        </p>
        <p className="mt-1 text-xs text-slate-500">
          Open-source centralized token usage tracking for Claude Code.
        </p>
      </div>
        </div>
      )}

      {tab === "alerts" && (
        <>
          <NotificationsSection prefs={prefs} save={save} />
      {/* Alert thresholds */}
      <div className="card p-4">
        <h3 className="mb-1 text-sm font-medium">Spending warnings in the dashboard</h3>
        <p className="mb-3 text-xs text-slate-500">Adds a red number next to Insights in the menu when you spend more than this. Not sent to Telegram.</p>
        <div className="grid grid-cols-2 gap-4">
          <div>
            <label className="block text-xs text-slate-400 mb-1">
              Daily cost alert ($)
            </label>
            <input
              type="number"
              value={dailyThreshold}
              onChange={(e) => setDailyThreshold(e.target.value)}
              className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-1.5 text-sm font-mono outline-none focus:border-sky-500/50"
            />
          </div>
          <div>
            <label className="block text-xs text-slate-400 mb-1">
              Weekly cost alert ($)
            </label>
            <input
              type="number"
              value={weeklyThreshold}
              onChange={(e) => setWeeklyThreshold(e.target.value)}
              className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-1.5 text-sm font-mono outline-none focus:border-sky-500/50"
            />
          </div>
        </div>
        <button
          onClick={saveThresholds}
          className="mt-3 rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600"
        >
          Save Thresholds
        </button>
      </div>
        </>
      )}

      {tab === "budgets" && (
        <>
      {/* Project Budgets */}
      <div className="card p-4">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-medium">Project Budgets</h3>
          {budgetTotal > 0 && (
            <input
              type="search"
              value={budgetSearch}
              onChange={(e) => setBudgetSearch(e.target.value)}
              placeholder={`Search ${budgetTotal} projects...`}
              aria-label="Search projects"
              className="w-48 rounded-lg border border-white/[0.06] bg-white/[0.02] px-2.5 py-1 text-xs outline-none placeholder:text-slate-600 focus:border-sky-500/50"
            />
          )}
        </div>
        {budgetTotal > 0 ? (
          <>
            <div className="mb-1 flex items-center gap-3 text-[10px] text-slate-600">
              <span className="flex-1">Project</span>
              <span className="w-20 text-right">Last 90 days</span>
              <span className="w-[7.5rem] text-right">Monthly budget</span>
            </div>
            <div className="space-y-2">
              {budgetRows.map(({ project: name, total_cost }) => (
                <div key={name} className="flex items-center gap-3">
                  <span className="flex-1 text-xs truncate" title={name}>{name}</span>
                  <span className="w-20 text-right font-mono text-[10px] text-slate-500">
                    ${total_cost.toFixed(2)}
                  </span>
                  <div className="flex items-center gap-1">
                    <span className="text-xs text-slate-500">$</span>
                    <input
                      type="number"
                      min="0"
                      step="any"
                      value={budgets[name] || ""}
                      onChange={(e) => setBudgets((b) => ({ ...b, [name]: e.target.value }))}
                      placeholder="—"
                      aria-label={`Monthly budget for ${name}`}
                      className="w-20 rounded border border-white/[0.06] bg-white/[0.02] px-2 py-1 text-xs font-mono outline-none focus:border-sky-500/50"
                    />
                    <span className="text-[10px] text-slate-600">/mo</span>
                  </div>
                </div>
              ))}
              {budgetRows.length === 0 && (
                <p className="py-2 text-xs text-slate-500">No projects match.</p>
              )}
            </div>
            <div className="mt-3 flex items-center gap-3">
              <button
                onClick={saveBudgets}
                className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600"
              >
                Save Budgets
              </button>
              {!budgetSearch.trim() && budgetTotal > BUDGET_TOP_N && (
                <button
                  onClick={() => setShowAllBudgets((v) => !v)}
                  className="text-[11px] font-medium text-sky-400 hover:text-sky-300"
                >
                  {showAllBudgets ? `Show top ${BUDGET_TOP_N} by cost` : `Show all ${budgetTotal} projects`}
                </button>
              )}
            </div>
          </>
        ) : (
          <p className="text-xs text-slate-500">No projects found. Sync data first.</p>
        )}
        <p className="mt-2 text-[10px] text-slate-600">
          Projects without a budget won't trigger alerts. Clear a field to remove its budget.
        </p>
      </div>
        </>
      )}

      {tab === "machines" && (
        <>
      {/* Machines list */}
      <div className="card p-4">
        <h3 className="mb-3 text-sm font-medium">Registered Machines</h3>
        {loading ? (
          <p className="text-xs text-slate-500">Loading...</p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-xs">
              <thead>
                <tr className="border-b border-white/[0.06] text-slate-500">
                  <th className="pb-2 text-left font-medium">Name</th>
                  <th className="pb-2 text-left font-medium">OS</th>
                  <th className="pb-2 text-left font-medium">Hostname</th>
                  <th className="pb-2 text-left font-medium">Last Sync</th>
                  <th className="pb-2 text-left font-medium">Status</th>
                  <th className="pb-2 text-right font-medium"></th>
                </tr>
              </thead>
              <tbody>
                {machines.map((m) => {
                  const badge = getStatusDisplay(m.last_sync_at, undefined, m.sync_interval_minutes);
                  return (
                    <tr
                      key={m.id}
                      className="border-b border-white/[0.03] hover:bg-white/[0.02]"
                    >
                      <td className="py-2 font-medium">{m.name}</td>
                      <td className="py-2 text-slate-400">{m.os || "—"}</td>
                      <td className="py-2 font-mono text-slate-400">
                        {m.hostname || "—"}
                      </td>
                      <td className="py-2 font-mono text-slate-400">
                        {formatDateTime(m.last_sync_at) || "never"}
                      </td>
                      <td className="py-2">
                        <div className="flex items-center gap-1.5">
                          <span className={`inline-flex h-2 w-2 rounded-full ${badge.color}`} />
                          <span className="text-slate-500">{badge.label}</span>
                        </div>
                      </td>
                      <td className="py-2 text-right">
                        <button
                          onClick={() => setDeleteTarget({ id: m.id, name: m.name })}
                          className="rounded px-2 py-1 text-[10px] font-medium text-rose-400 hover:bg-rose-500/10"
                        >
                          Delete
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </div>
          <MachineAccess machines={machines} onChange={loadMachines} />
          <VersionsSection />
        </>
      )}

      {tab === "data" && (
        <div className="grid items-start gap-5 lg:grid-cols-2">
          <div className="space-y-5">
            <DatabaseSection />
      {/* Export */}
      <div className="card p-4">
        <h3 className="mb-3 text-sm font-medium">Export Data</h3>
        <div className="flex flex-wrap gap-2">
          <button
            onClick={() => downloadExport("daily", "csv")}
            className="rounded-lg border border-white/[0.06] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04]"
          >
            Export Daily (CSV)
          </button>
          <button
            onClick={() => downloadExport("sessions", "csv")}
            className="rounded-lg border border-white/[0.06] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04]"
          >
            Export Sessions (CSV)
          </button>
          <button
            onClick={() => downloadExport("daily", "json")}
            className="rounded-lg border border-white/[0.06] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04]"
          >
            Export JSON
          </button>
        </div>
      </div>
          </div>
          <RetentionSection />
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
