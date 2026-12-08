/**
 * POST /api/cron-check-notifications
 *
 * Runs every 15 min: from the agents (POST /api/agent-check, from 0.5.1), or
 * from an external scheduler with the X-Cron-Secret header. Checks:
 *   1. Any project at 90%+ of monthly budget
 *   2. Rate limit (5h or weekly) at 90%+
 *   3. The Claude plan: renews in 3 days / within a day (one reminder each per
 *      renewal), or has a payment problem, is paused or no longer active.
 *   4. A new release is out (once per release), with an "Update agents now"
 *      button on Telegram.
 *
 * Sends webhook and Telegram alerts. Max 1 per type per day.
 *
 * Also runs the data retention policy (migration 007). apply_retention() is a
 * no-op unless it last ran more than 20 h ago, so this runs it once a day.
 * Protected by X-Cron-Secret header.
 */

import { nextRenewal, parseSubscription, subscriptionProblem, untilLabel } from "../../src/lib/subscription";
import { DASHBOARD_VERSION } from "../_shared/version.generated";
import { loadMachines } from "../_shared/agentUpdates";
import { compareVersions, latestRelease, releaseMessage, type Release } from "../_shared/releases";
import { ensureWebhook } from "../_shared/telegramWebhook";

export interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  CRON_SECRET?: string;
  GITHUB_REPO?: string;
}

interface NotifPrefs {
  webhook_url: string | null;
  webhook_enabled: boolean;
  types: { project_budget: boolean; rate_limit: boolean; subscription?: boolean; release?: boolean };
}

interface TelegramConfig {
  bot_token?: string | null;
  chat_id?: number | null;
  enabled?: boolean;
}

interface UserRow {
  user_id: string;
  project_budgets: Record<string, number>;
  notifications: NotifPrefs;
  telegram?: TelegramConfig | null;
}

interface Alert {
  type: string;
  title: string;
  description: string;
  fields: Array<{ name: string; value: string; inline: boolean }>;
  color: number;
  url_path: string;
  /** Telegram gets this text and these buttons instead of the generic layout. */
  telegram?: { text: string; reply_markup?: unknown };
}

async function supabaseGet(env: Env, path: string): Promise<unknown> {
  const res = await fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, {
    headers: {
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
    },
  });
  return res.json();
}

async function supabaseRpc(env: Env, fn: string, params: Record<string, unknown>): Promise<unknown> {
  const res = await fetch(`${env.SUPABASE_URL}/rest/v1/rpc/${fn}`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
    },
    body: JSON.stringify(params),
  });
  return res.json();
}

async function supabaseInsert(env: Env, table: string, row: Record<string, unknown>): Promise<void> {
  await fetch(`${env.SUPABASE_URL}/rest/v1/${table}`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
    },
    body: JSON.stringify(row),
  });
}

function todayISO(): string {
  return new Date().toISOString().slice(0, 10);
}

async function alreadySent(env: Env, userId: string, type: string, since: string): Promise<boolean> {
  const q = new URLSearchParams({ user_id: `eq.${userId}`, type: `eq.${type}`, sent_at: `gte.${since}`, limit: "1" });
  const rows = await supabaseGet(env, `notification_history?${q}`);
  return Array.isArray(rows) && rows.length > 0;
}

const DAY_MS = 86_400_000;
// Subscription info older than this is not trusted for alerts (the agent asks every 6 h).
const SUBSCRIPTION_MAX_AGE_MS = 3 * DAY_MS;

function utcDay(d: Date): string {
  return d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short", timeZone: "UTC" });
}

/** Renewal reminders and plan problems, from the agent's last reading from Claude. */
async function subscriptionAlerts(env: Env, now = new Date()): Promise<Alert[]> {
  const rows = await supabaseGet(env, "rate_limits?select=details&source=eq.claude&order=timestamp.desc&limit=1");
  if (!Array.isArray(rows) || rows.length === 0) return []; // none yet, or no migration 008
  const sub = parseSubscription((rows[0] as { details?: unknown }).details);
  if (!sub?.checkedAt || now.getTime() - sub.checkedAt.getTime() > SUBSCRIPTION_MAX_AGE_MS) return [];
  const plan = sub.plan ?? "Claude";

  const problem = subscriptionProblem(sub);
  if (problem) {
    return [{
      type: "subscription_problem",
      title: "Claude plan needs attention",
      description: `Your **${plan}** plan: ${problem} Claude may stop working until it's fixed on claude.ai.`,
      fields: [
        { name: "Plan", value: plan, inline: true },
        { name: "Status", value: sub.status ?? "unknown", inline: true },
        { name: "Fix it", value: "claude.ai/settings/billing", inline: true },
      ],
      color: 15548997,
      url_path: "/limits",
    }];
  }

  if (sub.status !== "active" || !sub.startedAt) return [];
  const renewal = nextRenewal(sub.startedAt, now);
  const hours = (renewal.getTime() - now.getTime()) / 3_600_000;
  if (hours > 72) return [];
  const which = hours <= 24 ? "1d" : "3d";
  return [{
    // One per renewal and reminder (see `once` in the sender).
    type: `subscription_renews_${renewal.toISOString().slice(0, 10)}_${which}`,
    title: "Claude plan renews soon",
    description:
      `Your **${plan}** plan renews **${untilLabel(renewal, now)}** (${utcDay(renewal)}, estimated). ` +
      "If you don't want it to renew, cancel on claude.ai before then; the plan then ends that day.",
    fields: [
      { name: "Plan", value: plan, inline: true },
      { name: "Renews", value: `${utcDay(renewal)} (estimated)`, inline: true },
      { name: "Manage", value: "claude.ai/settings/billing", inline: true },
    ],
    color: 3447003,
    url_path: "/limits",
  }];
}

/**
 * Claude sometimes gives free limit resets. Whether you have one is only shown
 * to Claude's own apps, so the alert reminds you to check instead of saying so.
 */
export const RESET_TIP =
  "Tip: Claude sometimes gives free limit resets. If you have one, the Claude app shows it under **Settings → Usage**, ready to use.";

async function checkAlerts(env: Env, user: UserRow, release: Release | null): Promise<Alert[]> {
  const alerts: Alert[] = [];
  const types = user.notifications?.types || {};

  // 1. Project budgets at 90%+
  if (types.project_budget !== false && Object.keys(user.project_budgets || {}).length > 0) {
    const d = new Date();
    d.setDate(d.getDate() - 30);
    const projects = await supabaseRpc(env, "get_project_costs", {
      p_start_date: d.toISOString().slice(0, 10),
      p_end_date: todayISO(),
    }) as Array<{ project: string; total_cost: number }>;

    for (const p of projects) {
      const budget = user.project_budgets[p.project];
      const cost = Number(p.total_cost) || 0;
      if (budget && cost > budget * 0.9) {
        const pct = Math.round((cost / budget) * 100);
        const daysLeft = new Date(new Date().getFullYear(), new Date().getMonth() + 1, 0).getDate() - new Date().getDate();
        alerts.push({
          type: `project_budget_${p.project}`,
          title: "Project Budget Alert",
          description: `Project **${p.project}** reached ${pct}% of monthly budget`,
          fields: [
            { name: "Spent", value: `$${cost.toFixed(0)}`, inline: true },
            { name: "Budget", value: `$${budget.toFixed(0)}`, inline: true },
            { name: "Days left", value: String(daysLeft), inline: true },
          ],
          color: pct >= 100 ? 15548997 : 16744192, // red or orange
          url_path: "/projects",
        });
      }
    }
  }

  // 2. Rate limits at 90%+
  if (types.rate_limit !== false) {
    const rows = await supabaseGet(env, "rate_limits?order=timestamp.desc&limit=1") as Array<{
      window_5h_percent: number | null;
      window_1w_percent: number | null;
    }>;

    if (rows.length > 0) {
      const r = rows[0];
      if (r.window_5h_percent != null && r.window_5h_percent > 90) {
        alerts.push({
          type: "rate_limit_5h",
          title: "Rate Limit Warning",
          description: `5-hour rate limit at **${r.window_5h_percent.toFixed(1)}%**\n\n${RESET_TIP}`,
          fields: [
            { name: "Window", value: "5-hour", inline: true },
            { name: "Usage", value: `${r.window_5h_percent.toFixed(1)}%`, inline: true },
            { name: "Status", value: r.window_5h_percent >= 100 ? "LIMIT HIT" : "Warning", inline: true },
          ],
          color: r.window_5h_percent >= 100 ? 15548997 : 16744192,
          url_path: "/insights",
        });
      }
      if (r.window_1w_percent != null && r.window_1w_percent > 90) {
        alerts.push({
          type: "rate_limit_1w",
          title: "Rate Limit Warning",
          description: `Weekly rate limit at **${r.window_1w_percent.toFixed(1)}%**\n\n${RESET_TIP}`,
          fields: [
            { name: "Window", value: "Weekly", inline: true },
            { name: "Usage", value: `${r.window_1w_percent.toFixed(1)}%`, inline: true },
            { name: "Status", value: r.window_1w_percent >= 100 ? "LIMIT HIT" : "Warning", inline: true },
          ],
          color: r.window_1w_percent >= 100 ? 15548997 : 16744192,
          url_path: "/insights",
        });
      }
    }
  }

  // 3. The Claude plan: renewal reminders and problems
  if (types.subscription !== false) {
    alerts.push(...(await subscriptionAlerts(env)));
  }

  // 4. A new release
  if (types.release !== false && release) {
    const alert = await releaseAlert(env, release);
    if (alert) alerts.push(alert);
  }

  return alerts;
}

/** Announce a release newer than this dashboard or than one of the agents. */
async function releaseAlert(env: Env, release: Release): Promise<Alert | null> {
  const machines = (await loadMachines(env)).filter((m) => m.is_active !== false);
  const behind = compareVersions(DASHBOARD_VERSION, release.version) < 0 ||
    machines.some((m) => m.agent_version && compareVersions(m.agent_version, release.version) < 0);
  if (!behind) return null;
  const msg = releaseMessage(release, DASHBOARD_VERSION, machines);
  return {
    type: `release_${release.version}`,
    title: `Claude Telemetry ${release.version} is out`,
    description: `A new version is out (you have dashboard ${DASHBOARD_VERSION}). See what's new and how to update.`,
    fields: [
      { name: "Version", value: release.version, inline: true },
      { name: "Release notes", value: release.url, inline: false },
    ],
    color: 5793266,
    url_path: "/settings",
    telegram: { text: msg.text, reply_markup: msg.reply_markup },
  };
}

async function sendWebhook(url: string, alert: Alert): Promise<boolean> {
  const isSlack = url.includes("hooks.slack.com");

  const payload = isSlack
    ? {
        text: `*${alert.title}*\n${alert.description.replace(/\*\*/g, "*")}`,
        blocks: [
          { type: "header", text: { type: "plain_text", text: alert.title } },
          { type: "section", text: { type: "mrkdwn", text: alert.description.replace(/\*\*/g, "*") } },
          {
            type: "section",
            fields: alert.fields.map((f) => ({ type: "mrkdwn", text: `*${f.name}*\n${f.value}` })),
          },
        ],
      }
    : {
        // Discord-compatible (also works as generic webhook)
        embeds: [
          {
            title: alert.title,
            description: alert.description,
            color: alert.color,
            fields: alert.fields,
            footer: { text: "claude-telemetry" },
          },
        ],
      };

  try {
    const res = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    return res.ok;
  } catch {
    return false;
  }
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

async function sendTelegram(cfg: TelegramConfig, alert: Alert): Promise<boolean> {
  if (!cfg.bot_token || cfg.chat_id == null) return false;
  if (alert.telegram) {
    try {
      const res = await fetch(`https://api.telegram.org/bot${cfg.bot_token}/sendMessage`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ chat_id: cfg.chat_id, text: alert.telegram.text, parse_mode: "HTML", disable_web_page_preview: true, reply_markup: alert.telegram.reply_markup }),
      });
      return res.ok;
    } catch {
      return false;
    }
  }
  // **bold** (Discord markdown) -> <b>bold</b>
  const desc = escapeHtml(alert.description).replace(/\*\*(.+?)\*\*/g, "<b>$1</b>");
  const fields = alert.fields.map((f) => `${escapeHtml(f.name)}: <b>${escapeHtml(f.value)}</b>`).join("\n");
  const text = `<b>${escapeHtml(alert.title)}</b>\n${desc}\n\n${fields}`;
  try {
    const res = await fetch(`https://api.telegram.org/bot${cfg.bot_token}/sendMessage`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ chat_id: cfg.chat_id, text, parse_mode: "HTML", disable_web_page_preview: true }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

async function loadUsers(env: Env): Promise<UserRow[]> {
  // The telegram column comes with migration 007; fall back without it.
  const withTelegram = await supabaseGet(env, "user_preferences?select=user_id,project_budgets,notifications,telegram");
  if (Array.isArray(withTelegram)) return withTelegram as UserRow[];
  const without = await supabaseGet(env, "user_preferences?select=user_id,project_budgets,notifications");
  return Array.isArray(without) ? (without as UserRow[]) : [];
}

export interface ChecksResult {
  ok: true;
  users_checked: number;
  notifications_sent: number;
  retention: unknown;
}

/** Everything one run does: alerts on every channel, then the daily retention. */
export async function runChecks(env: Env, origin: string): Promise<ChecksResult> {
  const users = await loadUsers(env);
  const release = await latestRelease(env);

  let totalSent = 0;

  for (const user of users) {
    const notif = user.notifications;
    const webhookOn = !!notif?.webhook_enabled && !!notif.webhook_url;
    const tg = user.telegram;
    const telegramOn = !!tg?.enabled && !!tg.bot_token && tg.chat_id != null;
    if (!webhookOn && !telegramOn) continue;

    // Chats linked before the webhook existed get it here, so the update button works.
    if (telegramOn && tg) user.telegram = (await ensureWebhook(env, user.user_id, tg, origin)) ?? tg;

    const alerts = await checkAlerts(env, user, release);

    for (const alert of alerts) {
      // Renewal reminders and releases go out once; everything else at most once a day.
      const once = alert.type.startsWith("subscription_renews_") || alert.type.startsWith("release_");
      const since = once ? new Date(Date.now() - 400 * DAY_MS).toISOString() : `${todayISO()}T00:00:00Z`;
      if (await alreadySent(env, user.user_id, alert.type, since)) continue;

      const channels: Array<[string, () => Promise<boolean>]> = [];
      if (webhookOn) channels.push(["webhook", () => sendWebhook(notif.webhook_url as string, alert)]);
      if (telegramOn && tg) channels.push(["telegram", () => sendTelegram(tg, alert)]);

      for (const [channel, send] of channels) {
        if (!(await send())) continue;
        await supabaseInsert(env, "notification_history", {
          user_id: user.user_id,
          type: alert.type,
          title: alert.title,
          body: alert.description,
          channel,
        });
        totalSent++;
      }
    }
  }

  // Data retention (daily; harmless on databases without migration 007).
  let retention: unknown = null;
  try {
    const res = await fetch(`${env.SUPABASE_URL}/rest/v1/rpc/apply_retention`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        apikey: env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
      },
      body: JSON.stringify({ p_force: false }),
    });
    retention = res.ok ? await res.json() : { error: res.status };
  } catch (e) {
    retention = { error: String(e) };
  }

  return { ok: true, users_checked: users.length, notifications_sent: totalSent, retention };
}

export const onRequestPost: PagesFunction<Env> = async (context) => {
  if (context.env.CRON_SECRET) {
    if (context.request.headers.get("X-Cron-Secret") !== context.env.CRON_SECRET) {
      return new Response(JSON.stringify({ error: "Unauthorized" }), {
        status: 401,
        headers: { "Content-Type": "application/json" },
      });
    }
  }
  const result = await runChecks(context.env, new URL(context.request.url).origin);
  return new Response(JSON.stringify(result), { headers: { "Content-Type": "application/json" } });
};
