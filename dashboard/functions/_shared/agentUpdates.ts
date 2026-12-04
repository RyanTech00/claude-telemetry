/**
 * Asking agents to update themselves (agent_updates, migration 009).
 *
 * One row per machine whose agent is older than the release. The agent picks
 * it up within a minute and installs exactly that version from PyPI. Agents
 * older than 0.4.0 don't report a version and can't do this.
 */

import { compareVersions, isVersion } from "./releases";
import { sb, type SbEnv } from "./supabase";

export interface MachineRow {
  id: string;
  name: string;
  agent_version: string | null;
  last_sync_at: string | null;
  is_active: boolean | null;
}

export interface UpdateRow {
  machine_id: string;
  target_version: string;
  status: "pending" | "running" | "done" | "failed";
  requested_via: string;
  message: string | null;
  requested_at: string;
  finished_at: string | null;
}

/** Machines with their agent version (null before migration 009 or for agents older than 0.4.0). */
export async function loadMachines(env: SbEnv): Promise<MachineRow[]> {
  let res = await sb(env, "machines?select=id,name,agent_version,last_sync_at,is_active&order=name");
  if (res.status === 400) res = await sb(env, "machines?select=id,name,last_sync_at,is_active&order=name");
  if (!res.ok) return [];
  return ((await res.json()) as MachineRow[]).map((m) => ({ ...m, agent_version: isVersion(m.agent_version) ? m.agent_version : null }));
}

/** The newest request per machine. Empty before migration 009. */
export async function latestUpdates(env: SbEnv): Promise<Map<string, UpdateRow>> {
  const res = await sb(env, "agent_updates?select=machine_id,target_version,status,requested_via,message,requested_at,finished_at&order=requested_at.desc&limit=200");
  const out = new Map<string, UpdateRow>();
  if (!res.ok) return out;
  for (const r of (await res.json()) as UpdateRow[]) if (!out.has(r.machine_id)) out.set(r.machine_id, r);
  return out;
}

export interface RequestResult {
  requested: string[]; // machine names asked to update now
  already: string[]; // already asked, still pending/running
  upToDate: string[];
  unsupported: string[]; // agents older than 0.4.0
}

export async function requestAgentUpdates(
  env: SbEnv,
  version: string,
  by: { via: "dashboard" | "telegram"; userId: string | null; chatId?: number; messageId?: number },
): Promise<RequestResult> {
  if (!isVersion(version)) throw new Error("bad version");
  const result: RequestResult = { requested: [], already: [], upToDate: [], unsupported: [] };
  const machines = (await loadMachines(env)).filter((m) => m.is_active !== false);

  const openRes = await sb(env, `agent_updates?select=machine_id&status=in.(pending,running)&target_version=eq.${version}`);
  if (!openRes.ok) throw new Error(`agent_updates unavailable (HTTP ${openRes.status})`);
  const open = new Set(((await openRes.json()) as Array<{ machine_id: string }>).map((r) => r.machine_id));

  const toAsk: MachineRow[] = [];
  for (const m of machines) {
    if (!m.agent_version) result.unsupported.push(m.name);
    else if (compareVersions(m.agent_version, version) >= 0) result.upToDate.push(m.name);
    else if (open.has(m.id)) result.already.push(m.name);
    else toAsk.push(m);
  }
  for (const m of toAsk) {
    const res = await sb(env, "agent_updates", {
      method: "POST",
      headers: { Prefer: "return=minimal" },
      body: JSON.stringify({
        machine_id: m.id,
        target_version: version,
        requested_via: by.via,
        requested_by: by.userId,
        telegram_chat_id: by.chatId ?? null,
        telegram_message_id: by.messageId ?? null,
      }),
    });
    if (res.ok) result.requested.push(m.name);
    else if (res.status === 409) result.already.push(m.name); // another click got there first
    else throw new Error(`could not ask ${m.name} to update (HTTP ${res.status})`);
  }
  return result;
}

const list = (names: string[]) =>
  names.length <= 1 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

/** A short human summary, for Telegram and the dashboard. */
export function describe(r: RequestResult, version: string): string {
  const parts: string[] = [];
  if (r.requested.length) parts.push(`Updating ${list(r.requested)} to ${version}. Each PC does it within a minute while it's on.`);
  if (r.already.length) parts.push(`${list(r.already)} ${r.already.length > 1 ? "are" : "is"} already updating.`);
  if (r.unsupported.length) parts.push(`${list(r.unsupported)} run${r.unsupported.length > 1 ? "" : "s"} an agent older than 0.4.0: update ${r.unsupported.length > 1 ? "them" : "it"} by hand once (pip install --upgrade cc-telemetry).`);
  if (!parts.length) parts.push(r.upToDate.length ? `All agents are already on ${version} or newer.` : "No machines yet.");
  return parts.join(" ");
}
