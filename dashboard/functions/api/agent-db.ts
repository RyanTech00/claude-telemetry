/**
 * POST /api/agent-db: an agent (0.6 or newer) stores and reads its data.
 *
 * The agent sends its machine's id and key (X-Machine-Id, X-Api-Key) and one
 * operation; planOperation() (_shared/agentDb.ts) allows only what an agent
 * needs, for that machine only. The service key stays here.
 *
 *   {"op": "hello"}                          → who the key belongs to
 *   {"op": "upsert", "table", "rows"}        store usage
 *   {"op": "log", "rows"}                    a sync_log entry
 *   {"op": "update", "table", "patch", "where"}
 *   {"op": "read", "name", ...}              one of the named reads
 *   {"op": "rpc", "name", "args"}            one of the summary functions
 *
 * Answers {"rows": [...]}, or {"error": "..."} with the status.
 */

import { callingMachine, type CallingMachine } from "../_shared/agentAuth";
import { planOperation, Refused } from "../_shared/agentDb";
import { escapeHtml } from "../_shared/alertFormat";
import { json, sb, type SbEnv } from "../_shared/supabase";
import { tg, type TelegramConfig } from "../_shared/telegramWebhook";

/** 500 session rows are about 250 KB; the model lists and limits are far smaller. */
const MAX_BODY = 4_000_000;
/** How often own_key_at is refreshed. */
const SEEN_EVERY_MS = 60 * 60 * 1000;

interface Ctx {
  request: Request;
  env: SbEnv;
  waitUntil?: (p: Promise<unknown>) => void;
}

/** Record that this machine uses its own key now, at most once an hour. */
async function markSeen(env: SbEnv, m: CallingMachine): Promise<void> {
  if (m.ownKeyAt && Date.now() - Date.parse(m.ownKeyAt) < SEEN_EVERY_MS) return;
  await sb(env, `machines?id=eq.${m.id}`, {
    method: "PATCH",
    headers: { Prefer: "return=minimal" },
    body: JSON.stringify({ own_key_at: new Date().toISOString() }),
  });
}

/**
 * An update asked for from Telegram ended: answer under that message. Agents
 * with the service key do this themselves; this one can't read the bot's token.
 */
async function answerOnTelegram(env: SbEnv, machine: CallingMachine, updateId: string, ok: boolean, message: string): Promise<void> {
  const res = await sb(env, `agent_updates?id=eq.${updateId}&machine_id=eq.${machine.id}&select=requested_by,telegram_chat_id,telegram_message_id`);
  if (!res.ok) return;
  const row = ((await res.json()) as Array<{ requested_by: string | null; telegram_chat_id: number | null; telegram_message_id: number | null }>)[0];
  if (!row?.requested_by || row.telegram_chat_id == null) return;
  const prefs = await sb(env, `user_preferences?user_id=eq.${encodeURIComponent(row.requested_by)}&select=telegram`);
  const cfg = prefs.ok ? ((await prefs.json()) as Array<{ telegram: TelegramConfig | null }>)[0]?.telegram : null;
  if (!cfg?.bot_token || Number(cfg.chat_id) !== Number(row.telegram_chat_id)) return;
  await tg(cfg.bot_token, "sendMessage", {
    chat_id: cfg.chat_id,
    text: `${ok ? "✅" : "❌"} <b>${escapeHtml(machine.name)}</b>: ${escapeHtml(message)}`,
    parse_mode: "HTML",
    disable_web_page_preview: true,
    ...(row.telegram_message_id ? { reply_parameters: { message_id: row.telegram_message_id, allow_sending_without_reply: true } } : {}),
  });
}

/** PostgREST's error without anything about how the dashboard is set up. */
async function databaseError(res: Response): Promise<string> {
  const e = (await res.json().catch(() => null)) as { code?: unknown; message?: unknown } | null;
  const parts = [`database error ${res.status}`];
  if (typeof e?.code === "string") parts.push(e.code);
  if (typeof e?.message === "string") parts.push(e.message.slice(0, 300));
  return parts.join(": ");
}

export async function onRequestPost({ request, env, waitUntil }: Ctx): Promise<Response> {
  const machine = await callingMachine(env, request);
  if (machine === "unknown") return json({ error: "Unknown machine or key." }, 401);
  if (machine === "outdated") return json({ error: "The database needs an update first (Settings → Data)." }, 409);
  if (machine === "unavailable") return json({ error: "Could not read the database." }, 502);

  const later = (p: Promise<unknown>) => {
    const quiet = p.catch((e) => console.error("agent-db:", e instanceof Error ? e.name : "error"));
    if (waitUntil) waitUntil(quiet);
    return waitUntil ? Promise.resolve() : quiet;
  };

  if (Number(request.headers.get("Content-Length") ?? 0) > MAX_BODY) return json({ error: "Too much data at once." }, 413);
  const raw = await request.text();
  if (raw.length > MAX_BODY) return json({ error: "Too much data at once." }, 413);
  let op: Record<string, unknown>;
  try {
    op = JSON.parse(raw) as Record<string, unknown>;
  } catch {
    return json({ error: "Expected JSON." }, 400);
  }

  if (op?.op === "hello") {
    return json({ ok: true, machine: { id: machine.id, name: machine.name }, read_all: machine.readAll });
  }

  let plan: ReturnType<typeof planOperation>;
  try {
    plan = planOperation(op, machine);
  } catch (e) {
    if (e instanceof Refused) return json({ error: e.message }, e.status);
    throw e;
  }
  if ("rows" in plan) return json({ rows: plan.rows });

  const res = await sb(env, plan.path, {
    method: plan.method,
    ...(plan.prefer ? { headers: { Prefer: plan.prefer } } : {}),
    ...(plan.body !== undefined ? { body: JSON.stringify(plan.body) } : {}),
  });
  if (!res.ok) return json({ error: await databaseError(res) }, res.status >= 500 ? 502 : 400);

  const answer = (await res.text()) || "[]";
  let rows = JSON.parse(answer) as unknown;
  if (plan.ownRowsBy && Array.isArray(rows)) {
    const key = plan.ownRowsBy;
    rows = rows.filter((r) => (r as Record<string, unknown>)[key] === machine.id);
  }

  await later(markSeen(env, machine));
  if (op.op === "update" && op.table === "agent_updates" && Array.isArray(rows) && rows.length > 0) {
    const patch = op.patch as { status: string; message?: string };
    const id = String((op.where as { id: unknown }).id);
    if (patch.status !== "running") await later(answerOnTelegram(env, machine, id, patch.status === "done", patch.message ?? ""));
  }
  return json({ rows: Array.isArray(rows) ? rows : [] });
}
