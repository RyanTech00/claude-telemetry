/**
 * POST /api/cron-check-notifications
 *
 * The alert checks. From 0.5.1 the agents ask for them (POST /api/agent-check,
 * at most once every 10 minutes); an external scheduler can still call this
 * with the X-Cron-Secret header. Checks (see _shared/alerts.ts for the wording):
 *   1. A project at 90% / 100% of its monthly budget (calendar month)
 *   2. A plan limit (5-hour, weekly, a model's weekly) at 90% / 100%
 *   3. The Claude plan: renews in 3 days / within a day, or has a payment
 *      problem, is paused or no longer active
 *   4. A new release is out, with an "Update agents now" button on Telegram
 *
 * Each alert goes out once per channel (webhook, Telegram): a channel that
 * failed gets it on a later run, and one that refuses for good (deleted webhook,
 * blocked bot) is turned off with the reason shown in Settings. Telegram can be
 * muted for a while from the chat.
 *
 * Also runs the data retention policy (migration 007). apply_retention() is a
 * no-op unless it last ran more than 20 h ago, so this runs it once a day.
 */

import { rateLimitView } from "../../src/lib/rateLimits";
import { parseSubscription } from "../../src/lib/subscription";
import { DASHBOARD_VERSION } from "../_shared/version.generated";
import { loadMachines } from "../_shared/agentUpdates";
import { compareVersions, latestRelease, releaseMessage, type Release } from "../_shared/releases";
import { ensureWebhook, saveTelegram, type TelegramConfig } from "../_shared/telegramWebhook";
import { sendTelegramMessage, sendWebhook, toTelegram, zoneOf, dayIn, type Alert, type SendResult } from "../_shared/alertFormat";
import { budgetAlerts, limitAlerts, subscriptionAlerts } from "../_shared/alerts";
import { latestLimits } from "../_shared/telegramCommands";

export { RESET_TIP } from "../_shared/alerts";

export interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  CRON_SECRET?: string;
  GITHUB_REPO?: string;
}

export interface NotifPrefs {
  webhook_url: string | null;
  webhook_enabled: boolean;
  types: { project_budget: boolean; rate_limit: boolean; subscription?: boolean; release?: boolean };
  /** The browser's IANA zone, saved by Settings: dates in alerts are in it. */
  time_zone?: string | null;
  /** Set when the webhook refused for good (deleted); cleared on Save. */
  webhook_error?: { at: string; message: string } | null;
}

interface UserRow {
  user_id: string;
  project_budgets: Record<string, number>;
  notifications: NotifPrefs;
  telegram?: TelegramConfig | null;
}

const KEY_HEADERS = (env: Env) => ({
  apikey: env.SUPABASE_SERVICE_KEY,
  Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
});

async function supabaseGet(env: Env, path: string): Promise<unknown> {
  const res = await fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, { headers: KEY_HEADERS(env) });
  return res.ok ? res.json() : null;
}

async function supabaseRpc(env: Env, fn: string, params: Record<string, unknown>): Promise<unknown> {
  const res = await fetch(`${env.SUPABASE_URL}/rest/v1/rpc/${fn}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...KEY_HEADERS(env) },
    body: JSON.stringify(params),
  });
  return res.ok ? res.json() : null;
}

async function supabaseInsert(env: Env, table: string, row: Record<string, unknown>): Promise<void> {
  await fetch(`${env.SUPABASE_URL}/rest/v1/${table}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...KEY_HEADERS(env) },
    body: JSON.stringify(row),
  });
}

const DAY_MS = 86_400_000;
// Subscription info older than this is not trusted for alerts (the agent asks every 6 h).
const SUBSCRIPTION_MAX_AGE_MS = 3 * DAY_MS;
// Every alert type names one event (see _shared/alerts.ts); this only bounds the lookup.
const HISTORY_DAYS = 400;

/** Whether this alert already went out on this channel. */
async function alreadySent(env: Env, userId: string, type: string, channel: string): Promise<boolean> {
  const q = new URLSearchParams({
    user_id: `eq.${userId}`,
    type: `eq.${type}`,
    channel: `eq.${channel}`,
    sent_at: `gte.${new Date(Date.now() - HISTORY_DAYS * DAY_MS).toISOString()}`,
    select: "id",
    limit: "1",
  });
  const rows = await supabaseGet(env, `notification_history?${q}`);
  return Array.isArray(rows) && rows.length > 0;
}

/** What one run reads once and every user's checks share. */
interface Shared {
  release: Release | null;
  limits: Record<string, unknown> | null;
  /** Month-to-date cost per project, per first-of-month date (zones can differ). */
  spend: Map<string, Promise<Array<{ project: string; cost: number }>>>;
}

function monthSpend(env: Env, shared: Shared, tz: string, now: Date) {
  const today = dayIn(now, tz);
  const start = `${today.slice(0, 7)}-01`;
  const key = `${start}|${today}`;
  let p = shared.spend.get(key);
  if (!p) {
    p = supabaseRpc(env, "get_project_costs", { p_start_date: start, p_end_date: today }).then((rows) =>
      Array.isArray(rows)
        ? (rows as Array<{ project: string; total_cost: number }>).map((r) => ({ project: r.project, cost: Number(r.total_cost) || 0 }))
        : [],
    );
    shared.spend.set(key, p);
  }
  return p;
}

async function checkAlerts(env: Env, user: UserRow, shared: Shared, now = new Date()): Promise<Alert[]> {
  const alerts: Alert[] = [];
  const types = user.notifications?.types || {};
  const tz = zoneOf(user.notifications?.time_zone);

  // 1. Project budgets at 90% / 100% this month
  if (types.project_budget !== false && Object.keys(user.project_budgets || {}).length > 0) {
    alerts.push(...budgetAlerts(await monthSpend(env, shared, tz, now), user.project_budgets, tz, now));
  }

  // 2. Plan limits at 90% / 100%, once per window
  if (types.rate_limit !== false && shared.limits) {
    alerts.push(...limitAlerts(rateLimitView(shared.limits, now.getTime()), tz, now));
  }

  // 3. The Claude plan: renewal reminders and problems
  if (types.subscription !== false && shared.limits?.source === "claude") {
    const sub = parseSubscription(shared.limits.details);
    if (sub?.checkedAt && now.getTime() - sub.checkedAt.getTime() <= SUBSCRIPTION_MAX_AGE_MS) {
      alerts.push(...subscriptionAlerts(sub, tz, now));
    }
  }

  // 4. A new release
  if (types.release !== false && shared.release) {
    const alert = await releaseAlert(env, shared.release);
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
  const agents = machines.filter((m) => m.agent_version && compareVersions(m.agent_version, release.version) < 0).map((m) => m.name);
  return {
    type: `release_${release.version}`,
    level: "release",
    title: `Claude Telemetry ${release.version} is out`,
    text:
      `A new version is out. You have dashboard **${DASHBOARD_VERSION}**` +
      (agents.length ? ` and ${agents.length === 1 ? "an agent" : `${agents.length} agents`} to update (${agents.join(", ")}).` : "."),
    fields: [
      { name: "Version", value: release.version },
      { name: "Dashboard", value: DASHBOARD_VERSION },
    ],
    link: { path: release.url, label: "Read the release notes" },
    telegram: { text: msg.text, reply_markup: msg.reply_markup },
  };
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

/** A channel that refuses for good is turned off, with the reason shown in Settings. */
async function channelGone(env: Env, user: UserRow, channel: "webhook" | "telegram", message: string): Promise<void> {
  const at = new Date().toISOString();
  if (channel === "telegram" && user.telegram) {
    user.telegram = { ...user.telegram, enabled: false, last_error: { at, message } };
    await saveTelegram(env, user.user_id, user.telegram);
    return;
  }
  user.notifications = { ...user.notifications, webhook_enabled: false, webhook_error: { at, message } };
  await fetch(`${env.SUPABASE_URL}/rest/v1/user_preferences?user_id=eq.${encodeURIComponent(user.user_id)}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json", ...KEY_HEADERS(env) },
    body: JSON.stringify({ notifications: user.notifications, updated_at: at }),
  });
}

/** Everything one run does: alerts on every channel, then the daily retention. */
export async function runChecks(env: Env, origin: string): Promise<ChecksResult> {
  const users = await loadUsers(env);
  const [release, limits] = await Promise.all([latestRelease(env), latestLimits(env)]);
  const shared: Shared = { release, limits, spend: new Map() };
  const now = new Date();
  const dashboardUrl = origin.startsWith("https://") ? origin : null;

  let totalSent = 0;

  for (const user of users) {
    const notif = user.notifications;
    const webhookOn = !!notif?.webhook_enabled && !!notif.webhook_url;
    let tg = user.telegram;
    const muted = !!tg?.muted_until && Date.parse(tg.muted_until) > now.getTime();
    const telegramOn = !!tg?.enabled && !!tg.bot_token && tg.chat_id != null && !muted;
    if (!webhookOn && !telegramOn) continue;

    // Chats linked before the webhook existed get it here, so the buttons and commands work.
    if (telegramOn && tg) tg = user.telegram = (await ensureWebhook(env, user.user_id, tg, origin)) ?? tg;

    const alerts = await checkAlerts(env, user, shared, now);

    for (const alert of alerts) {
      const channels: Array<["webhook" | "telegram", () => Promise<SendResult>]> = [];
      if (webhookOn && user.notifications.webhook_enabled) {
        channels.push(["webhook", () => sendWebhook(notif.webhook_url as string, alert, dashboardUrl)]);
      }
      if (telegramOn && tg && user.telegram?.enabled) {
        const cfg = tg;
        channels.push(["telegram", () => sendTelegramMessage(cfg.bot_token as string, cfg.chat_id as number, toTelegram(alert, dashboardUrl))]);
      }

      for (const [channel, send] of channels) {
        // Each channel on its own: one that failed gets the alert on a later run.
        if (await alreadySent(env, user.user_id, alert.type, channel)) continue;
        const sent = await send();
        if (!sent.ok) {
          if (sent.gone) await channelGone(env, user, channel, sent.error ?? "The channel refused the alert.");
          continue;
        }
        await supabaseInsert(env, "notification_history", {
          user_id: user.user_id,
          type: alert.type,
          title: alert.title,
          body: alert.text,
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
