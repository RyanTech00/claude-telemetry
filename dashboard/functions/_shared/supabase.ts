/** Small helpers shared by the functions: PostgREST with the service key, and who is signed in. */

export interface SbEnv {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

export function sb(env: SbEnv, path: string, init: RequestInit = {}): Promise<Response> {
  return fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      apikey: env.SUPABASE_SERVICE_KEY,
      Authorization: `Bearer ${env.SUPABASE_SERVICE_KEY}`,
      ...(init.headers ?? {}),
    },
  });
}

export async function signedInUser(request: Request, env: SbEnv): Promise<{ id: string; email: string | null } | null> {
  const auth = request.headers.get("Authorization") || "";
  if (!auth.startsWith("Bearer ")) return null;
  const res = await fetch(`${env.SUPABASE_URL}/auth/v1/user`, {
    headers: { apikey: env.SUPABASE_SERVICE_KEY, Authorization: auth },
  });
  if (!res.ok) return null;
  const u = (await res.json()) as { id?: string; email?: string };
  if (typeof u.id !== "string") return null;
  return { id: u.id, email: typeof u.email === "string" ? u.email.toLowerCase() : null };
}

/** ALLOWED_EMAILS, when set, decides who may change things (same rule as signing in). */
export function mayChange(env: SbEnv, email: string | null): boolean {
  const allowed = (env.ALLOWED_EMAILS || "")
    .split(",")
    .map((e) => e.trim().toLowerCase())
    .filter(Boolean);
  return allowed.length === 0 || (!!email && allowed.includes(email));
}

export function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}
