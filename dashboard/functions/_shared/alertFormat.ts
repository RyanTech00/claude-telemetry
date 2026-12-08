/**
 * One alert, three looks: Telegram (HTML and buttons), Discord (an embed),
 * Slack (blocks), plus plain JSON for any other webhook. Every alert and every
 * test message goes through here, so they all read the same way.
 *
 * Text may use **bold**; each channel turns it into its own markup.
 */

export type Level = "info" | "warning" | "critical" | "release" | "test";

export interface AlertField {
  name: string;
  value: string;
}

export interface Alert {
  /** Each alert goes out once per channel; this names it (see the checks for the scheme). */
  type: string;
  level: Level;
  title: string;
  /** One or two sentences. */
  text: string;
  fields: AlertField[];
  /** A short line in italics at the end. */
  tip?: string;
  /** Where the button / link goes: a dashboard page ("/limits") or a full https URL. */
  link: { path: string; label: string };
  /** Telegram only: a hand-made message (the release notice). */
  telegram?: { text: string; reply_markup?: unknown };
  /** Telegram only: offer "Mute 24 h" (all real alerts do; tests don't). */
  mutable?: boolean;
}

const ICON: Record<Level, string> = { info: "🔵", warning: "🟠", critical: "🔴", release: "🚀", test: "✅" };
const COLOR: Record<Level, number> = {
  info: 0x3b82f6,
  warning: 0xf59e0b,
  critical: 0xef4444,
  release: 0x8b5cf6,
  test: 0x10b981,
};

export const MUTE_BUTTON = { text: "🔕 Mute 24 h", callback_data: "mute:24" };

export function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

const plain = (s: string) => s.replace(/\*\*(.+?)\*\*/g, "$1");
const cut = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** The link of an alert, or null when it points into a dashboard whose address we don't know. */
export function linkUrl(alert: Alert, dashboardUrl: string | null): string | null {
  if (/^https:\/\//.test(alert.link.path)) return alert.link.path;
  return dashboardUrl ? `${dashboardUrl.replace(/\/+$/, "")}${alert.link.path}` : null;
}

// ------------------------------------------------------------------ Telegram

const tgInline = (s: string) => escapeHtml(s).replace(/\*\*(.+?)\*\*/g, "<b>$1</b>");

export function toTelegram(alert: Alert, dashboardUrl: string | null): { text: string; reply_markup?: unknown } {
  if (alert.telegram) return alert.telegram;
  const lines = [`${ICON[alert.level]} <b>${escapeHtml(alert.title)}</b>`, tgInline(alert.text)];
  if (alert.fields.length) {
    lines.push("", ...alert.fields.map((f) => `${escapeHtml(f.name)}: <b>${escapeHtml(f.value)}</b>`));
  }
  if (alert.tip) lines.push("", `<i>${tgInline(alert.tip)}</i>`);
  const row: Array<Record<string, string>> = [];
  const url = linkUrl(alert, dashboardUrl);
  if (url) row.push({ text: alert.link.label, url });
  if (alert.mutable) row.push(MUTE_BUTTON);
  return { text: lines.join("\n"), ...(row.length ? { reply_markup: { inline_keyboard: [row] } } : {}) };
}

// ------------------------------------------------------------------- Discord

export function toDiscord(alert: Alert, dashboardUrl: string | null, now = new Date()) {
  const url = linkUrl(alert, dashboardUrl);
  const description = [alert.text, alert.tip ? `*${alert.tip}*` : "", url ? `[${alert.link.label} →](${url})` : ""]
    .filter(Boolean)
    .join("\n\n");
  return {
    embeds: [
      {
        title: cut(`${ICON[alert.level]} ${alert.title}`, 256),
        ...(url ? { url } : {}),
        description: cut(description, 4096),
        color: COLOR[alert.level],
        fields: alert.fields.slice(0, 25).map((f) => ({ name: cut(f.name, 256), value: cut(f.value || "—", 1024), inline: true })),
        footer: { text: "Claude Telemetry" },
        timestamp: now.toISOString(),
      },
    ],
  };
}

// --------------------------------------------------------------------- Slack

const slackEscape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const slackInline = (s: string) => slackEscape(s).replace(/\*\*(.+?)\*\*/g, "*$1*");

export function toSlack(alert: Alert, dashboardUrl: string | null) {
  const url = linkUrl(alert, dashboardUrl);
  const blocks: unknown[] = [
    { type: "header", text: { type: "plain_text", text: cut(`${ICON[alert.level]} ${alert.title}`, 150), emoji: true } },
    { type: "section", text: { type: "mrkdwn", text: cut(slackInline(alert.text), 3000) } },
  ];
  if (alert.fields.length) {
    blocks.push({
      type: "section",
      fields: alert.fields.slice(0, 10).map((f) => ({ type: "mrkdwn", text: cut(`*${slackEscape(f.name)}*\n${slackEscape(f.value)}`, 2000) })),
    });
  }
  const context = [alert.tip ? `_${slackInline(alert.tip)}_` : "", url ? `<${url}|${slackEscape(alert.link.label)}>` : ""].filter(Boolean);
  if (context.length) blocks.push({ type: "context", elements: context.map((text) => ({ type: "mrkdwn", text })) });
  return { text: `${alert.title}: ${plain(alert.text)}`, blocks };
}

// ------------------------------------------------------------------- generic

/** Any other endpoint: the alert as plain JSON, plus the Discord embed for Discord-like services. */
export function toGeneric(alert: Alert, dashboardUrl: string | null, now = new Date()) {
  return {
    event: alert.type,
    level: alert.level,
    title: alert.title,
    text: plain(alert.text),
    fields: alert.fields,
    url: linkUrl(alert, dashboardUrl),
    sent_at: now.toISOString(),
    ...toDiscord(alert, dashboardUrl, now),
  };
}

export type WebhookKind = "discord" | "slack" | "generic";

export function webhookKind(url: string): WebhookKind {
  let host = "";
  try {
    host = new URL(url).hostname.toLowerCase();
  } catch {
    return "generic";
  }
  if (/(^|\.)discord(app)?\.com$/.test(host)) return "discord";
  if (host === "hooks.slack.com") return "slack";
  return "generic";
}

export function webhookPayload(url: string, alert: Alert, dashboardUrl: string | null, now = new Date()): unknown {
  const kind = webhookKind(url);
  if (kind === "discord") return toDiscord(alert, dashboardUrl, now);
  if (kind === "slack") return toSlack(alert, dashboardUrl);
  return toGeneric(alert, dashboardUrl, now);
}

// ------------------------------------------------------------------- sending

export interface SendResult {
  ok: boolean;
  /** The channel will keep refusing (deleted webhook, blocked bot): stop using it. */
  gone?: boolean;
  error?: string;
}

const MAX_WAIT_S = 5;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** HTTPS only, no credentials in the URL. */
export function validWebhookUrl(url: unknown): url is string {
  if (typeof url !== "string" || url.length > 2000) return false;
  try {
    const u = new URL(url);
    return u.protocol === "https:" && !u.username && !u.password;
  } catch {
    return false;
  }
}

export async function sendWebhook(url: string, alert: Alert, dashboardUrl: string | null): Promise<SendResult> {
  if (!validWebhookUrl(url)) return { ok: false, gone: true, error: "The webhook URL must start with https://." };
  const body = JSON.stringify(webhookPayload(url, alert, dashboardUrl));
  for (let attempt = 0; attempt < 2; attempt++) {
    let res: Response;
    try {
      res = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json" }, body });
    } catch {
      return { ok: false, error: "Couldn't reach the webhook." };
    }
    if (res.ok) return { ok: true };
    if (res.status === 429 && attempt === 0) {
      // Discord and Slack say how long to wait; wait a little, otherwise try on the next run.
      const data = (await res.json().catch(() => ({}))) as { retry_after?: number };
      const wait = Number(res.headers.get("Retry-After") ?? data.retry_after ?? NaN);
      if (wait > 0 && wait <= MAX_WAIT_S) {
        await sleep(wait * 1000);
        continue;
      }
      return { ok: false, error: "The webhook is rate limited; trying again later." };
    }
    const gone = res.status === 401 || res.status === 403 || res.status === 404 || res.status === 410;
    return {
      ok: false,
      gone,
      error: gone
        ? `The webhook refused the alert (HTTP ${res.status}): it was probably deleted. Paste a new URL and save.`
        : `The webhook answered HTTP ${res.status}.`,
    };
  }
  return { ok: false, error: "The webhook is rate limited; trying again later." };
}

interface TelegramReply {
  ok: boolean;
  description?: string;
  error_code?: number;
  parameters?: { retry_after?: number };
}

export async function sendTelegramMessage(token: string, chatId: number, msg: { text: string; reply_markup?: unknown }): Promise<SendResult> {
  const body = JSON.stringify({
    chat_id: chatId,
    text: msg.text,
    parse_mode: "HTML",
    link_preview_options: { is_disabled: true },
    ...(msg.reply_markup ? { reply_markup: msg.reply_markup } : {}),
  });
  for (let attempt = 0; attempt < 2; attempt++) {
    let r: TelegramReply;
    try {
      const res = await fetch(`https://api.telegram.org/bot${token}/sendMessage`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body,
      });
      r = (await res.json().catch(() => ({ ok: false, error_code: res.status }))) as TelegramReply;
    } catch {
      return { ok: false, error: "Couldn't reach Telegram." };
    }
    if (r.ok) return { ok: true };
    const wait = r.parameters?.retry_after ?? 0;
    if (r.error_code === 429 && attempt === 0 && wait > 0 && wait <= MAX_WAIT_S) {
      await sleep(wait * 1000);
      continue;
    }
    const desc = r.description ?? `error ${r.error_code ?? "?"}`;
    // 401: the token was revoked; 403: the bot was blocked; 400 "chat not found": the chat is gone.
    const gone = r.error_code === 401 || r.error_code === 403 || (r.error_code === 400 && /chat not found/i.test(desc));
    return {
      ok: false,
      gone,
      error: gone
        ? r.error_code === 401
          ? "Telegram rejected the bot token: it was revoked in @BotFather. Connect the bot again."
          : "Telegram won't deliver to this chat: the bot was blocked or the chat was deleted. Unblock the bot, then turn alerts back on."
        : `Telegram didn't take the message: ${desc}`,
    };
  }
  return { ok: false, error: "Telegram is rate limiting; trying again later." };
}

// ---------------------------------------------------------------------- time

/** A valid IANA time zone, or UTC. */
export function zoneOf(tz: unknown): string {
  if (typeof tz !== "string" || !tz || tz.length > 64) return "UTC";
  try {
    new Intl.DateTimeFormat("en-GB", { timeZone: tz });
    return tz;
  } catch {
    return "UTC";
  }
}

/** YYYY-MM-DD of this moment in that zone. */
export function dayIn(d: Date, tz: string): string {
  const p = new Intl.DateTimeFormat("en-CA", { timeZone: tz, year: "numeric", month: "2-digit", day: "2-digit" }).formatToParts(d);
  const get = (t: string) => p.find((x) => x.type === t)?.value ?? "";
  return `${get("year")}-${get("month")}-${get("day")}`;
}

/** "today 18:00", "tomorrow 09:30", "Sat 13 Dec 18:00", with " UTC" when the zone is UTC. */
export function whenLabel(d: Date, tz: string, now = new Date()): string {
  const time = new Intl.DateTimeFormat("en-GB", { timeZone: tz, hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(d);
  const day = dayIn(d, tz);
  const today = dayIn(now, tz);
  const tomorrow = dayIn(new Date(now.getTime() + 86_400_000), tz);
  const date = day === today ? "today" : day === tomorrow ? "tomorrow" : new Intl.DateTimeFormat("en-GB", { timeZone: tz, weekday: "short", day: "numeric", month: "short" }).format(d);
  return `${date} ${time}${tz === "UTC" ? " UTC" : ""}`;
}

/** "just now", "12 min ago", "3 h ago", "2 days ago". */
export function agoLabel(d: Date, now = new Date()): string {
  const min = Math.max(0, Math.round((now.getTime() - d.getTime()) / 60000));
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  const h = Math.round(min / 60);
  if (h < 48) return `${h} h ago`;
  return `${Math.round(h / 24)} days ago`;
}

export const money = (n: number) => (n >= 100 ? `$${Math.round(n).toLocaleString("en-US")}` : `$${n.toFixed(2)}`);
