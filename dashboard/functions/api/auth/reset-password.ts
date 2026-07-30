interface Env {
  SUPABASE_URL: string;
  SUPABASE_SERVICE_KEY: string;
  ALLOWED_EMAILS?: string;
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

export const onRequestPost: PagesFunction<Env> = async (context) => {
  const body = (await context.request.json()) as {
    access_token?: string;
    password?: string;
  };

  const accessToken = body.access_token || "";
  const password = body.password || "";

  if (!accessToken || password.length < 6) {
    return json(
      { error: "A valid reset link and a password of at least 6 characters are required." },
      400,
    );
  }

  const headers = {
    apikey: context.env.SUPABASE_SERVICE_KEY,
    Authorization: `Bearer ${accessToken}`,
  };
  const userResponse = await fetch(
    `${context.env.SUPABASE_URL}/auth/v1/user`,
    { headers },
  );

  if (!userResponse.ok) {
    return json({ error: "This password reset link is invalid or has expired." }, 401);
  }

  const user = (await userResponse.json()) as { email?: string };
  const email = user.email?.trim().toLowerCase() || "";
  const allowedEmails = (context.env.ALLOWED_EMAILS || "")
    .split(",")
    .map((allowedEmail) =>
      allowedEmail.trim().toLowerCase().replace(/["\r\n]/g, ""),
    )
    .filter(Boolean);

  if (allowedEmails.length > 0 && !allowedEmails.includes(email)) {
    return json({ error: "This email is not authorized." }, 403);
  }

  const updateResponse = await fetch(
    `${context.env.SUPABASE_URL}/auth/v1/user`,
    {
      method: "PUT",
      headers: {
        ...headers,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ password }),
    },
  );

  if (!updateResponse.ok) {
    return json({ error: "Unable to update your password." }, 400);
  }

  return json({ success: true });
};
