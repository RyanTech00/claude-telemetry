/**
 * POST /api/generate-agent-config { name, os } — registers a new machine and
 * returns what its agent needs to sync.
 *
 * The agent sends its data here (POST /api/agent-db) with this machine's own
 * key, which opens nothing else; the project's service key never leaves the
 * dashboard. Only signed-in users on ALLOWED_EMAILS get here (the middleware
 * checks, and so does this route), and the reply is never cached.
 */
import { isAllowed } from "../_shared/allowedEmails";
import { newMachineKey } from "../_shared/machineKey";
import { json, signedInUser } from "../_shared/supabase";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

const OSES = new Set(["windows", "linux", "macos"]);
// A label shown in the dashboard: printable, at most 64 characters.
const NAME_RE = /^[^\u0000-\u001f\u007f<>]{1,64}$/;

export const onRequestPost: PagesFunction<Env> = async (context) => {
  const user = await signedInUser(context.request, context.env);
  if (!user) return json({ error: "Authentication required" }, 401);
  if (!(await isAllowed(context.env, user.email))) return json({ error: "This account isn't allowed on this dashboard." }, 403);

  const body = (await context.request.json().catch(() => ({}))) as { name?: unknown; os?: unknown };
  const name = typeof body.name === "string" ? body.name.trim() : "";
  if (!NAME_RE.test(name)) return json({ error: "Give the machine a name of 1 to 64 characters." }, 400);
  const os = typeof body.os === "string" && OSES.has(body.os) ? body.os : null;

  const machine_id = crypto.randomUUID();
  const api_key = newMachineKey();

  const response = await fetch(`${context.env.SUPABASE_URL}/rest/v1/machines`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      apikey: context.env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      Prefer: "return=minimal",
    },
    body: JSON.stringify({ id: machine_id, name, api_key, os, hostname: name, read_all: false }),
  });
  if (response.status === 400) {
    // No read_all column yet (migration 011).
    return json({ error: "The database needs an update first (Settings → Data)." }, 409);
  }
  if (!response.ok) {
    return json({ error: `Couldn't register the machine (database error ${response.status}).` }, 502);
  }

  return json({
    machine_id,
    api_key,
    dashboard_url: new URL(context.request.url).origin,
  });
};
