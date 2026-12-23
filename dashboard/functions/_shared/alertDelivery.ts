/**
 * Sending an alert on one channel, and keeping the chat tidy.
 *
 * Every alert belongs to a thread: one subject in one period (the 5-hour limit
 * in this window, a project's budget this month, the release notice...). On
 * Telegram and Discord, where the dashboard can change its own messages:
 *   - a new alert in a thread replaces the one before it (90% → 100%): the old
 *     message is deleted and the new one rings, so the chat holds one per subject;
 *   - once the period is over (the window reset, the month ended) the message is
 *     edited to say so, quietly, so what is still open stands out.
 * Message ids live in notification_history (migration 010). Without 010 alerts
 * go out as before, just without replacing or resolving.
 */

import {
  deleteTelegramMessage,
  deleteWebhookMessage,
  editTelegramResolved,
  editWebhookResolved,
  type Alert,
  type SendResult,
} from "./alertFormat";
import { sb, type SbEnv } from "./supabase";

export type Channel = "telegram" | "webhook";

/** Where a channel's messages can be changed: the bot (token, chat) or the Discord webhook URL. */
export type Target = { channel: "telegram"; token: string; chatId: number } | { channel: "webhook"; url: string };

interface Row {
  id: number;
  title: string | null;
  message_ref: string | null;
  resolved_text: string | null;
}

const DAY_MS = 86_400_000;
// Every alert type names one event (see alerts.ts); this only bounds the lookup.
const HISTORY_DAYS = 400;

/** Whether this alert already went out on this channel. */
export async function alreadySent(env: SbEnv, userId: string, type: string, channel: Channel): Promise<boolean> {
  const q = new URLSearchParams({
    user_id: `eq.${userId}`,
    type: `eq.${type}`,
    channel: `eq.${channel}`,
    sent_at: `gte.${new Date(Date.now() - HISTORY_DAYS * DAY_MS).toISOString()}`,
    select: "id",
    limit: "1",
  });
  const res = await sb(env, `notification_history?${q}`);
  if (!res.ok) return false;
  const rows = await res.json();
  return Array.isArray(rows) && rows.length > 0;
}

async function openRows(env: SbEnv, query: Record<string, string>): Promise<Row[]> {
  const q = new URLSearchParams({
    ...query,
    resolved_at: "is.null",
    message_ref: "not.is.null",
    select: "id,title,message_ref,resolved_text",
    order: "sent_at.asc",
    limit: "50",
  });
  const res = await sb(env, `notification_history?${q}`);
  if (!res.ok) return []; // no migration 010: nothing to replace
  const rows = await res.json();
  return Array.isArray(rows) ? (rows as Row[]) : [];
}

async function close(env: SbEnv, id: number): Promise<void> {
  await sb(env, `notification_history?id=eq.${id}`, {
    method: "PATCH",
    body: JSON.stringify({ resolved_at: new Date().toISOString() }),
  });
}

/** Delete the earlier messages of this thread on this channel. */
async function replacePrevious(env: SbEnv, userId: string, thread: string, target: Target): Promise<void> {
  const rows = await openRows(env, { user_id: `eq.${userId}`, thread: `eq.${thread}`, channel: `eq.${target.channel}` });
  for (const r of rows) {
    if (r.message_ref) {
      if (target.channel === "telegram") await deleteTelegramMessage(target.token, target.chatId, r.message_ref);
      else await deleteWebhookMessage(target.url, r.message_ref);
    }
    await close(env, r.id);
  }
}

async function record(env: SbEnv, userId: string, alert: Alert, channel: Channel, ref: string | undefined): Promise<void> {
  const base = { user_id: userId, type: alert.type, title: alert.title, body: alert.text, channel };
  const full = {
    ...base,
    thread: alert.thread ?? null,
    message_ref: ref ?? null,
    resolve_at: alert.resolve?.at.toISOString() ?? null,
    resolved_text: alert.resolve?.text ?? null,
  };
  const res = await sb(env, "notification_history", { method: "POST", body: JSON.stringify(full) });
  // Before migration 010 the extra columns don't exist: keep the plain record.
  if (res.status === 400) await sb(env, "notification_history", { method: "POST", body: JSON.stringify(base) });
}

/**
 * Send one alert on one channel: replace the thread's earlier message, then
 * record it. Returns what the send did.
 */
export async function deliver(
  env: SbEnv,
  userId: string,
  alert: Alert,
  target: Target,
  send: () => Promise<SendResult>,
): Promise<SendResult> {
  const sent = await send();
  if (!sent.ok) return sent;
  if (alert.thread) await replacePrevious(env, userId, alert.thread, target);
  await record(env, userId, alert, target.channel, sent.ref);
  return sent;
}

/** Edit the messages whose period is over ("✅ Resolved"), without a notification. */
export async function resolveDue(env: SbEnv, userId: string, target: Target, now = new Date()): Promise<number> {
  return resolveRows(env, target, await openRows(env, { user_id: `eq.${userId}`, channel: `eq.${target.channel}`, resolve_at: `lt.${now.toISOString()}` }));
}

/** The same for a thread that ends when something is fixed, not at a set time. */
export async function resolveThread(env: SbEnv, userId: string, thread: string, target: Target, text: string): Promise<number> {
  const rows = await openRows(env, { user_id: `eq.${userId}`, thread: `eq.${thread}`, channel: `eq.${target.channel}` });
  return resolveRows(env, target, rows.map((r) => ({ ...r, resolved_text: text })));
}

async function resolveRows(env: SbEnv, target: Target, rows: Row[]): Promise<number> {
  for (const r of rows) {
    if (r.message_ref) {
      const title = r.title ?? "Alert";
      const text = r.resolved_text ?? "This no longer applies.";
      if (target.channel === "telegram") await editTelegramResolved(target.token, target.chatId, r.message_ref, title, text);
      else await editWebhookResolved(target.url, r.message_ref, title, text);
    }
    await close(env, r.id);
  }
  return rows.length;
}
