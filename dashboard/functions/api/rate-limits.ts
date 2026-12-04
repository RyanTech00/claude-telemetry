interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const COLUMNS =
  "id,machine_id,timestamp,window_5h_percent,window_1w_percent,session_cost_usd,session_duration_seconds," +
  "source,five_hour_resets_at,seven_day_resets_at,details";
const LEGACY_COLUMNS =
  "id,machine_id,timestamp,window_5h_percent,window_1w_percent,session_cost_usd,session_duration_seconds";

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json" } });
}

/**
 * GET /api/rate-limits?machine_id=&limit=&since=
 * Plan limit readings, newest first. `since` (ISO time) is for the history chart.
 */
export const onRequestGet: PagesFunction<Env> = async (context) => {
  const url = new URL(context.request.url);
  const machineId = url.searchParams.get("machine_id");
  const limitRaw = url.searchParams.get("limit") || "50";
  const since = url.searchParams.get("since");

  if (machineId && !UUID_RE.test(machineId)) return json({ error: "Invalid machine_id" }, 400);
  const limit = /^\d{1,4}$/.test(limitRaw) ? Number(limitRaw) : NaN;
  if (!(limit >= 1 && limit <= 5000)) return json({ error: "Invalid limit" }, 400);
  if (since && Number.isNaN(Date.parse(since))) return json({ error: "Invalid since" }, 400);

  const filters = new URLSearchParams();
  if (machineId) filters.set("machine_id", `eq.${machineId}`);
  if (since) filters.set("timestamp", `gte.${new Date(since).toISOString()}`);
  filters.set("order", "timestamp.desc");
  filters.set("limit", String(limit));

  const headers = {
    apikey: context.env.SUPABASE_SERVICE_KEY,
    Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
  };
  const base = `${context.env.SUPABASE_URL}/rest/v1/rate_limits`;
  let response = await fetch(`${base}?select=${COLUMNS}&${filters}`, { headers });
  if (response.status === 400) {
    // Database without migration 008: the new columns don't exist yet.
    response = await fetch(`${base}?select=${LEGACY_COLUMNS}&${filters}`, { headers });
  }
  return json(await response.json(), response.status);
};
