import { allowedEmails } from "../../_shared/supabase";

interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

export const onRequestPost: PagesFunction<Env> = async (context) => {
  const body = (await context.request.json()) as { email?: string };

  if (!body.email) {
    return new Response(
      JSON.stringify({ error: "email is required" }),
      { status: 400, headers: { "Content-Type": "application/json" } },
    );
  }

  const email = body.email.trim().toLowerCase();

  // Only allowed emails get a link (and a Supabase account). No list: nobody.
  const allowed = allowedEmails(context.env);
  if (allowed.length === 0) {
    return new Response(
      JSON.stringify({ error: "This dashboard has no ALLOWED_EMAILS set yet (see the README)." }),
      { status: 503, headers: { "Content-Type": "application/json" } },
    );
  }
  if (!allowed.includes(email)) {
    return new Response(
      JSON.stringify({ error: "Unauthorized email" }),
      { status: 403, headers: { "Content-Type": "application/json" } },
    );
  }

  const response = await fetch(
    `${context.env.SUPABASE_URL}/auth/v1/magiclink`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      },
      body: JSON.stringify({
        email,
        data: {},
        gotrue_meta_security: { captcha_token: "" },
        code_challenge: null,
        code_challenge_method: null,
      }),
    },
  );

  if (!response.ok) {
    return new Response(
      JSON.stringify({ error: "Couldn't send the sign-in link. Try again in a minute." }),
      { status: response.status === 429 ? 429 : 502, headers: { "Content-Type": "application/json" } },
    );
  }

  return new Response(
    JSON.stringify({ success: true }),
    { headers: { "Content-Type": "application/json" } },
  );
};
