/**
 * Which machine is calling, from its id and key (X-Machine-Id, X-Api-Key): the
 * pair the agent got at setup. The key is compared here, never sent to Supabase
 * in a URL.
 */

import { sameSecret, sb, type SbEnv } from "./supabase";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export interface CallingMachine {
  id: string;
  name: string;
  readAll: boolean;
  /** Last time it used its own key (migration 011), or null. */
  ownKeyAt: string | null;
}

/** The headers' machine id and key, or null when they can't be right. */
export function machineHeaders(request: Request): { id: string; key: string } | null {
  const id = request.headers.get("X-Machine-Id") || "";
  const key = request.headers.get("X-Api-Key") || "";
  return UUID.test(id) && key && key.length <= 200 ? { id: id.toLowerCase(), key } : null;
}

/** "unknown": wrong id or key, or access taken away. "outdated": the database lacks migration 011. */
export async function callingMachine(env: SbEnv, request: Request): Promise<CallingMachine | "unknown" | "outdated" | "unavailable"> {
  const h = machineHeaders(request);
  if (!h) return "unknown";
  const res = await sb(env, `machines?id=eq.${h.id}&select=id,name,api_key,is_active,own_key_at,read_all`);
  if (res.status === 400) return "outdated";
  if (!res.ok) return "unavailable";
  const rows = (await res.json()) as Array<{
    id: string; name?: string; api_key?: string; is_active?: boolean | null; own_key_at?: string | null; read_all?: boolean;
  }>;
  const m = Array.isArray(rows) && rows.length === 1 ? rows[0] : null;
  if (!m || typeof m.api_key !== "string" || !m.api_key || !sameSecret(m.api_key, h.key) || m.is_active === false) return "unknown";
  return { id: m.id, name: m.name ?? "", readAll: m.read_all === true, ownKeyAt: m.own_key_at ?? null };
}
