/**
 * Who may sign in (Settings → General).
 *   GET                            the list
 *   POST { action: "add", email }     let someone in
 *   POST { action: "remove", email }  take someone out, at once
 *
 * Only the owners (the ALLOWED_EMAILS secret) change it, and the owners
 * themselves can't be changed here: nobody can lock them out from a browser.
 */

import { addedEmails, addEmail, cleanEmail, createAccount, isAllowed, MAX_ADDED, removeEmail, stopAlerts } from "../_shared/allowedEmails";
import { allowedEmails, isOwner, json, signedInUser, type SbEnv } from "../_shared/supabase";

function maskEmail(email: string): string {
  const [local, domain] = email.split("@");
  if (!domain) return "***";
  return `${local.length > 2 ? `${local[0]}***${local[local.length - 1]}` : "***"}@${domain}`;
}

const NEEDS_UPDATE = "The database didn't accept it. Check Settings → Data for a pending update.";

export const onRequestGet: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  if (!(await isAllowed(env, user.email))) return json({ error: "Your account can't do this." }, 403);
  const canManage = isOwner(env, user.email);
  const added = await addedEmails(env).catch(() => null);
  return json({
    owners: allowedEmails(env).map(maskEmail),
    // In full only for the owners, who need to tell them apart.
    added: (added ?? []).map((e) => (canManage ? e : maskEmail(e))),
    can_manage: canManage,
    error: added ? null : NEEDS_UPDATE,
  });
};

export const onRequestPost: PagesFunction<SbEnv> = async ({ request, env }) => {
  const user = await signedInUser(request, env);
  if (!user) return json({ error: "Sign in again." }, 401);
  if (!user.email || !isOwner(env, user.email)) return json({ error: "Only the owner of this dashboard can change who signs in." }, 403);

  const body = (await request.json().catch(() => null)) as { action?: unknown; email?: unknown } | null;
  const email = cleanEmail(body?.email);
  if (!email) return json({ error: "That doesn't look like an email address." }, 400);
  if (isOwner(env, email)) return json({ error: "That email is an owner, set in Cloudflare (ALLOWED_EMAILS)." }, 409);

  if (body?.action === "add") {
    const added = await addedEmails(env);
    if (!added) return json({ error: NEEDS_UPDATE }, 502);
    if (added.includes(email)) return json({ error: "That email can already sign in." }, 409);
    if (added.length >= MAX_ADDED) return json({ error: `At most ${MAX_ADDED} emails can be added.` }, 409);
    if (!(await addEmail(env, email, user.email))) return json({ error: NEEDS_UPDATE }, 502);
    // If this fails, asking for the sign-in link tries again.
    await createAccount(env, email);
    return json({ ok: true });
  }
  if (body?.action === "remove") {
    const removed = await removeEmail(env, email);
    if (removed === null) return json({ error: NEEDS_UPDATE }, 502);
    if (!removed) return json({ error: "That email isn't on the list." }, 404);
    return json({ ok: true, alerts_stopped: await stopAlerts(env, email) });
  }
  return json({ error: "Unknown action" }, 400);
};
