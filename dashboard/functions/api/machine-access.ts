/**
 * POST /api/machine-access: what one machine may do.
 *   { action: "new_key", id }              replace its key; the old one stops working at once
 *   { action: "read_all", id, value }      let it read the usage of every machine, or only its own
 *
 * Only for the owners (ALLOWED_EMAILS), not for people added in Settings: both
 * actions decide who can read what. A new key for a machine that reads all of
 * them would give as much as the switch itself. The new key is in the answer
 * once and never cached.
 */

import { newMachineKey } from "../_shared/machineKey";
import { isOwner, json, sb, signedInUser, type SbEnv } from "../_shared/supabase";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  if (!isOwner(env, user.email)) return json({ error: "Only the owner of this dashboard can change what a machine may do." }, 403);

  const body = (await request.json().catch(() => ({}))) as { action?: unknown; id?: unknown; value?: unknown };
  if (typeof body.id !== "string" || !UUID.test(body.id)) return json({ error: "A valid machine id is required." }, 400);

  let patch: Record<string, unknown>;
  if (body.action === "new_key") patch = { api_key: newMachineKey(), own_key_at: null };
  else if (body.action === "read_all" && typeof body.value === "boolean") patch = { read_all: body.value };
  else return json({ error: "Unknown action" }, 400);

  const res = await sb(env, `machines?id=eq.${body.id}&select=id,name,os`, {
    method: "PATCH",
    headers: { Prefer: "return=representation" },
    body: JSON.stringify(patch),
  });
  if (res.status === 400) return json({ error: "The database needs an update first (Settings → Data)." }, 409);
  if (!res.ok) return json({ error: `Couldn't change the machine (database error ${res.status}).` }, 502);
  const rows = (await res.json()) as Array<{ id: string; name: string; os: string | null }>;
  if (!rows.length) return json({ error: "Machine not found." }, 404);

  return json({
    ok: true,
    machine: rows[0],
    ...(patch.api_key ? { machine_id: rows[0].id, api_key: patch.api_key, dashboard_url: new URL(request.url).origin } : {}),
  });
};
