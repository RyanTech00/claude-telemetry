/**
 * GET  /api/versions → dashboard, database and agent versions vs the latest release
 * POST /api/versions { action: "update_agents" }     ask outdated agents to update
 * POST /api/versions { action: "telegram_preview" }  send the release message to your Telegram
 */

import { isAllowed } from "../_shared/allowedEmails";
import { DASHBOARD_VERSION } from "../_shared/version.generated";
import { describe, latestUpdates, loadMachines, requestAgentUpdates } from "../_shared/agentUpdates";
import { dbStatus } from "../_shared/dbMigrations";
import { latestRelease, releaseMessage, type ReleaseEnv } from "../_shared/releases";
import { json, signedInUser, type SbEnv } from "../_shared/supabase";
import { ensureBotWebhook, loadBot, loadTelegram } from "../_shared/telegramBot";
import { ensureOwnWebhook, tg } from "../_shared/telegramWebhook";
import { rememberDashboardUrl } from "../_shared/appSettings";

type Env = SbEnv & ReleaseEnv;

export const onRequestGet: PagesFunction<Env> = async ({ env, request, waitUntil }) => {
  // The agents ask this address to run the alert checks (POST /api/agent-check).
  const remember = rememberDashboardUrl(env, new URL(request.url).origin);
  if (waitUntil) waitUntil(remember);
  else await remember;
  const [latest, machines, updates, db] = await Promise.all([
    latestRelease(env),
    loadMachines(env),
    latestUpdates(env),
    dbStatus(env).catch(() => null),
  ]);
  return json({
    dashboard: DASHBOARD_VERSION,
    latest: latest && { version: latest.version, name: latest.name, url: latest.url, published_at: latest.published_at },
    database: db && { current: db.current, latest: db.latest },
    machines: machines.map((m) => ({ ...m, update: updates.get(m.id) ?? null })),
  });
};

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  if (!(await isAllowed(env, user.email))) return json({ error: "Your account can't do this." }, 403);
  const body = (await request.json().catch(() => ({}))) as { action?: string };

  const latest = await latestRelease(env);
  if (!latest) return json({ error: "Couldn't read the latest release from GitHub. Try again in a minute." }, 502);

  if (body.action === "update_agents") {
    try {
      const r = await requestAgentUpdates(env, latest.version, { via: "dashboard", userId: user.id });
      return json({ ...r, message: describe(r, latest.version) });
    } catch {
      return json({ error: "The database needs an update first (Settings → Data)." }, 409);
    }
  }

  if (body.action === "telegram_preview") {
    const bot = await loadBot(env);
    const cfg = await loadTelegram(env, user.id, bot);
    if (!cfg?.bot_token || cfg.chat_id == null) return json({ error: "Connect Telegram first." }, 400);
    const origin = new URL(request.url).origin;
    if (bot && cfg.shared) await ensureBotWebhook(env, bot, origin);
    else await ensureOwnWebhook(env, user.id, cfg, origin);
    const msg = releaseMessage(latest, DASHBOARD_VERSION, await loadMachines(env));
    const sent = await tg(cfg.bot_token, "sendMessage", {
      chat_id: cfg.chat_id,
      text: msg.text,
      parse_mode: "HTML",
      disable_web_page_preview: true,
      reply_markup: msg.reply_markup,
    });
    return sent.ok ? json({ ok: true }) : json({ error: `Telegram didn't take the message: ${sent.description ?? "error"}` }, 502);
  }

  return json({ error: "Unknown action" }, 400);
};
