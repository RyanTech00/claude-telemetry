import { useEffect, useState } from "react";
import { requestAgentUpdate, sendReleasePreview, telegramAction, type VersionsInfo } from "../lib/api";
import { AttentionDot } from "./AttentionDot";
import { compareVersions, loadVersions, machineNeeds, summarize, useVersions, type PartState } from "../hooks/useVersions";

function Badge({ state, outdatedLabel = "Update available", unknownLabel = "Unknown" }: { state: PartState; outdatedLabel?: string; unknownLabel?: string }) {
  const cls =
    state === "current"
      ? "bg-emerald-500/20 text-emerald-300"
      : state === "outdated"
        ? "bg-amber-500/20 text-amber-300"
        : "bg-slate-500/20 text-slate-400";
  return (
    <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${cls}`}>
      {state === "current" ? "Up to date" : state === "outdated" ? outdatedLabel : unknownLabel}
    </span>
  );
}

function Row({ label, value, state, hint, outdatedLabel, unknownLabel, dot }: { dot?: string; label: string; value: string; state: PartState; hint?: React.ReactNode; outdatedLabel?: string; unknownLabel?: string }) {
  return (
    <div className="flex items-start justify-between gap-3 py-2">
      <div className="min-w-0">
        <p className="text-xs text-slate-300">
          {label} <span className="font-mono text-slate-400">{value}</span>
          {dot && <AttentionDot label={dot} className="ml-2" />}
        </p>
        {hint && <p className="mt-0.5 text-[11px] text-slate-500">{hint}</p>}
      </div>
      <Badge state={state} outdatedLabel={outdatedLabel} unknownLabel={unknownLabel} />
    </div>
  );
}

function agentState(v: VersionsInfo, m: VersionsInfo["machines"][number]): PartState {
  if (!v.latest) return "unknown";
  if (!m.agent_version) return m.last_sync_at ? "outdated" : "unknown";
  return compareVersions(m.agent_version, v.latest.version) < 0 ? "outdated" : "current";
}

function updateLine(m: VersionsInfo["machines"][number]): string | null {
  const u = m.update;
  if (!u) return null;
  if (u.status === "pending") return `Asked to update to ${u.target_version}; waiting for the PC (it must be on).`;
  if (u.status === "running") return `Installing ${u.target_version}…`;
  if (u.status === "failed") return `Update to ${u.target_version} failed: ${u.message ?? "no details"}`;
  return null;
}

/** Settings → Machines & versions: what runs where, and what's out of date. */
export function VersionsSection() {
  const info = useVersions();
  const [telegramConnected, setTelegramConnected] = useState(false);
  useEffect(() => {
    telegramAction("status")
      .then((s) => setTelegramConnected(s.connected))
      .catch(() => undefined);
  }, []);
  const [busy, setBusy] = useState<"update" | "preview" | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);

  // While an agent is updating, check again every 20 s.
  const updating = info?.machines.some((m) => m.update && (m.update.status === "pending" || m.update.status === "running"));
  useEffect(() => {
    if (!updating) return;
    const t = setInterval(() => window.dispatchEvent(new Event("versions-updated")), 20_000);
    return () => clearInterval(t);
  }, [updating]);

  if (!info) {
    return (
      <div className="card p-4">
        <h3 className="text-sm font-medium">Versions</h3>
        <p className="mt-2 text-xs text-slate-500">Checking…</p>
      </div>
    );
  }

  const s = summarize(info);
  const latest = info.latest?.version;
  const canUpdate = info.machines.some((m) => m.is_active !== false && m.agent_version && latest && compareVersions(m.agent_version, latest) < 0);

  const run = async (what: "update" | "preview") => {
    setBusy(what);
    setNote(null);
    try {
      if (what === "update") {
        const r = await requestAgentUpdate();
        setNote({ ok: true, text: r.message });
        await loadVersions(true);
        window.dispatchEvent(new Event("versions-updated"));
      } else {
        await sendReleasePreview();
        setNote({ ok: true, text: "Sent. Check Telegram." });
      }
    } catch (e) {
      setNote({ ok: false, text: (e as Error).message.replace(/^API error \d+: /, "").replace(/^\{"error":"(.*)"\}$/, "$1") });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="card p-4">
      <div className="mb-1 flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium">Versions</h3>
        {latest ? (
          <span className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${s.outdated ? "bg-amber-500/20 text-amber-300" : "bg-emerald-500/20 text-emerald-300"}`}>
            {s.outdated ? `${latest} available` : "Everything up to date"}
          </span>
        ) : (
          <span className="text-[11px] text-slate-500">Couldn't check GitHub for the latest release</span>
        )}
      </div>
      {info.latest && (
        <p className="mb-2 text-[11px] text-slate-500">
          Latest release:{" "}
          <a href={info.latest.url} target="_blank" rel="noreferrer" className="text-sky-400 hover:text-sky-300">
            {info.latest.name}
          </a>
          {info.latest.published_at && ` · ${new Date(info.latest.published_at).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" })}`}
        </p>
      )}

      <div className="divide-y divide-white/[0.05]">
        <Row
          label="Dashboard"
          value={info.dashboard}
          state={s.dashboard}
          outdatedLabel={latest ? `${latest} available` : undefined}
          hint={s.dashboard === "outdated" ? "Redeploy: git pull, then npm run build and wrangler pages deploy in dashboard/." : undefined}
        />
        <Row
          label="Database"
          value={info.database ? `schema ${String(info.database.current).padStart(3, "0")}` : "—"}
          state={s.database}
          outdatedLabel="Needs an update"
          hint={s.database === "outdated" ? "See Database below." : undefined}
        />
        {info.machines.map((m) => (
          <Row
            key={m.id}
            label={`Agent · ${m.name}`}
            dot={machineNeeds(m, latest) === "update" ? `Needs an update to ${latest}` : undefined}
            value={m.agent_version ?? (m.last_sync_at ? "older than 0.4.0" : "")}
            unknownLabel={!m.agent_version && !m.last_sync_at ? "Not connected yet" : undefined}
            state={m.is_active === false ? "unknown" : agentState(info, m)}
            outdatedLabel={latest ? `${latest} available` : undefined}
            hint={
              updateLine(m) ??
              (!m.agent_version && m.last_sync_at ? "Update it once by hand: pip install --upgrade cc-telemetry. From then on it can update itself." : undefined)
            }
          />
        ))}
      </div>

      <div className="mt-3 flex flex-wrap gap-2">
        {canUpdate && (
          <button
            onClick={() => run("update")}
            disabled={busy !== null}
            className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-400 disabled:opacity-40"
          >
            {busy === "update" ? "Asking…" : "Update agents now"}
          </button>
        )}
        {/* Only when something is behind: the cron doesn't announce older releases either. */}
        {telegramConnected && info.latest && (s.dashboard === "outdated" || s.agents === "outdated") && (
          <button
            onClick={() => run("preview")}
            disabled={busy !== null}
            className="rounded-lg border border-white/[0.08] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04] disabled:opacity-40"
          >
            {busy === "preview" ? "Sending…" : "Send the release message to Telegram"}
          </button>
        )}
      </div>
      {canUpdate && (
        <p className="mt-2 text-[11px] text-slate-600">
          Each agent installs exactly {latest} of cc-telemetry from PyPI within a minute, if its PC is on, then restarts.
        </p>
      )}
      {note && <p className={`mt-2 text-xs ${note.ok ? "text-emerald-400" : "text-rose-400"}`}>{note.text}</p>}
    </div>
  );
}
