/**
 * GET /api/auth/callback — where an older Supabase "redirect to" setting may
 * send a magic link. Supabase puts the session in the URL fragment, which
 * never reaches the server; redirecting to the app without a fragment of our
 * own lets the browser carry it over, and the app reads it from there.
 *
 * Tokens in the query string are not accepted (they would end up in logs),
 * and no code is exchanged here: the sign-in link uses the implicit flow.
 */
export const onRequestGet: PagesFunction = async (context) => {
  const origin = new URL(context.request.url).origin;
  return new Response(null, {
    status: 302,
    headers: { Location: `${origin}/`, "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" },
  });
};
