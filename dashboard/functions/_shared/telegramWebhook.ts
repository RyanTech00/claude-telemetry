/**
 * Telegram buttons ("Update agents now", "Mute 24 h") and commands (/status,
 * /limits...) need Telegram to call us: a webhook at /api/telegram-webhook,
 * set once the chat is connected. Telegram
 * sends our random secret in X-Telegram-Bot-Api-Secret-Token with every call;
 * that is how the webhook knows the call is real and whose bot it is.
 *
 * While a webhook is set, getUpdates (used to link the chat) doesn't work, so
 * connecting again removes it first.
 */

import { sb, type SbEnv } from "./supabase";

export const WEBHOOK_PATH = "/api/telegram-webhook";
export const SECRET_RE = /^[a-f0-9]{64}$/;

export interface TelegramConfig {
  /** Which of the dashboard's bots the chat was started with (telegramBot.ts). */
  bot_id?: string | null;
  /** Filled in from the dashboard's bot; never saved. */
  shared?: boolean;
  bot_token?: string | null;
  bot_username?: string | null;
  chat_id?: number | null;
  chat_name?: string | null;
  enabled?: boolean;
  link_code?: string | null;
  link_until?: string | null;
  webhook_secret?: string | null;
  webhook_url?: string | null;
  /** Which updates the webhook was set for: 2 = buttons and commands (0.5.1). */
  webhook_version?: number | null;
  /** No alerts on Telegram until then (ISO time), set with /mute or the button. */
  muted_until?: string | null;
  /** Why alerts stopped (the bot was blocked...); cleared when they are turned back on. */
  last_error?: { at: string; message: string } | null;
}

export const WEBHOOK_VERSION = 2;

/** The bot's command menu in Telegram. */
export const COMMANDS = [
  { command: "status", description: "Limits, spend and machines at a glance" },
  { command: "limits", description: "Plan limits and when they reset" },
  { command: "today", description: "Spend today and this month, top projects" },
  { command: "mute", description: "Pause alerts: /mute 2h, /mute 1d (default 24 h)" },
  { command: "unmute", description: "Turn alerts back on" },
  { command: "help", description: "What this bot can do" },
];

export async function tg<T = unknown>(
  token: string,
  method: string,
  body?: unknown,
): Promise<{ ok: boolean; result?: T; description?: string; error_code?: number }> {
  try {
    const res = await fetch(`https://api.telegram.org/bot${token}/${method}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body ?? {}),
    });
    return (await res.json()) as { ok: boolean; result?: T; description?: string; error_code?: number };
  } catch (e) {
    return { ok: false, description: e instanceof Error ? e.name : "network error" };
  }
}

function randomHex(bytes: number): string {
  const b = new Uint8Array(bytes);
  crypto.getRandomValues(b);
  return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
}

/** What is kept in an account's row: without the shared bot's token and webhook. */
export function toRow<T extends TelegramConfig>(cfg: T): T {
  const { shared: _s, ...row } = cfg;
  if (!row.bot_id) return row as T; // a bot of its own, or the owner's row (it keeps the token)
  const { bot_token: _t, bot_username: _u, webhook_secret: _w, webhook_url: _l, webhook_version: _v, ...rest } = row;
  return rest as T;
}

export async function saveTelegram<T extends TelegramConfig>(env: SbEnv, userId: string, cfg: T | null): Promise<boolean> {
  const res = await sb(env, `user_preferences?user_id=eq.${encodeURIComponent(userId)}`, {
    method: "PATCH",
    body: JSON.stringify({ telegram: cfg && toRow(cfg), updated_at: new Date().toISOString() }),
  });
  return res.ok;
}

/**
 * Make sure a connected bot calls our webhook. Returns the webhook's new
 * details, to be saved, or null when nothing changed.
 */
export async function ensureWebhook(
  cfg: TelegramConfig,
  origin: string,
): Promise<Required<Pick<TelegramConfig, "webhook_secret" | "webhook_url" | "webhook_version">> | null> {
  if (!cfg.bot_token || cfg.chat_id == null) return null;
  if (!origin.startsWith("https://")) return null; // Telegram only calls https (local dev: no buttons)
  const url = `${origin}${WEBHOOK_PATH}`;
  // Set before 0.5.1 (buttons only): set again so the commands reach us too.
  const current = cfg.webhook_version === WEBHOOK_VERSION;
  if (current && cfg.webhook_secret && cfg.webhook_url === url) return null;
  // A preview deployment (abc123.my-site.pages.dev) doesn't take the webhook from the main site.
  if (cfg.webhook_secret && cfg.webhook_url) {
    try {
      if (new URL(origin).hostname.endsWith(`.${new URL(cfg.webhook_url).hostname}`)) return null;
    } catch {
      /* bad stored url: set it again */
    }
  }
  const secret = randomHex(32);
  const r = await tg(cfg.bot_token, "setWebhook", {
    url,
    secret_token: secret,
    allowed_updates: ["callback_query", "message"],
    drop_pending_updates: true,
  });
  if (!r.ok) return null;
  await tg(cfg.bot_token, "setMyCommands", { commands: COMMANDS });
  return { webhook_secret: secret, webhook_url: url, webhook_version: WEBHOOK_VERSION };
}

/** The same for an account with a bot of its own (before 0.6), saved in its row. */
export async function ensureOwnWebhook(env: SbEnv, userId: string, cfg: TelegramConfig, origin: string): Promise<TelegramConfig> {
  const hook = cfg.shared ? null : await ensureWebhook(cfg, origin);
  if (!hook) return cfg;
  const next = { ...cfg, ...hook };
  return (await saveTelegram(env, userId, next)) ? next : cfg;
}

export async function removeWebhook(token: string): Promise<void> {
  await tg(token, "deleteWebhook", { drop_pending_updates: false });
}
