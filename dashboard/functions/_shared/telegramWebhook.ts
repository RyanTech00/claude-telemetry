/**
 * Telegram buttons (the "Update agents now" button) need Telegram to call us:
 * a webhook at /api/telegram-webhook, set once the chat is connected. Telegram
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
  bot_token?: string | null;
  bot_username?: string | null;
  chat_id?: number | null;
  chat_name?: string | null;
  enabled?: boolean;
  link_code?: string | null;
  webhook_secret?: string | null;
  webhook_url?: string | null;
}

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

export async function saveTelegram(env: SbEnv, userId: string, cfg: TelegramConfig | null): Promise<boolean> {
  const res = await sb(env, `user_preferences?user_id=eq.${encodeURIComponent(userId)}`, {
    method: "PATCH",
    body: JSON.stringify({ telegram: cfg, updated_at: new Date().toISOString() }),
  });
  return res.ok;
}

/** Make sure a connected bot calls our webhook. Returns the (possibly updated) config. */
export async function ensureWebhook(env: SbEnv, userId: string, cfg: TelegramConfig | null, origin: string): Promise<TelegramConfig | null> {
  if (!cfg?.bot_token || cfg.chat_id == null) return cfg;
  if (!origin.startsWith("https://")) return cfg; // Telegram only calls https (local dev: no buttons)
  const url = `${origin}${WEBHOOK_PATH}`;
  if (cfg.webhook_secret && cfg.webhook_url === url) return cfg;
  // A preview deployment (abc123.my-site.pages.dev) doesn't take the webhook from the main site.
  if (cfg.webhook_secret && cfg.webhook_url) {
    try {
      if (new URL(origin).hostname.endsWith(`.${new URL(cfg.webhook_url).hostname}`)) return cfg;
    } catch {
      /* bad stored url: set it again */
    }
  }
  const secret = randomHex(32);
  const r = await tg(cfg.bot_token, "setWebhook", {
    url,
    secret_token: secret,
    allowed_updates: ["callback_query"],
    drop_pending_updates: true,
  });
  if (!r.ok) return cfg;
  const next = { ...cfg, webhook_secret: secret, webhook_url: url };
  return (await saveTelegram(env, userId, next)) ? next : cfg;
}

export async function removeWebhook(token: string): Promise<void> {
  await tg(token, "deleteWebhook", { drop_pending_updates: false });
}
