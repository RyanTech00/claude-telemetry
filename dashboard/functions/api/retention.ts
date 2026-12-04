/**
 * GET  /api/retention  -> { settings, storage }      (settings: null before migration 007)
 * POST /api/retention  -> body { settings: {...} } updates the policy,
 *                         body { action: "run" }   runs it now (ignores the daily throttle)
 *
 * Authenticated by the global middleware. Retention also runs automatically once a
 * day from /api/cron-check-notifications.
 */

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json" },
  });

function headers(env: Env, extra: Record<string, string> = {}): Record<string, string> {
  return {
    "Content-Type": "application/json",
    apikey: env.SUPABASE_SERVICE_KEY,
    Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
    ...extra,
  };
}

async function rpc(env: Env, fn: string, body: Record<string, unknown> = {}) {
  return fetch(`${env.SUPABASE_URL}/rest/v1/rpc/${fn}`, {
    method: "POST",
    headers: headers(env),
    body: JSON.stringify(body),
  });
}

// Editable fields and their minimums (null = keep forever). Mirrors the CHECK
// constraints in 007_retention_and_fixes.sql.
const DAY_FIELDS: Record<string, number> = {
  sync_log_days: 1,
  rate_limits_raw_days: 1,
  rate_limits_days: 1,
  gap_blocks_days: 1,
  notifications_days: 1,
  blocks_days: 30,
  sessions_days: 30,
};
const MAX_DAYS = 3650;

export const onRequestGet: PagesFunction<Env> = async ({ env }) => {
  const [settingsRes, statsRes] = await Promise.all([
    fetch(`${env.SUPABASE_URL}/rest/v1/retention_settings?id=eq.true`, { headers: headers(env) }),
    rpc(env, "get_storage_stats"),
  ]);
  // Before migration 007 neither exists: report that instead of failing.
  const settingsRows = settingsRes.ok ? ((await settingsRes.json()) as unknown[]) : [];
  const storage = statsRes.ok ? await statsRes.json() : null;
  return json({
    settings: settingsRows[0] ?? null,
    storage,
    migration_required: !settingsRes.ok,
  });
};

export const onRequestPost: PagesFunction<Env> = async ({ env, request }) => {
  let body: { action?: string; settings?: Record<string, unknown> };
  try {
    body = await request.json();
  } catch {
    return json({ error: "Invalid JSON body" }, 400);
  }

  if (body.action === "run") {
    const res = await rpc(env, "apply_retention", { p_force: true });
    return json(await res.json(), res.status);
  }

  if (body.settings && typeof body.settings === "object") {
    const patch: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(body.settings)) {
      if (key === "enabled") {
        if (typeof value !== "boolean") return json({ error: "enabled must be a boolean" }, 400);
        patch.enabled = value;
      } else if (key in DAY_FIELDS) {
        if (value === null) {
          patch[key] = null;
          continue;
        }
        const n = Number(value);
        if (!Number.isInteger(n) || n < DAY_FIELDS[key] || n > MAX_DAYS) {
          return json(
            { error: `${key} must be an integer between ${DAY_FIELDS[key]} and ${MAX_DAYS}, or null` },
            400,
          );
        }
        patch[key] = n;
      } else {
        return json({ error: `Unknown setting: ${key}` }, 400);
      }
    }
    if (Object.keys(patch).length === 0) return json({ error: "Nothing to update" }, 400);
    patch.updated_at = new Date().toISOString();

    const res = await fetch(`${env.SUPABASE_URL}/rest/v1/retention_settings?id=eq.true`, {
      method: "PATCH",
      headers: headers(env, { Prefer: "return=representation" }),
      body: JSON.stringify(patch),
    });
    const rows = await res.json();
    return json(Array.isArray(rows) ? rows[0] ?? null : rows, res.status);
  }

  return json({ error: "Expected { action: 'run' } or { settings: {...} }" }, 400);
};
