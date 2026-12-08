/**
 * app_settings (migration 010): what the dashboard and the agents share.
 *
 * - dashboard_url: where this dashboard lives, so the agents can ask it to run
 *   the alert checks (POST /api/agent-check). Written by the dashboard itself
 *   whenever it is opened, from its main address only.
 * - alerts_check: when the checks last ran. Claiming it with a conditional
 *   update keeps them at most once every CHECK_EVERY_MS, however many agents
 *   ask at the same time.
 *
 * Every function here is harmless on a database without migration 010.
 */

import { sb, type SbEnv } from "./supabase";

export const CHECK_EVERY_MS = 10 * 60 * 1000;

/**
 * The address to give the agents, or null for one they shouldn't call: plain
 * http (local dev), localhost, and Cloudflare preview deployments
 * (abc123.my-site.pages.dev, my-branch.my-site.pages.dev), which come and go.
 */
export function agentOrigin(origin: string): string | null {
  let u: URL;
  try {
    u = new URL(origin);
  } catch {
    return null;
  }
  if (u.protocol !== "https:" || u.username || u.password) return null;
  const host = u.hostname.toLowerCase();
  if (host === "localhost" || host.endsWith(".localhost")) return null;
  if (host.endsWith(".pages.dev") && host.split(".").length > 3) return null;
  return u.origin;
}

/** Remember where this dashboard lives (one upsert; nothing for previews and local dev). */
export async function rememberDashboardUrl(env: SbEnv, origin: string): Promise<boolean> {
  const url = agentOrigin(origin);
  if (!url) return false;
  try {
    const res = await sb(env, "app_settings?on_conflict=key", {
      method: "POST",
      headers: { Prefer: "resolution=merge-duplicates,return=minimal" },
      body: JSON.stringify({ key: "dashboard_url", value: { url }, updated_at: new Date().toISOString() }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

/**
 * Take the turn to run the checks. "run": go ahead; "wait": they ran less
 * than CHECK_EVERY_MS ago; "missing": no migration 010 yet (run them anyway:
 * notification_history keeps alerts from repeating).
 */
export async function claimCheck(env: SbEnv, now = Date.now()): Promise<"run" | "wait" | "missing"> {
  const before = new Date(now - CHECK_EVERY_MS).toISOString();
  const res = await sb(env, `app_settings?key=eq.alerts_check&updated_at=lt.${encodeURIComponent(before)}`, {
    method: "PATCH",
    headers: { Prefer: "return=representation" },
    body: JSON.stringify({ updated_at: new Date(now).toISOString() }),
  });
  if (res.status === 404 || res.status === 400) return "missing";
  if (!res.ok) throw new Error(`app_settings: HTTP ${res.status}`);
  const rows = (await res.json()) as unknown[];
  return Array.isArray(rows) && rows.length > 0 ? "run" : "wait";
}
