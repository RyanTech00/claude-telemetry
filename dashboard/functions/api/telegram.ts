/**
 * POST /api/telegram — set up Telegram alerts in three clicks.
 *
 *   { action: "connect", token }  validate the BotFather token (getMe), store it
 *                                 with a one-time link code, return the t.me deep link
 *   { action: "verify" }          look for "/start <code>" in the bot's updates;
 *                                 when found, save the chat and say hello
 *   { action: "test" }            send a test message
 *   { action: "toggle", enabled } pause / resume without losing the setup
 *   { action: "disconnect" }      forget the token and chat
 *
 * The bot token never goes back to the browser.
 */

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

interface TelegramConfig {
  bot_token?: string | null;
  bot_username?: string | null;
  chat_id?: number | null;
  chat_name?: string | null;
  enabled?: boolean;
  link_code?: string | null;
}

const TOKEN_RE = /^\d{5,15}:[A-Za-z0-9_-]{30,50}$/;

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });
}

async function getUserId(request: Request, env: Env): Promise<string | null> {
  const auth = request.headers.get("Authorization");
  if (!auth?.startsWith("Bearer ")) return null;
  const res = await fetch(`${env.SUPABASE_URL}/auth/v1/user`, {
    headers: { apikey: env.SUPABASE_SERVICE_KEY, Authorization: auth },
  });
  if (!res.ok) return null;
  return ((await res.json()) as { id: string }).id;
}

function sb(env: Env, path: string, init: RequestInit = {}): Promise<Response> {
  return fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
      ...(init.headers ?? {}),
    },
  });
}

async function loadConfig(env: Env, userId: string): Promise<TelegramConfig | null | "missing_column"> {
  const res = await sb(env, `user_preferences?user_id=eq.${userId}&select=telegram`);
  if (!res.ok) return "missing_column"; // migration 007 not applied yet
  const rows = (await res.json()) as Array<{ telegram: TelegramConfig | null }>;
  return rows[0]?.telegram ?? null;
}

async function saveConfig(env: Env, userId: string, cfg: TelegramConfig | null): Promise<boolean> {
  const res = await sb(env, `user_preferences?user_id=eq.${userId}`, {
    method: "PATCH",
    body: JSON.stringify({ telegram: cfg, updated_at: new Date().toISOString() }),
  });
  return res.ok;
}

async function tg<T>(token: string, method: string, body?: unknown): Promise<{ ok: boolean; result?: T; description?: string; error_code?: number }> {
  try {
    const res = await fetch(`https://api.telegram.org/bot${token}/${method}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body ?? {}),
    });
    return (await res.json()) as { ok: boolean; result?: T; description?: string };
  } catch (e) {
    return { ok: false, description: String(e) };
  }
}

async function sendTelegram(token: string, chatId: number, html: string): Promise<boolean> {
  const r = await tg(token, "sendMessage", {
    chat_id: chatId,
    text: html,
    parse_mode: "HTML",
    disable_web_page_preview: true,
  });
  return r.ok;
}

/** What the browser is allowed to see. */
function publicView(cfg: TelegramConfig | null) {
  return {
    configured: !!cfg?.bot_token,
    connected: !!cfg?.bot_token && cfg?.chat_id != null,
    enabled: !!cfg?.enabled,
    bot_username: cfg?.bot_username ?? null,
    chat_name: cfg?.chat_name ?? null,
    link: cfg?.bot_username && cfg?.link_code ? `https://t.me/${cfg.bot_username}?start=${cfg.link_code}` : null,
  };
}

function randomCode(): string {
  const bytes = new Uint8Array(9);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

interface Update {
  update_id: number;
  message?: {
    text?: string;
    chat: { id: number; type: string; first_name?: string; last_name?: string; username?: string; title?: string };
  };
}

export const onRequestGet: PagesFunction<Env> = async ({ request, env }) => {
  const userId = await getUserId(request, env);
  if (!userId) return json({ error: "Unauthorized" }, 401);
  const cfg = await loadConfig(env, userId);
  if (cfg === "missing_column") return json({ error: "Apply migration 007 to enable Telegram." }, 409);
  return json(publicView(cfg));
};

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const userId = await getUserId(request, env);
  if (!userId) return json({ error: "Unauthorized" }, 401);

  const body = (await request.json().catch(() => ({}))) as { action?: string; token?: string; enabled?: boolean };
  const current = await loadConfig(env, userId);
  if (current === "missing_column") return json({ error: "Apply migration 007 to enable Telegram." }, 409);

  switch (body.action) {
    case "connect": {
      const token = (body.token ?? "").trim();
      if (!TOKEN_RE.test(token)) {
        return json({ error: "That doesn't look like a bot token. It looks like 123456789:AAE..." }, 400);
      }
      const me = await tg<{ username: string }>(token, "getMe");
      if (!me.ok || !me.result) return json({ error: "Telegram rejected this token. Copy it again from @BotFather." }, 400);
      // Drop updates sent before this setup so an old /start cannot link the wrong chat.
      const old = await tg<Update[]>(token, "getUpdates", { timeout: 0, limit: 100 });
      if (!old.ok && old.error_code === 409) {
        return json({ error: "This bot has a webhook set. Use a new bot just for alerts." }, 400);
      }
      const last = old.result?.at(-1)?.update_id;
      if (last != null) await tg(token, "getUpdates", { offset: last + 1, timeout: 0 });

      const cfg: TelegramConfig = {
        bot_token: token,
        bot_username: me.result.username,
        chat_id: null,
        chat_name: null,
        enabled: false,
        link_code: randomCode(),
      };
      if (!(await saveConfig(env, userId, cfg))) return json({ error: "Could not save settings." }, 500);
      return json(publicView(cfg));
    }

    case "verify": {
      if (!current?.bot_token || !current.link_code) return json(publicView(current));
      if (current.chat_id != null) return json(publicView(current));
      const up = await tg<Update[]>(current.bot_token, "getUpdates", { timeout: 0, limit: 100, allowed_updates: ["message"] });
      if (!up.ok) return json({ ...publicView(current), error: up.description ?? "Telegram error" });
      const match = (up.result ?? []).find(
        (u) => u.message?.chat.type === "private" && u.message.text?.trim() === `/start ${current.link_code}`,
      );
      if (!match?.message) return json(publicView(current));

      const chat = match.message.chat;
      const cfg: TelegramConfig = {
        ...current,
        chat_id: chat.id,
        chat_name: [chat.first_name, chat.last_name].filter(Boolean).join(" ") || chat.username || "you",
        enabled: true,
        link_code: null,
      };
      // Acknowledge the updates so they are not read again.
      await tg(current.bot_token, "getUpdates", { offset: match.update_id + 1, timeout: 0 });
      await saveConfig(env, userId, cfg);
      await sendTelegram(
        current.bot_token,
        chat.id,
        "<b>Claude Telemetry connected</b>\nYou will get alerts here when a project budget or a rate limit reaches 90%.",
      );
      return json(publicView(cfg));
    }

    case "test": {
      if (!current?.bot_token || current.chat_id == null) return json({ error: "Telegram is not connected." }, 400);
      const ok = await sendTelegram(
        current.bot_token,
        current.chat_id,
        "<b>Claude Telemetry - Test</b>\nTelegram alerts are working.",
      );
      return ok ? json({ ok: true }) : json({ error: "Telegram did not accept the message. Did you block the bot?" }, 502);
    }

    case "toggle": {
      if (!current?.bot_token || current.chat_id == null) return json({ error: "Telegram is not connected." }, 400);
      const cfg = { ...current, enabled: !!body.enabled };
      await saveConfig(env, userId, cfg);
      return json(publicView(cfg));
    }

    case "disconnect": {
      await saveConfig(env, userId, null);
      return json(publicView(null));
    }

    default:
      return json({ error: "Unknown action" }, 400);
  }
};
