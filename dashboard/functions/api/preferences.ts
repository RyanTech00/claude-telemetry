import { validWebhookUrl } from "../_shared/alertFormat";
import { withPlan } from "../_shared/plan";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

/** Never send the Telegram bot token to the browser: replace it with a status. */
function sanitize(row: Record<string, unknown>): Record<string, unknown> {
  if (!("telegram" in row)) return row;
  const tg = row.telegram as
    | { bot_token?: string; bot_id?: string; chat_id?: number | null; enabled?: boolean; bot_username?: string; chat_name?: string }
    | null;
  return {
    ...row,
    telegram: tg
      ? {
          connected: !!(tg.bot_token || tg.bot_id) && tg.chat_id != null,
          enabled: !!tg.enabled,
          bot_username: tg.bot_username ?? null,
          chat_name: tg.chat_name ?? null,
        }
      : null,
  };
}

async function getUserId(request: Request, env: Env): Promise<string | null> {
  const authHeader = request.headers.get("Authorization");
  if (!authHeader?.startsWith("Bearer ")) return null;
  const token = authHeader.slice(7);

  const res = await fetch(`${env.SUPABASE_URL}/auth/v1/user`, {
    headers: {
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${token}`,
    },
  });
  if (!res.ok) return null;
  const user = (await res.json()) as { id: string };
  return user.id;
}

export const onRequestGet: PagesFunction<Env> = async (context) => {
  const userId = await getUserId(context.request, context.env);
  if (!userId) {
    return new Response(JSON.stringify({ error: "Unauthorized" }), {
      status: 401,
      headers: { "Content-Type": "application/json" },
    });
  }

  // Try to fetch existing preferences
  const getRes = await fetch(
    `${context.env.SUPABASE_URL}/rest/v1/user_preferences?user_id=eq.${userId}`,
    {
      headers: {
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      },
    },
  );

  const rows = (await getRes.json()) as Array<Record<string, unknown>>;

  if (rows.length > 0) {
    return new Response(JSON.stringify(await withPlan(context.env, sanitize(rows[0]))), {
      headers: { "Content-Type": "application/json" },
    });
  }

  // Auto-create with defaults
  const defaults = {
    user_id: userId,
    plan_cost: null,
    plan_name: "auto",
    project_budgets: {},
    alert_thresholds: { daily: 20, weekly: 100 },
    week_start_day: "monday",
    theme: "dark",
  };

  const insertRes = await fetch(
    `${context.env.SUPABASE_URL}/rest/v1/user_preferences`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
        Prefer: "return=representation",
      },
      body: JSON.stringify(defaults),
    },
  );

  const created = await insertRes.json();
  const result = Array.isArray(created) ? created[0] : created;

  return new Response(JSON.stringify(insertRes.ok && result ? await withPlan(context.env, result) : result), {
    headers: { "Content-Type": "application/json" },
  });
};

export const onRequestPut: PagesFunction<Env> = async (context) => {
  const userId = await getUserId(context.request, context.env);
  if (!userId) {
    return new Response(JSON.stringify({ error: "Unauthorized" }), {
      status: 401,
      headers: { "Content-Type": "application/json" },
    });
  }

  const raw = await context.request.text();
  let body: Record<string, unknown> | null = null;
  try {
    if (raw.length <= 64_000) body = JSON.parse(raw) as Record<string, unknown> | null;
  } catch {
    body = null;
  }
  if (!body || typeof body !== "object" || Array.isArray(body)) {
    return new Response(JSON.stringify({ error: "Invalid preferences" }), { status: 400, headers: { "Content-Type": "application/json" } });
  }
  const notif = body.notifications as { webhook_url?: unknown } | undefined;
  if (notif && typeof notif === "object" && notif.webhook_url != null && notif.webhook_url !== "" && !validWebhookUrl(notif.webhook_url)) {
    return new Response(JSON.stringify({ error: "The webhook URL must be a public https:// address." }), { status: 400, headers: { "Content-Type": "application/json" } });
  }

  // Only allow updating known fields
  const allowed = [
    "plan_cost",
    "plan_name",
    "project_budgets",
    "alert_thresholds",
    "week_start_day",
    "theme",
    "notifications",
  ];
  const update: Record<string, unknown> = { updated_at: new Date().toISOString() };
  for (const key of allowed) {
    if (key in body) update[key] = body[key];
  }

  const res = await fetch(
    `${context.env.SUPABASE_URL}/rest/v1/user_preferences?user_id=eq.${userId}`,
    {
      method: "PATCH",
      headers: {
        "Content-Type": "application/json",
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
        Prefer: "return=representation",
      },
      body: JSON.stringify(update),
    },
  );

  const updated = await res.json();
  const result = Array.isArray(updated) ? updated[0] : updated;

  return new Response(JSON.stringify(res.ok && result && typeof result === "object" ? await withPlan(context.env, sanitize(result)) : result), {
    status: res.status,
    headers: { "Content-Type": "application/json" },
  });
};
