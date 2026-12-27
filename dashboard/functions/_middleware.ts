/**
 * Every /api/* request needs a signed-in user whose email is in ALLOWED_EMAILS
 * or was added in Settings (_shared/allowedEmails.ts), except the few routes below that check their own credentials.
 *
 * A valid Supabase session alone is not enough: anyone holding the project's
 * anon key could sign up on Supabase directly and get one. The allowlist is
 * checked here, on every request, so removing an email takes effect at once.
 * Without ALLOWED_EMAILS nothing is open (it is required, see the README).
 */

import { isAllowed } from "./_shared/allowedEmails";
import { allowedEmails } from "./_shared/supabase";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

// Routes that check their own credentials.
const PUBLIC_PATHS = new Set([
  "/api/auth/login", // sends a magic link to allowed emails only
  "/api/auth/callback",
  "/api/auth/telegram", // one-time codes, allowed emails only
  "/api/cron-check-notifications", // X-Cron-Secret
  // Agents asking for the alert checks: checked against the machine's own key.
  "/api/agent-check",
  "/api/agent-db", // agents sending their data: the same key
  "/api/agent-chat", // the computer that answers the Insights chat: the same key
  // Telegram button presses and commands: checked against the secret Telegram sends with each call.
  "/api/telegram-webhook",
]);

const json = (data: unknown, status: number) =>
  new Response(JSON.stringify(data), { status, headers: { "Content-Type": "application/json", "Cache-Control": "no-store" } });

/** The path as the router may see it: decoded, single slashes, lower case. */
function normalize(pathname: string): string | null {
  try {
    return decodeURIComponent(pathname).replace(/\/{2,}/g, "/").toLowerCase();
  } catch {
    return null;
  }
}

export const onRequest: PagesFunction<Env> = async (context) => {
  const url = new URL(context.request.url);
  const path = normalize(url.pathname);
  if (path === null) return json({ error: "Bad path" }, 400);

  // Static files and pages.
  if (!path.startsWith("/api/") && path !== "/api") return context.next();
  // Exact routes only: "/API/x" or "//api/x" don't slip past as something else.
  if (PUBLIC_PATHS.has(path) && url.pathname === path) return context.next();

  const authHeader = context.request.headers.get("Authorization");
  if (!authHeader?.startsWith("Bearer ") || authHeader.length > 4096) {
    return json({ error: "Authentication required" }, 401);
  }

  if (allowedEmails(context.env).length === 0) {
    return json({ error: "The dashboard has no ALLOWED_EMAILS set: nobody can use it until it is (see the README)." }, 503);
  }

  let userResponse: Response;
  try {
    userResponse = await fetch(`${context.env.SUPABASE_URL}/auth/v1/user`, {
      headers: { apikey: context.env.SUPABASE_SERVICE_KEY, Authorization: authHeader },
    });
  } catch {
    return json({ error: "Couldn't reach Supabase to check the sign-in." }, 502);
  }
  if (!userResponse.ok) return json({ error: "Invalid or expired token" }, 401);
  const user = (await userResponse.json().catch(() => null)) as { email?: unknown } | null;
  const email = typeof user?.email === "string" ? user.email.toLowerCase() : "";
  if (!(await isAllowed(context.env, email))) return json({ error: "This account isn't allowed on this dashboard." }, 403);

  return context.next();
};
