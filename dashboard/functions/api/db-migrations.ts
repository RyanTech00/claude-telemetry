/**
 * GET  /api/db-migrations  → which migrations this database still needs
 * POST /api/db-migrations  { token } → apply them (see functions/_shared/dbMigrations.ts)
 *
 * Signed-in users only (middleware). Applying also needs the email to be in
 * ALLOWED_EMAILS when that is set, like signing in. Answers never carry the token.
 */

import { applyMigrations, dbStatus, MigrationError, type DbEnv } from "../_shared/dbMigrations";

interface Env extends DbEnv {
  ALLOWED_EMAILS?: string;
}

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}

function failure(e: unknown): Response {
  if (e instanceof MigrationError) return json({ error: e.message }, e.status);
  console.error("db-migrations:", e instanceof Error ? e.name : "error");
  return json({ error: "Something went wrong while updating the database." }, 500);
}

async function signedInEmail(request: Request, env: Env): Promise<string | null> {
  const auth = request.headers.get("Authorization") || "";
  const res = await fetch(`${env.SUPABASE_URL}/auth/v1/user`, {
    headers: { apikey: env.SUPABASE_SERVICE_KEY, Authorization: auth },
  });
  if (!res.ok) return null;
  const user = (await res.json()) as { email?: string };
  return typeof user.email === "string" ? user.email.toLowerCase() : null;
}

export const onRequestGet: PagesFunction<Env> = async (context) => {
  try {
    return json(await dbStatus(context.env));
  } catch (e) {
    return failure(e);
  }
};

export const onRequestPost: PagesFunction<Env> = async (context) => {
  const { request, env } = context;
  if (!(request.headers.get("Content-Type") || "").includes("application/json")) {
    return json({ error: "Expected JSON" }, 415);
  }
  const raw = await request.text();
  if (raw.length > 2000) return json({ error: "Request too large" }, 413);
  let body: { token?: unknown };
  try {
    body = JSON.parse(raw);
  } catch {
    return json({ error: "Expected JSON" }, 400);
  }

  const allowed = (env.ALLOWED_EMAILS || "")
    .split(",")
    .map((e) => e.trim().toLowerCase())
    .filter(Boolean);
  if (allowed.length > 0) {
    const email = await signedInEmail(request, env);
    if (!email || !allowed.includes(email)) return json({ error: "Your account can't update the database." }, 403);
  }

  try {
    const result = await applyMigrations(env, body.token);
    return json(result, result.failed ? 422 : 200);
  } catch (e) {
    return failure(e);
  }
};
