/**
 * POST /api/telegram-webhook — Telegram calls this for button presses and for
 * messages sent to the bot.
 *
 * Public (Telegram has no dashboard session), so every call must carry the
 * random secret we gave Telegram in setWebhook, and come from the connected
 * chat; anything else gets no answer.
 *
 * Buttons: "Update agents now" (callback_data "upd:<version>", only for the
 * latest release) and "Mute 24 h" ("mute:<hours>").
 * Commands: /status, /limits, /today, /mute, /unmute, /help (_shared/telegramCommands.ts).
 */

import { DASHBOARD_VERSION } from "../_shared/version.generated";
import { describe, requestAgentUpdates } from "../_shared/agentUpdates";
import { zoneOf } from "../_shared/alertFormat";
import { latestRelease, type ReleaseEnv } from "../_shared/releases";
import { json, sb, type SbEnv } from "../_shared/supabase";
import { mute, muteHours, parseCommand, runCommand, type CommandContext } from "../_shared/telegramCommands";
import { saveTelegram, SECRET_RE, tg, type TelegramConfig } from "../_shared/telegramWebhook";

type Env = SbEnv & ReleaseEnv;

interface CallbackQuery {
  id: string;
  data?: string;
  from?: { id: number };
  message?: { message_id: number; chat: { id: number } };
}

interface Message {
  message_id: number;
  text?: string;
  from?: { id: number; is_bot?: boolean };
  chat: { id: number; type: string };
}

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const secret = request.headers.get("X-Telegram-Bot-Api-Secret-Token") || "";
  if (!SECRET_RE.test(secret)) return json({ error: "forbidden" }, 401);
  const res = await sb(env, `user_preferences?select=user_id,telegram,notifications&telegram->>webhook_secret=eq.${secret}&limit=2`);
  const users = res.ok
    ? ((await res.json()) as Array<{ user_id: string; telegram: TelegramConfig; notifications?: { time_zone?: string | null } | null }>)
    : [];
  if (users.length !== 1) return json({ error: "forbidden" }, 401);
  const { user_id: userId, telegram: cfg } = users[0];
  if (!cfg.bot_token || cfg.chat_id == null) return json({ ok: true });
  const token = cfg.bot_token;

  const origin = new URL(request.url).origin;
  const ctx: CommandContext = {
    env,
    cfg,
    tz: zoneOf(users[0].notifications?.time_zone),
    now: new Date(),
    dashboardUrl: origin.startsWith("https://") ? origin : null,
    save: (next) => saveTelegram(env, userId, next),
  };

  const update = (await request.json().catch(() => ({}))) as { callback_query?: CallbackQuery; message?: Message };

  // ------------------------------------------------------------ commands
  const msg = update.message;
  if (msg) {
    // Only the connected private chat; strangers who find the bot get nothing.
    if (msg.chat.id !== cfg.chat_id || msg.from?.id !== cfg.chat_id || msg.from?.is_bot) return json({ ok: true });
    const c = parseCommand(msg.text, cfg.bot_username);
    const reply = c ? await runCommand(ctx, c.cmd, c.args) : await runCommand(ctx, "help", "");
    await tg(token, "sendMessage", {
      chat_id: cfg.chat_id,
      text: reply.text,
      parse_mode: "HTML",
      link_preview_options: { is_disabled: true },
      ...(reply.reply_markup ? { reply_markup: reply.reply_markup } : {}),
    });
    return json({ ok: true });
  }

  // ------------------------------------------------------------- buttons
  const cq = update.callback_query;
  if (!cq?.id) return json({ ok: true });
  const answer = (text: string) => tg(token, "answerCallbackQuery", { callback_query_id: cq.id, text, show_alert: text.length > 60 });

  // Only the connected chat may press our buttons.
  if (cq.message?.chat.id !== cfg.chat_id || cq.from?.id !== cfg.chat_id) {
    await answer("This bot only takes buttons from its own chat.");
    return json({ ok: true });
  }

  const mutePress = /^mute:(\d{1,3})$/.exec(cq.data || "");
  if (mutePress) {
    const reply = await mute(ctx, muteHours(`${mutePress[1]}h`) ?? 24);
    await answer("Muted.");
    await tg(token, "sendMessage", {
      chat_id: cfg.chat_id,
      text: reply.text,
      parse_mode: "HTML",
      reply_parameters: { message_id: cq.message.message_id, allow_sending_without_reply: true },
    });
    return json({ ok: true });
  }

  const m = /^upd:(\d{1,4}\.\d{1,4}\.\d{1,4})$/.exec(cq.data || "");
  if (!m) {
    await answer("Unknown button.");
    return json({ ok: true });
  }
  const latest = await latestRelease(env);
  if (!latest || latest.version !== m[1]) {
    await answer(latest ? `This button is for ${m[1]}, but the latest release is ${latest.version}. Open the dashboard to update.` : "Couldn't check the latest release. Try again in a minute.");
    return json({ ok: true });
  }

  let text: string;
  try {
    const r = await requestAgentUpdates(env, latest.version, {
      via: "telegram", userId, chatId: cfg.chat_id, messageId: cq.message.message_id,
    });
    text = describe(r, latest.version);
    if (r.requested.length) {
      // The button did its job: keep only the release notes link.
      await tg(token, "editMessageReplyMarkup", {
        chat_id: cfg.chat_id,
        message_id: cq.message.message_id,
        reply_markup: { inline_keyboard: [[{ text: "Release notes", url: latest.url }]] },
      });
    }
  } catch {
    text = "Couldn't ask the agents to update: the database needs an update first (Settings → Database).";
  }
  await answer(text.length > 190 ? `${text.slice(0, 187)}…` : text);
  await tg(token, "sendMessage", {
    chat_id: cfg.chat_id,
    text: `⏳ ${text}${DASHBOARD_VERSION !== latest.version ? `\nThe dashboard is on ${DASHBOARD_VERSION}: redeploy it for ${latest.version}.` : ""}`,
    reply_parameters: { message_id: cq.message.message_id, allow_sending_without_reply: true },
  });
  return json({ ok: true });
};
