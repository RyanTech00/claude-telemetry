/**
 * The Insights chat, the browser's side (agent-chat.ts is the computer's).
 *   POST { action: "open" }                    who answers; tells that machine to look for questions often
 *   POST { action: "machine", id | null }      choose the machine that answers
 *   POST { action: "ask", question, history, time_zone }  → { id }
 *   GET  ?id=                                  how that question is going
 *
 * Owners only (ALLOWED_EMAILS): every answer uses the Claude plan signed in on
 * the owner's computer.
 */

import { zoneOf, dayIn } from "../_shared/alertFormat";
import { buildPrompt, collect, type Dataset, type Turn } from "../_shared/chatData";
import { compareVersions } from "../_shared/releases";
import { isOwner, json, sb, signedInUser, type SbEnv } from "../_shared/supabase";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const NEEDS_UPDATE = "The database needs an update first (Settings → Data).";
const FIRST_AGENT = "0.6.0";
export const MAX_QUESTION = 500;
const PER_HOUR = 30;
/** Nobody waits longer than this for an answer. */
export const GIVE_UP_MS = 4 * 60_000;

interface MachineRow { id: string; name: string; agent_version: string | null; answers_chat: boolean; chat_seen_at: string | null }

async function machines(env: SbEnv): Promise<MachineRow[] | null> {
  const res = await sb(env, "machines?select=id,name,agent_version,answers_chat,chat_seen_at&is_active=eq.true&order=name");
  return res.ok ? ((await res.json()) as MachineRow[]) : null;
}

async function owner(request: Request, env: SbEnv): Promise<{ id: string } | Response> {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  if (!isOwner(env, user.email)) return json({ error: "Only the owner of this dashboard can use the chat: it uses their Claude plan." }, 403);
  return user;
}

export const onRequestGet: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await owner(request, env);
  if (user instanceof Response) return user;
  const id = new URL(request.url).searchParams.get("id") || "";
  if (!UUID.test(id)) return json({ error: "A valid question id is required." }, 400);
  const res = await sb(env, `chat_questions?id=eq.${id}&user_id=eq.${encodeURIComponent(user.id)}&select=status,answer,evidence,datasets,created_at`);
  if (!res.ok) return json({ error: NEEDS_UPDATE }, 409);
  const row = ((await res.json()) as Array<{ status: string; answer: string | null; evidence: string[]; datasets: Dataset[]; created_at: string }>)[0];
  if (!row) return json({ error: "That question isn't there any more." }, 404);
  const waiting = row.status === "pending" || row.status === "running";
  if (waiting && Date.now() - Date.parse(row.created_at) > GIVE_UP_MS) {
    return json({
      status: "failed",
      answer: row.status === "pending" ? "The computer didn't pick up the question. Is it on, with the agent running?" : "The computer didn't finish the answer.",
      evidence: [],
    });
  }
  return json({ status: row.status, answer: row.answer, evidence: row.status === "done" ? row.evidence.flatMap((e) => row.datasets.filter((d) => d.id === e)) : [] });
};

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await owner(request, env);
  if (user instanceof Response) return user;
  const body = ((await request.json().catch(() => null)) ?? {}) as { action?: unknown; id?: unknown; question?: unknown; history?: unknown; time_zone?: unknown };
  const all = await machines(env);
  if (!all) return json({ error: NEEDS_UPDATE }, 409);
  const canAnswer = (m: MachineRow) => !!m.agent_version && compareVersions(m.agent_version, FIRST_AGENT) >= 0;

  if (body.action === "open") {
    const chosen = all.find((m) => m.answers_chat);
    if (chosen) {
      await sb(env, "app_settings?on_conflict=key", {
        method: "POST",
        headers: { Prefer: "resolution=merge-duplicates,return=minimal" },
        body: JSON.stringify({ key: "chat_open", value: {}, updated_at: new Date().toISOString() }),
      });
    }
    return json({
      machine: chosen ? { id: chosen.id, name: chosen.name, seen_at: chosen.chat_seen_at } : null,
      machines: all.map((m) => ({ id: m.id, name: m.name, can_answer: canAnswer(m) })),
    });
  }

  if (body.action === "machine") {
    const pick = body.id === null ? null : all.find((m) => m.id === body.id);
    if (pick === undefined) return json({ error: "Machine not found." }, 404);
    if (pick && !canAnswer(pick)) return json({ error: `Update the agent on ${pick.name} to ${FIRST_AGENT} first.` }, 409);
    const set = (where: string, value: boolean) =>
      sb(env, `machines?${where}`, { method: "PATCH", headers: { Prefer: "return=minimal" }, body: JSON.stringify({ answers_chat: value, chat_seen_at: null }) });
    const off = await set("answers_chat=eq.true", false);
    const on = pick ? await set(`id=eq.${pick.id}`, true) : off;
    return off.ok && on.ok ? json({ ok: true }) : json({ error: "Couldn't save that. Try again." }, 502);
  }

  if (body.action === "ask") {
    const question = typeof body.question === "string" ? body.question.trim() : "";
    if (!question || question.length > MAX_QUESTION) return json({ error: `Write a question of up to ${MAX_QUESTION} characters.` }, 400);
    const machine = all.find((m) => m.answers_chat);
    if (!machine) return json({ error: "Choose the computer that answers first." }, 409);

    const now = new Date();
    const recent = await sb(env, `chat_questions?user_id=eq.${encodeURIComponent(user.id)}&created_at=gt.${encodeURIComponent(new Date(now.getTime() - 3_600_000).toISOString())}&select=id&limit=${PER_HOUR}`);
    if (!recent.ok) return json({ error: NEEDS_UPDATE }, 409);
    if (((await recent.json()) as unknown[]).length >= PER_HOUR) return json({ error: `At most ${PER_HOUR} questions an hour. Try again later.` }, 429);

    const history: Turn[] = (Array.isArray(body.history) ? body.history : [])
      .filter((t): t is Turn => typeof t?.question === "string" && typeof t?.answer === "string")
      .slice(-4)
      .map((t) => ({ question: t.question.slice(0, MAX_QUESTION), answer: t.answer.slice(0, 1000) }));
    const tz = zoneOf(typeof body.time_zone === "string" ? body.time_zone : null);
    const datasets = await collect(env, now, tz);
    if (!datasets.length) return json({ error: "There is no usage to ask about yet." }, 409);

    // Yesterday's questions go.
    await sb(env, `chat_questions?created_at=lt.${encodeURIComponent(new Date(now.getTime() - 86_400_000).toISOString())}`, { method: "DELETE" });
    const res = await sb(env, "chat_questions?select=id", {
      method: "POST",
      headers: { Prefer: "return=representation" },
      body: JSON.stringify({ user_id: user.id, machine_id: machine.id, question, prompt: buildPrompt(question, history, datasets, dayIn(now, tz)), datasets }),
    });
    if (!res.ok) return json({ error: "Couldn't send the question. Try again." }, 502);
    return json({ id: ((await res.json()) as Array<{ id: string }>)[0].id });
  }

  return json({ error: "Unknown action" }, 400);
};
