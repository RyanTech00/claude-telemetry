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

/** The owners: the emails in the ALLOWED_EMAILS secret (allowedEmails.ts adds the ones from Settings). Empty means nobody can: the dashboard fails closed. */
export function allowedEmails(env: { ALLOWED_EMAILS?: string }): string[] {
  return (env.ALLOWED_EMAILS || "")
    .split(",")
    .map((e) => e.trim().toLowerCase().replace(/["\r\n]/g, ""))
    .filter(Boolean);
}

/** Whether this email is an owner (on ALLOWED_EMAILS). */
export function isOwner(env: SbEnv, email: string | null): boolean {
  return !!email && allowedEmails(env).includes(email);
}

/** Compares two secrets in the same time whatever they hold. */
export function sameSecret(a: string, b: string): boolean {
  const ea = new TextEncoder().encode(a);
  const eb = new TextEncoder().encode(b);
  let diff = ea.length ^ eb.length;
  for (let i = 0; i < Math.max(ea.length, eb.length); i++) diff |= (ea[i] ?? 0) ^ (eb[i] ?? 0);
  return diff === 0;
}

export function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}
