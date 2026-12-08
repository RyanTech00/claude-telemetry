/**
 * GET  /api/notifications                       the last alerts sent to you, per channel
 * POST /api/notifications { action: "test_webhook", url }
 *        send a test alert to that webhook from the server, in the layout real
 *        alerts use (the browser can't post to Slack, and alerts come from here anyway)
 */

import { sendWebhook, validWebhookUrl, webhookKind, zoneOf } from "../_shared/alertFormat";
import { testAlert } from "../_shared/alerts";
import { json, sb, signedInUser, type SbEnv } from "../_shared/supabase";

const LIMIT = 15;
const CHANNEL = { discord: "Discord", slack: "Slack", generic: "Webhook" } as const;

export const onRequestGet: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  const q = new URLSearchParams({
    user_id: `eq.${user.id}`,
    select: "type,title,channel,sent_at",
    order: "sent_at.desc",
    limit: String(LIMIT),
  });
  const res = await sb(env, `notification_history?${q}`);
  if (!res.ok) return json({ history: [] });
  return json({ history: await res.json() });
};

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  const body = (await request.json().catch(() => ({}))) as { action?: string; url?: unknown };
  if (body.action !== "test_webhook") return json({ error: "Unknown action" }, 400);
  if (!validWebhookUrl(body.url)) return json({ error: "The webhook URL must start with https://." }, 400);

  const res = await sb(env, `user_preferences?user_id=eq.${encodeURIComponent(user.id)}&select=notifications`);
  const rows = res.ok ? ((await res.json()) as Array<{ notifications?: { time_zone?: string } | null }>) : [];
  const origin = new URL(request.url).origin;
  const sent = await sendWebhook(body.url, testAlert(CHANNEL[webhookKind(body.url)], zoneOf(rows[0]?.notifications?.time_zone)), origin.startsWith("https://") ? origin : null);
  return sent.ok ? json({ ok: true }) : json({ error: sent.error ?? "The webhook refused the test." }, 502);
};
