/**
 * POST /api/agent-chat: the computer's side of the Insights chat, signed with
 * the machine's id and key.
 *   { action: "poll" }                 → { enabled, fast, question: { id, prompt } | null }
 *   { action: "answer", id, text }     what Claude Code replied
 *   { action: "answer", id, error }    why it couldn't
 *
 * A machine gets questions only while an owner has chosen it to answer, and
 * only its own. A question is handed out once.
 */

import { callingMachine } from "../_shared/agentAuth";
import { parseAnswer, type Dataset } from "../_shared/chatData";
import { json, sb, type SbEnv } from "../_shared/supabase";
import { GIVE_UP_MS } from "./chat";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const MAX_BODY = 64_000;
/** After the chat was opened, look for questions every few seconds for this long. */
const FAST_MS = 5 * 60_000;

const returning = { Prefer: "return=representation" };

async function rowsOf<T>(p: Promise<Response>): Promise<T[]> {
  const res = await p;
  return res.ok ? ((await res.json()) as T[]) : [];
}

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const machine = await callingMachine(env, request);
  if (machine === "unknown") return json({ error: "Unknown machine or key." }, 401);
  if (machine === "outdated") return json({ enabled: false });
  if (machine === "unavailable") return json({ error: "Could not read the database." }, 502);
  const raw = await request.text();
  if (raw.length > MAX_BODY) return json({ error: "Too long." }, 413);
  let body: { action?: unknown; id?: unknown; text?: unknown; error?: unknown };
  try {
    body = (JSON.parse(raw) ?? {}) as typeof body;
  } catch {
    return json({ error: "Expected JSON." }, 400);
  }
  const now = Date.now();

  if (body.action === "poll") {
    const on = await rowsOf(sb(env, `machines?id=eq.${machine.id}&answers_chat=eq.true&select=id`, {
      method: "PATCH", headers: returning, body: JSON.stringify({ chat_seen_at: new Date(now).toISOString() }),
    }));
    if (!on.length) return json({ enabled: false });
    const since = encodeURIComponent(new Date(now - GIVE_UP_MS).toISOString());
    const waiting = await rowsOf<{ id: string }>(sb(env, `chat_questions?machine_id=eq.${machine.id}&status=eq.pending&created_at=gt.${since}&select=id&order=created_at&limit=1`));
    // Claimed with a condition, so two agents on one machine don't both answer.
    const [question] = waiting.length
      ? await rowsOf<{ id: string; prompt: string }>(sb(env, `chat_questions?id=eq.${waiting[0].id}&status=eq.pending&select=id,prompt`, {
          method: "PATCH", headers: returning, body: JSON.stringify({ status: "running" }),
        }))
      : [];
    const opened = await rowsOf(sb(env, `app_settings?key=eq.chat_open&updated_at=gt.${encodeURIComponent(new Date(now - FAST_MS).toISOString())}&select=key`));
    return json({ enabled: true, fast: !!question || opened.length > 0, question: question ?? null });
  }

  if (body.action === "answer") {
    if (typeof body.id !== "string" || !UUID.test(body.id)) return json({ error: "A valid question id is required." }, 400);
    const mine = `chat_questions?id=eq.${body.id}&machine_id=eq.${machine.id}&status=eq.running`;
    const [row] = await rowsOf<{ datasets: Dataset[] }>(sb(env, `${mine}&select=datasets`));
    if (!row) return json({ error: "Not waiting for that answer." }, 404);
    const parsed = typeof body.text === "string" ? parseAnswer(body.text, row.datasets) : null;
    const patch = parsed
      ? { status: "done", ...parsed }
      : { status: "failed", answer: typeof body.error === "string" && body.error ? body.error.slice(0, 300) : "Claude's answer couldn't be read. Try again." };
    const res = await sb(env, mine, { method: "PATCH", headers: { Prefer: "return=minimal" }, body: JSON.stringify({ ...patch, finished_at: new Date(now).toISOString() }) });
    return res.ok ? json({ ok: true }) : json({ error: "Couldn't save the answer." }, 502);
  }

  return json({ error: "Unknown action" }, 400);
};
