/**
 * The dashboard's Telegram bot: one for everybody (app_settings, "telegram_bot").
 *
 * An owner sets it up once; each account then connects its own chat to it with
 * a one-time link. An account's row (user_preferences.telegram) holds only the
 * chat and the bot's id, not its token: a chat started with another bot can't
 * be written to, so when the owner changes the bot the others connect again.
 *
 * Two kinds of rows from before 0.6 keep working: an account with a bot of its
 * own, and the owner's row, whose token is also this bot's (agents before 0.6
 * read it there to answer an update asked for from Telegram).
 */

import { findUserId } from "./allowedEmails";
import { allowedEmails, sb, type SbEnv } from "./supabase";
import { ensureWebhook, tg, WEBHOOK_PATH, type TelegramConfig } from "./telegramWebhook";

export interface Bot {
  bot_token: string;
  bot_username: string | null;
  webhook_secret?: string | null;
  webhook_url?: string | null;
  webhook_version?: number | null;
}

const KEY = "telegram_bot";
/** How long a "press Start" link works. */
const LINK_MS = 60 * 60 * 1000;
export const LINK_RE = /^\/start(?:@\w+)?\s+([a-f0-9]{18})$/;

/** The number before the colon of a token: which bot it is, and not a secret. */
export const botId = (token: string): string => token.split(":")[0];

/** The bot, null when there is none, "unknown" when the database can't say. */
export async function readBot(env: SbEnv): Promise<Bot | null | "unknown"> {
  try {
    const res = await sb(env, `app_settings?key=eq.${KEY}&select=value`);
    if (!res.ok) return "unknown"; // also before migration 010
    const v = ((await res.json()) as Array<{ value?: Bot }>)[0]?.value;
    return v && typeof v.bot_token === "string" && v.bot_token ? v : null;
  } catch {
    return "unknown";
  }
}

export async function loadBot(env: SbEnv): Promise<Bot | null> {
  const bot = await readBot(env);
  return bot === "unknown" ? null : bot;
}

export async function saveBot(env: SbEnv, bot: Bot): Promise<boolean> {
  const res = await sb(env, "app_settings?on_conflict=key", {
    method: "POST",
    headers: { Prefer: "resolution=merge-duplicates,return=minimal" },
    body: JSON.stringify({ key: KEY, value: bot, updated_at: new Date().toISOString() }),
  });
  return res.ok;
}

export async function deleteBot(env: SbEnv): Promise<boolean> {
  return (await sb(env, `app_settings?key=eq.${KEY}`, { method: "DELETE" })).ok;
}

/**
 * An account's row with the bot it uses filled in, ready to send with. saveTelegram()
 * takes the bot's part out again.
 */
export function withBot<T extends TelegramConfig>(row: T | null, bot: Bot | null): T | null {
  if (!row || !bot) return row;
  const uses = row.bot_token ? row.bot_token === bot.bot_token : row.bot_id === botId(bot.bot_token);
  if (uses) return { ...row, ...bot, shared: true };
  // A chat of the bot there was before, or a bot of their own.
  return row.bot_token ? row : { ...row, chat_id: null, link_code: null };
}

/** One account's Telegram, ready to use. */
export async function loadTelegram<T extends TelegramConfig>(env: SbEnv, userId: string, bot?: Bot | null): Promise<T | null> {
  const [res, b] = await Promise.all([
    sb(env, `user_preferences?user_id=eq.${encodeURIComponent(userId)}&select=telegram`),
    bot === undefined ? loadBot(env) : bot,
  ]);
  if (!res.ok) return null;
  return withBot(((await res.json()) as Array<{ telegram: T | null }>)[0]?.telegram ?? null, b);
}

/** Make sure Telegram calls this dashboard for the shared bot. */
export async function ensureBotWebhook(env: SbEnv, bot: Bot, origin: string): Promise<Bot> {
  // The same steps as for one account's bot; only where the result is kept changes.
  const next = await ensureWebhook({ ...bot, chat_id: 0 }, origin);
  if (!next) return bot;
  const kept: Bot = { ...bot, ...next };
  return (await saveBot(env, kept)) ? kept : bot;
}

/** Before 0.6 each account had its own bot: the owner's becomes the dashboard's. */
export async function adoptOwnersBot(env: SbEnv, origin: string): Promise<Bot | null> {
  for (const email of allowedEmails(env)) {
    const id = await findUserId(env, email);
    const row = id ? await loadTelegram(env, id, null) : null;
    if (!row?.bot_token || row.chat_id == null) continue;
    const { bot_token, bot_username = null, webhook_secret, webhook_url, webhook_version } = row;
    const bot: Bot = { bot_token, bot_username, webhook_secret, webhook_url, webhook_version };
    if (!(await saveBot(env, bot))) return null;
    return ensureBotWebhook(env, bot, origin);
  }
  return null;
}

/** What an account's row holds while it waits for Start to be pressed. */
export function newLink(bot: Bot, code: string): TelegramConfig {
  return {
    bot_id: botId(bot.bot_token),
    chat_id: null,
    chat_name: null,
    enabled: false,
    link_code: code,
    link_until: new Date(Date.now() + LINK_MS).toISOString(),
  };
}

export interface Chat {
  id: number;
  type: string;
  first_name?: string;
  last_name?: string;
  username?: string;
}

/**
 * The row with this chat connected. When the chat already gets another account's
 * alerts, this one starts with them off, so nobody gets everything twice.
 */
export function connectedRow(row: TelegramConfig, chat: Chat, alreadyAlerted: boolean): TelegramConfig {
  return {
    ...row,
    chat_id: chat.id,
    chat_name: [chat.first_name, chat.last_name].filter(Boolean).join(" ") || chat.username || "you",
    enabled: !alreadyAlerted,
    link_code: null,
    link_until: null,
    last_error: alreadyAlerted ? { at: new Date().toISOString(), message: "This chat already gets the alerts of another account of yours." } : null,
  };
}

export const linkIsOpen = (row: TelegramConfig): boolean => !!row.link_code && (!row.link_until || Date.parse(row.link_until) > Date.now());

/** Set up a bot from its token. Returns the bot, or what to tell the owner. */
export async function checkBot(token: string): Promise<Bot | string> {
  const me = await tg<{ username: string }>(token, "getMe");
  if (!me.ok || !me.result) return "Telegram rejected this token. Copy it again from @BotFather.";
  const url = (await tg<{ url?: string }>(token, "getWebhookInfo")).result?.url;
  // Someone else's webhook: leave that bot alone.
  if (url && !url.endsWith(WEBHOOK_PATH)) return "This bot has a webhook set. Use a new bot just for this dashboard.";
  return { bot_token: token, bot_username: me.result.username };
}
