import { createAccount, isAllowed } from "../../_shared/allowedEmails";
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
  if (allowedEmails(context.env).length === 0) {
    return new Response(
      JSON.stringify({ error: "This dashboard has no ALLOWED_EMAILS set yet (see the README)." }),
      { status: 503, headers: { "Content-Type": "application/json" } },
    );
  }
  if (!(await isAllowed(context.env, email))) {
    return new Response(
      JSON.stringify({ error: "Unauthorized email" }),
      { status: 403, headers: { "Content-Type": "application/json" } },
    );
  }

  const send = () => fetch(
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

  let response = await send();
  // Sign-ups are off in Supabase, so a first sign-in needs its account made.
  if (!response.ok && response.status !== 429 && (await createAccount(context.env, email))) response = await send();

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
