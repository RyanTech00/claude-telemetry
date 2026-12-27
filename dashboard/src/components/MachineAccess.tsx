import { useState } from "react";
import { AttentionDot } from "./AttentionDot";
import { useAuth } from "../contexts/AuthContext";
import { connectMachine, newMachineKey, setMachineReadAll, type AgentConfig } from "../lib/api";
import { NotReleasedYet, SetupCommand, useTooOldRelease, type OS } from "./MachineKey";

interface Machine {
  id: string;
  name: string;
  os: string | null;
  own_key_at?: string | null;
  read_all?: boolean;
  last_sync_at?: string | null;
}

function osOf(os: string | null): OS {
  const s = (os ?? "").toLowerCase();
  return s.includes("win") && !s.includes("darwin") ? "windows" : s.includes("mac") || s.includes("darwin") ? "macos" : "linux";
}

/** Settings → Machines & versions: which key each machine uses, and what it may read. */
export function MachineAccess({ machines, onChange }: { machines: Machine[]; onChange: () => void }) {
  const owner = useAuth().user?.isOwner === true;
  const [busy, setBusy] = useState<string | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The machine whose Connect was pressed before there is an agent for it.
  const [tooSoon, setTooSoon] = useState<string | null>(null);
  const tooOld = useTooOldRelease();
  const [made, setMade] = useState<{ config: AgentConfig; name: string; os: OS } | null>(null);

  // Before migration 011 there is nothing to show or change here.
  if (!machines.some((m) => m.read_all !== undefined)) return null;
  const full = machines.filter((m) => !m.own_key_at && m.last_sync_at);

  const run = async (id: string, what: () => Promise<void>) => {
    setBusy(id);
    setError(null);
    try {
      await what();
      onChange();
    } catch (e) {
      setError(e instanceof Error ? e.message : "That didn't work. Try again.");
    } finally {
      setBusy(null);
    }
  };

  const isNew = (m: Machine) => !m.last_sync_at && !m.own_key_at;
  const connect = (m: Machine) => {
    if (tooOld) return setTooSoon(m.id);
    setTooSoon(null);
    void run(m.id, async () => {
      const r = await (owner ? newMachineKey : connectMachine)(m.id);
      setMade({ config: r, name: m.name, os: osOf(m.os) });
    });
  };

  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">Access</h3>
      <p className="mb-3 mt-0.5 text-xs text-slate-500">
        Each machine sends its data with its own key, which only opens its own data.{" "}
        {owner
          ? "If you lose a computer, give it a new key here: the old one stops working at once."
          : "Only the owner of this dashboard can change this."}
      </p>

      <ul className="divide-y divide-white/[0.04]">
        {machines.map((m) => (
          <li key={m.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 py-2.5 text-xs">
            <span className="flex min-w-[8rem] flex-1 items-center gap-2 font-medium text-slate-200">
              {m.name}
              {isNew(m) && <AttentionDot label="Not connected yet" />}
            </span>
            <span
              className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                m.own_key_at ? "bg-emerald-500/20 text-emerald-300" : "bg-amber-500/20 text-amber-300"
              }`}
            >
              {m.own_key_at ? "Own key" : m.last_sync_at ? "Not on its own key yet" : "Not connected yet"}
            </span>
            {!owner ? (
              <span className="text-slate-500">{m.read_all ? "Can read all machines" : "Reads only its own data"}</span>
            ) : (
            <>
            <label className="flex cursor-pointer items-center gap-2 text-slate-400">
              <input
                type="checkbox"
                checked={!!m.read_all}
                disabled={busy === m.id}
                onChange={(e) => run(m.id, async () => void (await setMachineReadAll(m.id, e.target.checked)))}
                className="rounded border-white/[0.1] bg-white/[0.05]"
              />
              Can read all machines
            </label>
            {!isNew(m) && (asking === m.id ? (
              <span className="flex items-center gap-2">
                <span className="text-slate-400">It stops syncing until you set it up again.</span>
                <button
                  disabled={busy === m.id}
                  onClick={() =>
                    run(m.id, async () => {
                      const r = await newMachineKey(m.id);
                      setAsking(null);
                      setMade({ config: r, name: m.name, os: osOf(m.os) });
                    })
                  }
                  className="rounded bg-rose-500/20 px-2 py-1 font-medium text-rose-300 hover:bg-rose-500/30 disabled:opacity-50"
                >
                  Replace key
                </button>
                <button onClick={() => setAsking(null)} className="px-1 py-1 text-slate-400 hover:text-slate-200">Cancel</button>
              </span>
            ) : (
              <button onClick={() => setAsking(m.id)} className="rounded px-2 py-1 font-medium text-sky-400 hover:bg-sky-500/10">
                New key
              </button>
            ))}
            </>
            )}
            {isNew(m) && made?.config.machine_id !== m.id && (
              <button
                onClick={() => connect(m)}
                disabled={busy === m.id}
                className="rounded-lg bg-sky-500 px-3 py-1.5 font-medium text-white hover:bg-sky-600 disabled:opacity-50"
              >
                {busy === m.id ? "Preparing..." : "Connect"}
              </button>
            )}
            {tooSoon === m.id && tooOld && (
              <div className="w-full">
                <NotReleasedYet latest={tooOld} />
              </div>
            )}
            {made?.config.machine_id === m.id && (
              <div className="w-full rounded-lg border border-white/[0.06] p-3">
                <SetupCommand key={made.config.api_key} os={made.os} config={made.config}>
                  <p className="text-xs text-slate-300">
                    Run this on <span className="font-medium text-white">{made.name}</span>, in {made.os === "windows" ? "PowerShell" : "a terminal"}:
                  </p>
                </SetupCommand>
              </div>
            )}
          </li>
        ))}
      </ul>

      {error && <p className="mt-2 text-xs text-rose-400">{error}</p>}

      <p className="mt-3 text-[11px] text-slate-500">
        "Can read all machines" is for the answers inside Claude Code (MCP): without it, a machine only sees its own usage.
        {full.length > 0 &&
          " Machines not on their own key yet still hold the project's full key. They change by themselves after updating to 0.6. Once all have, replace the service key in Supabase, so the old copies stop working."}
      </p>

    </div>
  );
}
