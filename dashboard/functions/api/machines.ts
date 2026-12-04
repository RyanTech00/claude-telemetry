interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

export const onRequestGet: PagesFunction<Env> = async (context) => {
  const url = new URL(context.request.url);
  const active_only = url.searchParams.get("active_only") !== "false";

  let query = "?order=last_sync_at.desc.nullslast";
  if (active_only) query += "&is_active=eq.true";

  const response = await fetch(
    `${context.env.SUPABASE_URL}/rest/v1/machines${query}`,
    {
      headers: {
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      },
    },
  );

  const data = await response.json();
  // Never send the per-machine api_key to the browser — no page needs it.
  // (Stripped here rather than with ?select=..., so new columns such as
  // sync_interval_minutes come through without breaking older schemas.)
  const safe = Array.isArray(data)
    ? data.map(({ api_key: _omit, ...rest }: Record<string, unknown>) => rest)
    : data;
  return new Response(JSON.stringify(safe), {
    status: response.status,
    headers: { "Content-Type": "application/json" },
  });
};
