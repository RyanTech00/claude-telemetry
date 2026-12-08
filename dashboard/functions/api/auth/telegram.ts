/**
 * POST /api/auth/telegram — sign in with a one-time code sent by your Telegram bot.
 *
 *   { action: "send",   email }        send a 6-digit code to the Telegram chat
 *                                      connected in Settings
 *   { action: "verify", email, code }  check it and return a Supabase session
 *
 * Why: Supabase's built-in email only sends a few magic links per hour.
 * The session is created with the admin API (generate_link + verify), so no
 * email is sent at all.
 *
 * Safety: the email must be in ALLOWED_EMAILS (same rule as the magic link);
 * only a hash of the code is stored; it expires after 5 minutes and allows 5
 * attempts. Each attempt is claimed with a conditional update, so guesses sent
 * in parallel cannot get past that limit. A new code can be asked for every 30
 * seconds, at most 5 times an hour and 10 times a day (50 guesses a day at most,
 * each code also showing up in your Telegram).
 */

import { allowedEmails } from "../../_shared/supabase";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

interface LoginState {
  hash: string;
  expires_at: number;
  sent_at: number;
  attempts: number;
}

interface TelegramConfig {
  bot_token?: string | null;
  bot_username?: string | null;
  chat_id?: number | null;
  chat_name?: string | null;
  enabled?: boolean;
  link_code?: string | null;
  login?: LoginState | null;
  login_sends?: number[] | null;
}

const CODE_TTL_MS = 5 * 60 * 1000;
const RESEND_MS = 30 * 1000;
const MAX_ATTEMPTS = 5;
const HOUR_MS = 60 * 60 * 1000;
const MAX_SENDS_PER_HOUR = 5;
const DAY_MS = 24 * HOUR_MS;
// 10 codes a day, 5 guesses each: a stranger guessing a 6-digit code has no real chance.
const MAX_SENDS_PER_DAY = 10;

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });
}

function sb(env: Env, path: string, init: RequestInit = {}): Promise<Response> {
  return fetch(`${env.SUPABASE_URL}${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
      ...(init.headers ?? {}),
    },
  });
}

// Same rule as /api/auth/login: only listed emails, and no list means nobody.
function isAllowed(env: Env, email: string): boolean {
  return allowedEmails(env).includes(email);
}

async function findUserId(env: Env, email: string): Promise<string | null> {
  for (let page = 1; page <= 10; page++) {
    const res = await sb(env, `/auth/v1/admin/users?page=${page}&per_page=200`);
    if (!res.ok) return null;
    const data = (await res.json()) as { users?: Array<{ id: string; email?: string }> };
    const users = data.users ?? [];
    const hit = users.find((u) => (u.email ?? "").toLowerCase() === email);
    if (hit) return hit.id;
    if (users.length < 200) return null;
  }
  return null;
}

async function loadTelegram(env: Env, userId: string): Promise<TelegramConfig | null> {
  const res = await sb(env, `/rest/v1/user_preferences?user_id=eq.${userId}&select=telegram`);
  if (!res.ok) return null;
  const rows = (await res.json()) as Array<{ telegram: TelegramConfig | null }>;
  return rows[0]?.telegram ?? null;
}

async function saveTelegram(env: Env, userId: string, cfg: TelegramConfig): Promise<boolean> {
  const res = await sb(env, `/rest/v1/user_preferences?user_id=eq.${userId}`, {
    method: "PATCH",
    body: JSON.stringify({ telegram: cfg }),
  });
  return res.ok;
}

/**
 * Count one attempt against this code, atomically: the update only matches if
 * the stored code and attempt count are still the ones we read. Of several
 * requests sent at once, only one can claim each attempt.
 */
async function claimAttempt(env: Env, userId: string, cfg: TelegramConfig, login: LoginState): Promise<boolean> {
  const filter =
    `user_id=eq.${userId}` +
    `&telegram->login->>hash=eq.${login.hash}` +
    `&telegram->login->>attempts=eq.${login.attempts}`;
  const res = await sb(env, `/rest/v1/user_preferences?${filter}`, {
    method: "PATCH",
    headers: { Prefer: "return=representation" },
    body: JSON.stringify({ telegram: { ...cfg, login: { ...login, attempts: login.attempts + 1 } } }),
  });
  if (!res.ok) return false;
  const rows = (await res.json().catch(() => [])) as unknown[];
  return Array.isArray(rows) && rows.length === 1;
}

async function sha256Hex(text: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(buf), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Hash bound to the user and to this deployment's secret, so a leaked hash is useless elsewhere. */
function codeHash(env: Env, userId: string, code: string): Promise<string> {
  return sha256Hex(`${env.SUPABASE_SERVICE_KEY}:${userId}:${code}`);
}

function sixDigits(): string {
  // Rejection sampling: uniform over 000000-999999.
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    if (buf[0] < 4_294_000_000) return String(buf[0] % 1_000_000).padStart(6, "0");
  }
}

function sameText(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

async function sendCode(cfg: TelegramConfig, code: string): Promise<boolean> {
  try {
    const res = await fetch(`https://api.telegram.org/bot${cfg.bot_token}/sendMessage`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        chat_id: cfg.chat_id,
        parse_mode: "HTML",
        text:
          `🔐 <b>Sign-in code</b>\n\n<code>${code}</code>\n\n` +
          "Tap the code to copy it. It works for 5 minutes. If you didn't try to sign in to Claude Telemetry, ignore this message.",
      }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

/** Create a Supabase session for this email without sending an email. */
async function mintSession(env: Env, email: string): Promise<{ access_token: string; refresh_token: string } | null> {
  const link = await sb(env, "/auth/v1/admin/generate_link", {
    method: "POST",
    body: JSON.stringify({ type: "magiclink", email }),
  });
  if (!link.ok) return null;
  const linkData = (await link.json()) as { hashed_token?: string; properties?: { hashed_token?: string } };
  const tokenHash = linkData.properties?.hashed_token ?? linkData.hashed_token;
  if (!tokenHash) return null;

  const verify = await sb(env, "/auth/v1/verify", {
    method: "POST",
    body: JSON.stringify({ type: "magiclink", token_hash: tokenHash }),
  });
  if (!verify.ok) return null;
  const session = (await verify.json()) as { access_token?: string; refresh_token?: string };
  if (!session.access_token || !session.refresh_token) return null;
  return { access_token: session.access_token, refresh_token: session.refresh_token };
}

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const body = (await request.json().catch(() => ({}))) as { action?: string; email?: string; code?: string };
  const email = (body.email ?? "").trim().toLowerCase();
  if (!email || !email.includes("@")) return json({ error: "Enter your email." }, 400);
  if (!isAllowed(env, email)) return json({ error: "This email is not authorized." }, 403);

  const notConnected = json(
    { error: "Telegram sign-in is not set up for this account. Use the email link, then connect Telegram in Settings.", fallback: "email" },
    404,
  );
  const userId = await findUserId(env, email);
  if (!userId) return notConnected;
  const cfg = await loadTelegram(env, userId);
  if (!cfg?.bot_token || cfg.chat_id == null) return notConnected;

  const now = Date.now();

  if (body.action === "send") {
    if (cfg.login && now - cfg.login.sent_at < RESEND_MS) {
      const wait = Math.ceil((RESEND_MS - (now - cfg.login.sent_at)) / 1000);
      return json({ error: `Wait ${wait}s before asking for a new code.`, retry_in: wait }, 429);
    }
    const today = (cfg.login_sends ?? []).filter((t) => typeof t === "number" && now - t < DAY_MS);
    if (today.length >= MAX_SENDS_PER_DAY) {
      const wait = Math.ceil((DAY_MS - (now - Math.min(...today))) / 1000);
      return json({ error: "Too many codes today. Use the email link, or try again tomorrow.", retry_in: wait }, 429);
    }
    const recent = today.filter((t) => now - t < HOUR_MS);
    if (recent.length >= MAX_SENDS_PER_HOUR) {
      const wait = Math.ceil((HOUR_MS - (now - Math.min(...recent))) / 1000);
      return json({ error: "Too many codes this hour. Try again later, or use the email link.", retry_in: wait }, 429);
    }
    const code = sixDigits();
    const login: LoginState = { hash: await codeHash(env, userId, code), expires_at: now + CODE_TTL_MS, sent_at: now, attempts: 0 };
    if (!(await saveTelegram(env, userId, { ...cfg, login, login_sends: [...today, now] }))) {
      return json({ error: "Could not start sign-in." }, 500);
    }
    if (!(await sendCode(cfg, code))) {
      await saveTelegram(env, userId, { ...cfg, login: null, login_sends: today });
      return json({ error: "Telegram did not accept the message. Did you block the bot?" }, 502);
    }
    return json({ sent: true, bot_username: cfg.bot_username ?? null, expires_in: CODE_TTL_MS / 1000 });
  }

  if (body.action === "verify") {
    const code = (body.code ?? "").replace(/\D/g, "");
    const login = cfg.login;
    if (!login || now > login.expires_at) {
      if (login) await saveTelegram(env, userId, { ...cfg, login: null });
      return json({ error: "This code expired. Ask for a new one." }, 400);
    }
    if (login.attempts >= MAX_ATTEMPTS) {
      await saveTelegram(env, userId, { ...cfg, login: null });
      return json({ error: "Too many attempts. Ask for a new code." }, 429);
    }
    if (!(await claimAttempt(env, userId, cfg, login))) {
      return json({ error: "Another sign-in attempt is in progress. Try again." }, 409);
    }
    const attempts = login.attempts + 1;
    const ok = code.length === 6 && sameText(await codeHash(env, userId, code), login.hash);
    if (!ok) {
      if (attempts >= MAX_ATTEMPTS) await saveTelegram(env, userId, { ...cfg, login: null });
      const left = MAX_ATTEMPTS - attempts;
      return json({ error: left > 0 ? `Wrong code. ${left} attempt${left === 1 ? "" : "s"} left.` : "Too many attempts. Ask for a new code." }, 401);
    }
    // One use only: clear before creating the session.
    await saveTelegram(env, userId, { ...cfg, login: null });
    const session = await mintSession(env, email);
    if (!session) return json({ error: "Could not create a session." }, 500);
    return json(session);
  }

  return json({ error: "Unknown action" }, 400);
};
