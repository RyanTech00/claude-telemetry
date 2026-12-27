/**
 * Who may use the dashboard:
 *   - the owners, in the ALLOWED_EMAILS secret. It is required: without it
 *     nobody gets in, whatever the database says;
 *   - the people an owner added in Settings, one app_settings row each
 *     ("allowed_email:<email>", migration 010).
 * Read on every request, so a removed email is out at once. If the database
 * doesn't answer, only the owners get in.
 */

import { allowedEmails, isOwner, sb, type SbEnv } from "./supabase";

const PREFIX = "allowed_email:";
export const MAX_ADDED = 50;

const row = (email: string) => `app_settings?key=eq.${encodeURIComponent(PREFIX + email)}`;

/** The address in lower case, or null when it isn't a plain email address. */
export function cleanEmail(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const email = value.trim().toLowerCase();
  return email.length <= 254 && /^[a-z0-9.!#$%&'+/=?^_`{|}~-]{1,64}@([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,63}$/.test(email) ? email : null;
}

/** Whether this email may sign in and use the dashboard. */
export async function isAllowed(env: SbEnv, email: string | null): Promise<boolean> {
  if (allowedEmails(env).length === 0) return false;
  if (isOwner(env, email)) return true;
  const clean = cleanEmail(email);
  if (!clean) return false;
  try {
    const res = await sb(env, `${row(clean)}&select=key&limit=1`);
    if (!res.ok) return false;
    const rows = (await res.json()) as Array<{ key?: unknown }>;
    return Array.isArray(rows) && rows[0]?.key === PREFIX + clean;
  } catch {
    return false;
  }
}

/** The emails added in Settings, or null when the database can't say. */
export async function addedEmails(env: SbEnv): Promise<string[] | null> {
  const res = await sb(env, `app_settings?key=like.${encodeURIComponent(PREFIX + "*")}&select=key&order=key`);
  if (!res.ok) return null;
  return ((await res.json()) as Array<{ key: string }>).map((r) => r.key.slice(PREFIX.length));
}

export async function addEmail(env: SbEnv, email: string, by: string): Promise<boolean> {
  const res = await sb(env, "app_settings?on_conflict=key", {
    method: "POST",
    headers: { Prefer: "resolution=merge-duplicates,return=minimal" },
    body: JSON.stringify({ key: PREFIX + email, value: { added_by: by }, updated_at: new Date().toISOString() }),
  });
  return res.ok;
}

/** true: removed; false: it wasn't there; null: the database refused. */
export async function removeEmail(env: SbEnv, email: string): Promise<boolean | null> {
  const res = await sb(env, row(email), { method: "DELETE", headers: { Prefer: "return=representation" } });
  if (!res.ok) return null;
  return ((await res.json()) as unknown[]).length > 0;
}

function auth(env: SbEnv, path: string, init: RequestInit = {}): Promise<Response> {
  return fetch(`${env.SUPABASE_URL}/auth/v1/${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", apikey: env.SUPABASE_SERVICE_KEY, Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}` },
  });
}

/**
 * Make the Supabase account of an allowed email. With sign-ups turned off in
 * Supabase (as the README asks) a sign-in link doesn't make one. False when
 * nothing was made, also because it is already there.
 */
export async function createAccount(env: SbEnv, email: string): Promise<boolean> {
  try {
    return (await auth(env, "admin/users", { method: "POST", body: JSON.stringify({ email, email_confirm: true }) })).ok;
  } catch {
    return false;
  }
}

export async function findUserId(env: SbEnv, email: string): Promise<string | null> {
  for (let page = 1; page <= 10; page++) {
    const res = await auth(env, `admin/users?page=${page}&per_page=200`);
    if (!res.ok) return null;
    const users = ((await res.json()) as { users?: Array<{ id: string; email?: string }> }).users ?? [];
    const hit = users.find((u) => (u.email ?? "").toLowerCase() === email);
    if (hit) return hit.id;
    if (users.length < 200) return null;
  }
  return null;
}

/** Someone removed gets no more alerts, and their Telegram bot stops answering. */
export async function stopAlerts(env: SbEnv, email: string): Promise<boolean> {
  try {
    const id = await findUserId(env, email);
    if (!id) return true; // never signed in
    const where = `user_preferences?user_id=eq.${encodeURIComponent(id)}`;
    const res = await sb(env, `${where}&select=notifications`);
    if (!res.ok) return false;
    const prefs = ((await res.json()) as Array<{ notifications: Record<string, unknown> | null }>)[0];
    if (!prefs) return true;
    const patch = { telegram: null, notifications: { ...(prefs.notifications ?? {}), webhook_enabled: false } };
    return (await sb(env, where, { method: "PATCH", body: JSON.stringify(patch) })).ok;
  } catch {
    return false;
  }
}
