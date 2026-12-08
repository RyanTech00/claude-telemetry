import { readParams } from "../_shared/params";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

export const onRequestGet: PagesFunction<Env> = async (context) => {
  const url = new URL(context.request.url);
  const p = readParams(url, { start_date: "date", end_date: "date", machine_id: "uuid", project: "text", model: "text" });
  if (p instanceof Response) return p;
  const { start_date, end_date, machine_id, project, model } = p;

  const filters: string[] = [];
  if (start_date) filters.push(`date=gte.${start_date}`);
  if (end_date) filters.push(`date=lte.${end_date}`);
  if (machine_id) filters.push(`machine_id=eq.${machine_id}`);
  if (project) filters.push(`project=eq.${project}`);
  if (model) filters.push(`model=eq.${model}`);

  const query = filters.length > 0 ? `?${filters.join("&")}&order=date.desc` : "?order=date.desc";

  const response = await fetch(
    `${context.env.SUPABASE_URL}/rest/v1/daily_usage${query}`,
    {
      headers: {
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      },
    },
  );

  const data = await response.json();
  return new Response(JSON.stringify(data), {
    status: response.status,
    headers: { "Content-Type": "application/json" },
  });
};
