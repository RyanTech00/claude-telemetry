import { useEffect, useMemo, useState } from "react";
import { fetchVersions, type VersionsInfo } from "../lib/api";

// One request per page load, shared by the sidebar badge and Settings.
let pending: Promise<VersionsInfo> | null = null;

export function loadVersions(force = false): Promise<VersionsInfo> {
  if (!pending || force) {
    pending = fetchVersions().catch((e) => {
      pending = null;
      throw e;
    });
  }
  return pending;
}

export function useVersions(): VersionsInfo | null {
  const [info, setInfo] = useState<VersionsInfo | null>(null);
  useEffect(() => {
    let alive = true;
    const load = (force: boolean) =>
      loadVersions(force)
        .then((v) => alive && setInfo(v))
        .catch(() => undefined);
    load(false);
    const refresh = () => load(true);
    window.addEventListener("versions-updated", refresh);
    window.addEventListener("db-updated", refresh);
    return () => {
      alive = false;
      window.removeEventListener("versions-updated", refresh);
      window.removeEventListener("db-updated", refresh);
    };
  }, []);
  return info;
}

export function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d) return d < 0 ? -1 : 1;
  }
  return 0;
}

/** What a machine is waiting for from its user, or null. */
export function machineNeeds(m: VersionsInfo["machines"][number], latest: string | undefined): "connect" | "update" | null {
  if (m.is_active === false) return null;
  if (!m.agent_version && !m.last_sync_at) return "connect";
  if (!latest) return null;
  return !m.agent_version || compareVersions(m.agent_version, latest) < 0 ? "update" : null;
}

export interface Attention {
  /** Why Settings → Machines & versions needs a look, or null */
  machinesLabel: string | null;
  /** Why Settings → Data does, or null */
  dataLabel: string | null;
}

/** What the dots in the menu, and the Settings tabs point at. */
export function useAttention(): Attention {
  const v = useVersions();
  return useMemo(() => {
    let connect = 0;
    let update = 0;
    for (const m of v?.machines ?? []) {
      const needs = machineNeeds(m, v?.latest?.version);
      if (needs === "connect") connect++;
      if (needs === "update") update++;
    }
    const count = (n: number, what: string) => (n ? `${n} machine${n === 1 ? "" : "s"} to ${what}` : null);
    return {
      machinesLabel: [count(connect, "connect"), count(update, "update")].filter(Boolean).join(", ") || null,
      dataLabel: v?.database && v.database.current < v.database.latest ? "The database needs an update" : null,
    };
  }, [v]);
}

/** Machines were added, removed or connected: read them again. */
export const versionsChanged = () => window.dispatchEvent(new Event("versions-updated"));

export type PartState = "current" | "outdated" | "unknown";

export interface VersionsSummary {
  dashboard: PartState;
  database: PartState;
  agents: PartState;
  outdated: boolean;
}

export function summarize(v: VersionsInfo): VersionsSummary {
  const latest = v.latest?.version;
  const dashboard: PartState = !latest ? "unknown" : compareVersions(v.dashboard, latest) < 0 ? "outdated" : "current";
  const database: PartState = !v.database ? "unknown" : v.database.current < v.database.latest ? "outdated" : "current";
  const active = v.machines.filter((m) => m.is_active !== false && (m.agent_version || m.last_sync_at));
  const agents: PartState =
    !latest || active.length === 0
      ? "unknown"
      : active.some((m) => !m.agent_version || compareVersions(m.agent_version, latest) < 0)
        ? "outdated"
        : "current";
  return { dashboard, database, agents, outdated: [dashboard, database, agents].includes("outdated") };
}
