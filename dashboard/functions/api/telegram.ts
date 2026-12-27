/**
 * /api/telegram — the dashboard's bot, and the chat of whoever is signed in.
 *
 *   GET                           how it stands
 *   { action: "connect", token }  owners: set up the dashboard's bot (BotFather token)
 *   { action: "remove_bot" }      owners: forget it, for everybody
 *   { action: "link" }            a one-time link that connects your chat to it
 *   { action: "verify" }          whether Start was pressed
 *   { action: "test" }            send a test alert (the real layout)
 *   { action: "toggle", enabled } pause / resume without losing the setup
 *   { action: "disconnect" }      forget your chat
 *
 * The bot token never goes back to the browser. Telegram tells the webhook when
 * someone presses Start (telegram-webhook.ts); without https (local dev) there
 * is no webhook, so "verify" asks for the messages itself.
 */

import { sendTelegramMessage, toTelegram, zoneOf } from "../_shared/alertFormat";
import { testAlert } from "../_shared/alerts";
import { deliver } from "../_shared/alertDelivery";
import { isOwner, json, sb, signedInUser, type SbEnv } from "../_shared/supabase";
import { HELP } from "../_shared/telegramCommands";
import {
  adoptOwnersBot, checkBot, connectedRow, deleteBot, ensureBotWebhook, LINK_RE, linkIsOpen, loadBot, newLink, readBot, saveBot, withBot,
  type Bot, type Chat,
} from "../_shared/telegramBot";
import { ensureOwnWebhook, removeWebhook, saveTelegram, tg, type TelegramConfig } from "../_shared/telegramWebhook";

type Env = SbEnv;

const TOKEN_RE = /^\d{5,15}:[A-Za-z0-9_-]{30,50}$/;

async function loadConfig(env: Env, userId: string, bot: Bot | null): Promise<TelegramConfig | null | "missing_column"> {
  const res = await sb(env, `user_preferences?user_id=eq.${userId}&select=telegram`);
  if (!res.ok) return "missing_column"; // migration 007 not applied yet
  const rows = (await res.json()) as Array<{ telegram: TelegramConfig | null }>;
  return withBot(rows[0]?.telegram ?? null, bot);
}

async function timeZone(env: Env, userId: string): Promise<string> {
  const res = await sb(env, `user_preferences?user_id=eq.${userId}&select=notifications`);
  const rows = res.ok ? ((await res.json()) as Array<{ notifications?: { time_zone?: string } | null }>) : [];
  return zoneOf(rows[0]?.notifications?.time_zone);
}

/** What the browser is allowed to see. */
function publicView(cfg: TelegramConfig | null, bot: Bot | null, owner: boolean) {
  const connected = !!cfg?.bot_token && cfg.chat_id != null;
  return {
    /** The dashboard has a bot */
    configured: !!bot,
    /** May set up or change that bot */
    can_manage: owner,
    connected,
    /** Still on a bot of their own, from before 0.6 */
    own_bot: connected && !cfg?.shared && !!bot,
    enabled: !!cfg?.enabled,
    bot_username: (connected ? cfg?.bot_username : bot?.bot_username) ?? null,
    shared_bot_username: bot?.bot_username ?? null,
    chat_name: cfg?.chat_name ?? null,
    link: !connected && cfg && bot?.bot_username && linkIsOpen(cfg) ? `https://t.me/${bot.bot_username}?start=${cfg.link_code}` : null,
    muted_until: cfg?.muted_until && Date.parse(cfg.muted_until) > Date.now() ? cfg.muted_until : null,
    last_error: cfg?.last_error ?? null,
  };
}

function randomCode(): string {
  const bytes = new Uint8Array(9);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

interface Update {
  update_id: number;
  message?: { text?: string; chat: Chat };
}

const NO_COLUMN = "Apply migration 007 to enable Telegram.";

export const onRequestGet: PagesFunction<Env> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Unauthorized" }, 401);
  const origin = new URL(request.url).origin;
  const found = await readBot(env);
  // The webhook is set here for bots linked before it existed, so their buttons work.
  const bot = found === "unknown" ? null : found ? await ensureBotWebhook(env, found, origin) : await adoptOwnersBot(env, origin);
  const cfg = await loadConfig(env, user.id, bot);
  if (cfg === "missing_column") return json({ error: NO_COLUMN }, 409);
  return json(publicView(cfg && (await ensureOwnWebhook(env, user.id, cfg, origin)), bot, isOwner(env, user.email)));
};

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Unauthorized" }, 401);
  const userId = user.id;
  const owner = isOwner(env, user.email);
  const origin = new URL(request.url).origin;

  const body = (await request.json().catch(() => ({}))) as { action?: string; token?: string; enabled?: boolean };
  const bot = await loadBot(env);
  const current = await loadConfig(env, userId, bot);
  if (current === "missing_column") return json({ error: NO_COLUMN }, 409);
  const view = (cfg: TelegramConfig | null, b: Bot | null = bot) => json(publicView(cfg, b, owner));

  switch (body.action) {
    case "connect": {
      if (!owner) return json({ error: "Only the owner of this dashboard can set up its bot." }, 403);
      const token = (body.token ?? "").trim();
      if (!TOKEN_RE.test(token)) {
        return json({ error: "That doesn't look like a bot token. It looks like 123456789:AAE..." }, 400);
      }
      const checked = await checkBot(token);
      if (typeof checked === "string") return json({ error: checked }, 400);
      if (!(await saveBot(env, checked))) return json({ error: "The database needs an update first (Settings → Data)." }, 409);
      // Bots that aren't used any more stop calling here.
      for (const old of new Set([bot?.bot_token, current?.bot_token])) if (old && old !== token) await removeWebhook(old);
      const next = await ensureBotWebhook(env, checked, origin);
      if (origin.startsWith("https://") && !next.webhook_url) {
        return json({ error: "The bot is saved, but Telegram can't reach this dashboard yet. Try again in a minute." }, 502);
      }
      // The owner's row keeps the token: agents before 0.6 look for it there.
      const { bot_id: _id, ...link } = newLink(next, randomCode());
      const cfg: TelegramConfig = { ...link, bot_token: token, bot_username: next.bot_username };
      if (!(await saveTelegram(env, userId, cfg))) return json({ error: "Could not save settings." }, 500);
      return view(withBot(cfg, next), next);
    }

    case "remove_bot": {
      if (!owner) return json({ error: "Only the owner of this dashboard can remove its bot." }, 403);
      if (!bot) return view(current);
      if (!(await deleteBot(env))) return json({ error: "Could not save settings." }, 500);
      await removeWebhook(bot.bot_token);
      // Or it would become the dashboard's bot again.
      if (current?.shared) await saveTelegram(env, userId, null);
      return view(current?.shared ? null : current, null);
    }

    case "link": {
      if (!bot) return json({ error: "The owner of this dashboard has to set up its Telegram bot first." }, 409);
      if (current?.shared && (current.chat_id != null || linkIsOpen(current))) return view(current);
      const cfg = newLink(bot, randomCode());
      if (!(await saveTelegram(env, userId, cfg))) return json({ error: "Could not save settings." }, 500);
      if (current?.bot_token && !current.shared) await removeWebhook(current.bot_token);
      return view(withBot(cfg, bot));
    }

    case "verify": {
      if (!bot || !current?.shared || current.chat_id != null || !linkIsOpen(current)) return view(current);
      if (bot.webhook_url) return view(current); // the webhook connects the chat
      const up = await tg<Update[]>(bot.bot_token, "getUpdates", { timeout: 0, limit: 100, allowed_updates: ["message"] });
      if (!up.ok) return json({ ...publicView(current, bot, owner), error: up.description ?? "Telegram error" });
      const match = (up.result ?? []).find(
        (u) => u.message?.chat.type === "private" && LINK_RE.exec(u.message.text?.trim() ?? "")?.[1] === current.link_code,
      );
      if (!match?.message) return view(current);
      const cfg = connectedRow(current, match.message.chat, false);
      // Acknowledge the updates so they are not read again.
      await tg(bot.bot_token, "getUpdates", { offset: match.update_id + 1, timeout: 0 });
      await saveTelegram(env, userId, cfg);
      await tg(bot.bot_token, "sendMessage", { chat_id: cfg.chat_id, text: HELP, parse_mode: "HTML" });
      return view(cfg);
    }

    case "test": {
      if (!current?.bot_token || current.chat_id == null) return json({ error: "Telegram is not connected." }, 400);
      const alert = testAlert("Telegram", await timeZone(env, userId));
      const { bot_token: token, chat_id: chatId } = current;
      // Recorded like an alert, so the next test replaces this one in the chat.
      const sent = await deliver(env, userId, alert, { channel: "telegram", token, chatId }, () =>
        sendTelegramMessage(token, chatId, toTelegram(alert, origin.startsWith("https://") ? origin : null)),
      );
      return sent.ok ? json({ ok: true }) : json({ error: sent.error ?? "Telegram did not accept the message." }, 502);
    }

    case "toggle": {
      if (!current?.bot_token || current.chat_id == null) return json({ error: "Telegram is not connected." }, 400);
      // Turning alerts back on clears the reason they stopped, and any mute.
      const cfg = body.enabled ? { ...current, enabled: true, last_error: null, muted_until: null } : { ...current, enabled: false };
      await saveTelegram(env, userId, cfg);
      return view(cfg);
    }

    case "disconnect": {
      // The dashboard's bot stays, for the others.
      if (current?.bot_token && !current.shared) await removeWebhook(current.bot_token);
      await saveTelegram(env, userId, null);
      return view(null);
    }

    default:
      return json({ error: "Unknown action" }, 400);
  }
};
