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
    email?: string;
    password?: string;
  };

  const email = body.email?.trim().toLowerCase();
  const password = body.password || "";

  if (!email || !password) {
    return json({ error: "Email and password are required." }, 400);
  }

  const allowedEmails = (context.env.ALLOWED_EMAILS || "")
    .split(",")
    .map((allowedEmail) =>
      allowedEmail.trim().toLowerCase().replace(/["\r\n]/g, ""),
    )
    .filter(Boolean);

  if (allowedEmails.length > 0 && !allowedEmails.includes(email)) {
    return json({ error: "Invalid email or password." }, 401);
  }

  const response = await fetch(
    `${context.env.SUPABASE_URL}/auth/v1/token?grant_type=password`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        apikey: context.env.SUPABASE_SERVICE_KEY,
        Authorization: `Bearer ${context.env.SUPABASE_SERVICE_KEY}`,
      },
      body: JSON.stringify({ email, password }),
    },
  );

  if (!response.ok) {
    return json({ error: "Invalid email or password." }, 401);
  }

  const session = (await response.json()) as Record<string, unknown>;
  return json({ success: true, ...session });
};
