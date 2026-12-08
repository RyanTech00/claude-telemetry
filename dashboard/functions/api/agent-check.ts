/**
 * POST /api/agent-check: an agent asks the dashboard to run the alert checks.
 *
 * Alerts, release notices and the daily retention run need something to call
 * them every 15 minutes, and Cloudflare Pages has no scheduler of its own. The
 * agents' daemons run all the time anyway, so from 0.5.1 they do it: each one
 * calls this every 15 minutes (the address comes from app_settings, written by
 * the dashboard). The checks run at most once every 10 minutes, whoever asks;
 * an external scheduler on /api/cron-check-notifications keeps working.
 *
 * Auth: the machine's id and api_key (X-Machine-Id, X-Api-Key), the pair the
 * agent got at setup. The key is compared here, never sent to Supabase in a URL.
 * The answer is sent first; the checks go on in the background.
 */

import { claimCheck, rememberDashboardUrl } from "../_shared/appSettings";
import { json, sb } from "../_shared/supabase";
import { runChecks, type Env } from "./cron-check-notifications";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** Same time whatever the input, so the key can't be guessed byte by byte. */
function sameKey(a: string, b: string): boolean {
  const ea = new TextEncoder().encode(a);
  const eb = new TextEncoder().encode(b);
  let diff = ea.length ^ eb.length;
  for (let i = 0; i < Math.max(ea.length, eb.length); i++) diff |= (ea[i] ?? 0) ^ (eb[i] ?? 0);
  return diff === 0;
}

async function knownMachine(env: Env, id: string, key: string): Promise<boolean> {
  const res = await sb(env, `machines?id=eq.${id}&select=api_key`);
  if (!res.ok) return false;
  const rows = (await res.json()) as Array<{ api_key?: string }>;
  return rows.length === 1 && typeof rows[0].api_key === "string" && sameKey(rows[0].api_key, key);
}

interface Ctx {
  request: Request;
  env: Env;
  waitUntil?: (p: Promise<unknown>) => void;
}

export async function onRequestPost(context: Ctx): Promise<Response> {
  const { request, env } = context;
  const id = request.headers.get("X-Machine-Id") || "";
  const key = request.headers.get("X-Api-Key") || "";
  if (!UUID.test(id) || !key || key.length > 200 || !(await knownMachine(env, id, key))) {
    return json({ error: "Unknown machine." }, 401);
  }

  let turn: "run" | "wait" | "missing";
  try {
    turn = await claimCheck(env);
  } catch {
    return json({ error: "Could not read the database." }, 502);
  }
  if (turn === "wait") return json({ ok: true, ran: false });

  const origin = new URL(request.url).origin;
  const work = (async () => {
    try {
      await runChecks(env, origin);
      // The address the agent reached is the one to keep (it may have moved).
      await rememberDashboardUrl(env, origin);
    } catch (e) {
      console.error("agent-check:", e instanceof Error ? e.name : "error");
    }
  })();
  if (context.waitUntil) context.waitUntil(work);
  else await work;
  return json({ ok: true, ran: true });
}
