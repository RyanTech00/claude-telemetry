/**
 * POST /api/telegram-webhook — Telegram calls this for button presses and for
 * messages sent to the bot.
 *
 * Public (Telegram has no dashboard session), so every call must carry the
 * random secret we gave Telegram in setWebhook, and come from a connected
 * chat; anything else gets no answer. The dashboard's bot serves every account:
 * the chat says whose message it is, and "/start <code>" connects a new one.
 *
 * Buttons: "Update agents now" (callback_data "upd:<version>", only for the
 * latest release) and "Mute 24 h" ("mute:<hours>").
 * Commands: /status, /limits, /today, /mute, /unmute, /help (_shared/telegramCommands.ts).
 */

import { DASHBOARD_VERSION } from "../_shared/version.generated";
import { describe, requestAgentUpdates } from "../_shared/agentUpdates";
import { zoneOf } from "../_shared/alertFormat";
import { latestRelease, type ReleaseEnv } from "../_shared/releases";
import { json, sameSecret, sb, type SbEnv } from "../_shared/supabase";
import { connectedRow, LINK_RE, linkIsOpen, loadBot, withBot, type Bot, type Chat } from "../_shared/telegramBot";
import { HELP, mute, muteHours, parseCommand, runCommand, type CommandContext } from "../_shared/telegramCommands";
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
  chat: Chat;
}

interface UserRow {
  user_id: string;
  telegram: TelegramConfig;
  notifications?: { time_zone?: string | null } | null;
}

const COLUMNS = "select=user_id,telegram,notifications";

async function find(env: Env, where: string): Promise<UserRow[]> {
  const res = await sb(env, `user_preferences?${COLUMNS}&${where}`);
  return res.ok ? ((await res.json()) as UserRow[]) : [];
}

/** The accounts whose chat with the dashboard's bot this is; one person can have two. */
async function chatOwners(env: Env, bot: Bot, chat: number): Promise<UserRow[]> {
  const rows = (await find(env, `telegram->>chat_id=eq.${chat}`))
    .map((u) => ({ ...u, telegram: withBot(u.telegram, bot) as TelegramConfig }))
    .filter((u) => u.telegram?.shared && u.telegram.chat_id === chat);
  // The one that gets the alerts speaks for the chat.
  return rows.sort((a, b) => Number(!!b.telegram.enabled) - Number(!!a.telegram.enabled));
}

/** "/start <code>" from the link in Settings: this chat is that account's. */
async function connectChat(env: Env, bot: Bot, code: string, chat: Chat): Promise<boolean> {
  const rows = (await find(env, `telegram->>link_code=eq.${code}&limit=2`)).map((u) => ({ ...u, telegram: withBot(u.telegram, bot) as TelegramConfig }));
  const row = rows[0];
  if (rows.length !== 1 || !row.telegram.shared || row.telegram.link_code !== code || row.telegram.chat_id != null || !linkIsOpen(row.telegram)) return false;
  const alerted = (await chatOwners(env, bot, chat.id)).some((u) => u.telegram.enabled);
  const next = connectedRow(row.telegram, chat, alerted);
  if (!(await saveTelegram(env, row.user_id, next))) return false;
  await tg(bot.bot_token, "sendMessage", {
    chat_id: chat.id,
    text: alerted
      ? "<b>Connected</b>\nThis chat already gets the alerts of another account, so this one only gets its sign-in codes. You can change that in Settings."
      : `<b>Connected</b>\n${HELP.split("\n").slice(1).join("\n")}`,
    parse_mode: "HTML",
  });
  return true;
}

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const secret = request.headers.get("X-Telegram-Bot-Api-Secret-Token") || "";
  if (!SECRET_RE.test(secret)) return json({ error: "forbidden" }, 401);
  const bot = await loadBot(env);
  const isShared = !!bot?.webhook_secret && sameSecret(secret, bot.webhook_secret);

  const update = (await request.json().catch(() => ({}))) as { callback_query?: CallbackQuery; message?: Message };

  let users: UserRow[];
  if (bot && isShared) {
    const from = update.message?.from ?? update.callback_query?.from;
    const chat = update.message?.chat ?? update.callback_query?.message?.chat;
    // Only private chats: there the chat's id is the person's.
    if (!chat || !Number.isSafeInteger(chat.id) || from?.id !== chat.id || update.message?.from?.is_bot) return json({ ok: true });
    const code = LINK_RE.exec(update.message?.text?.trim() ?? "")?.[1];
    if (code && (await connectChat(env, bot, code, update.message!.chat))) return json({ ok: true });
    users = await chatOwners(env, bot, chat.id);
    if (!users.length) return json({ ok: true }); // strangers who find the bot get nothing
  } else {
    // A bot of one account, from before 0.6.
    users = await find(env, `telegram->>webhook_secret=eq.${secret}&limit=2`);
    if (users.length !== 1) return json({ error: "forbidden" }, 401);
  }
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
    // Muting is about the chat: it holds for every account in it.
    save: async (next) => {
      const saved = await Promise.all(users.map((u, i) => saveTelegram(env, u.user_id, i ? { ...u.telegram, muted_until: next.muted_until } : next)));
      return saved.every(Boolean);
    },
  };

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
    text = "Couldn't ask the agents to update: the database needs an update first (Settings → Data).";
  }
  await answer(text.length > 190 ? `${text.slice(0, 187)}…` : text);
  await tg(token, "sendMessage", {
    chat_id: cfg.chat_id,
    text: `${text}${DASHBOARD_VERSION !== latest.version ? `\nThe dashboard is on ${DASHBOARD_VERSION}: redeploy it for ${latest.version}.` : ""}`,
    reply_parameters: { message_id: cq.message.message_id, allow_sending_without_reply: true },
  });
  return json({ ok: true });
};
