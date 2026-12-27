/**
 * POST /api/machine-access: what one machine may do.
 *   { action: "new_key", id }              replace its key; the old one stops working at once
 *   { action: "connect", id }              the same for a machine that never connected
 *   { action: "read_all", id, value }      let it read the usage of every machine, or only its own
 *
 * "connect" is for anyone who may sign in: it gives no more than adding a machine
 * does, and the update itself only matches one that never sent anything and
 * reads only its own data. The rest is only for the owners (ALLOWED_EMAILS),
 * not for people added in Settings: it decides who can read what. A new key for a machine that reads all of
 * them would give as much as the switch itself. The new key is in the answer
 * once and never cached.
 */

import { isAllowed } from "../_shared/allowedEmails";
import { newMachineKey } from "../_shared/machineKey";
import { isOwner, json, sb, signedInUser, type SbEnv } from "../_shared/supabase";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  const body = (await request.json().catch(() => ({}))) as { action?: unknown; id?: unknown; value?: unknown };
  const connect = body.action === "connect";
  if (!(connect ? await isAllowed(env, user.email) : isOwner(env, user.email))) {
    return json({ error: connect ? "Your account can't do this." : "Only the owner of this dashboard can change what a machine may do." }, 403);
  }
  if (typeof body.id !== "string" || !UUID.test(body.id)) return json({ error: "A valid machine id is required." }, 400);

  let patch: Record<string, unknown>;
  if (connect || body.action === "new_key") patch = { api_key: newMachineKey(), own_key_at: null };
  else if (body.action === "read_all" && typeof body.value === "boolean") patch = { read_all: body.value };
  else return json({ error: "Unknown action" }, 400);

  const res = await sb(env, `machines?id=eq.${body.id}${connect ? "&last_sync_at=is.null&own_key_at=is.null&read_all=is.false" : ""}&select=id,name,os`, {
    method: "PATCH",
    headers: { Prefer: "return=representation" },
    body: JSON.stringify(patch),
  });
  if (res.status === 400) return json({ error: "The database needs an update first (Settings → Data)." }, 409);
  if (!res.ok) return json({ error: `Couldn't change the machine (database error ${res.status}).` }, 502);
  const rows = (await res.json()) as Array<{ id: string; name: string; os: string | null }>;
  if (!rows.length) return json({ error: connect ? "This machine has connected before. The owner can give it a new key." : "Machine not found." }, connect ? 409 : 404);

  return json({
    ok: true,
    machine: rows[0],
    ...(patch.api_key ? { machine_id: rows[0].id, api_key: patch.api_key, dashboard_url: new URL(request.url).origin } : {}),
  });
};
