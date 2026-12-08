/**
 * POST /api/auth/logout — ends the session on Supabase too, so a refresh
 * token copied from this browser stops working once you sign out.
 */
interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
}

export const onRequestPost: PagesFunction<Env> = async ({ request, env }) => {
  const auth = request.headers.get("Authorization") || "";
  if (auth.startsWith("Bearer ")) {
    await fetch(`${env.SUPABASE_URL}/auth/v1/logout?scope=local`, {
      method: "POST",
      headers: { apikey: env.SUPABASE_SERVICE_KEY, Authorization: auth },
    }).catch(() => null);
  }
  return new Response(null, { status: 204, headers: { "Cache-Control": "no-store" } });
};
