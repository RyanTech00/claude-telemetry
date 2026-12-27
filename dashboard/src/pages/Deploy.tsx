import { useState, useEffect } from "react";
import { generateAgentConfig, type AgentConfig } from "../lib/api";
import { IconAlert } from "../components/icons";
import { compareVersions, useVersions } from "../hooks/useVersions";
import { FIRST_KEY_AGENT, SetupCommand, type OS } from "../components/MachineKey";

function detectOS(): OS {
  const ua = navigator.userAgent.toLowerCase();
  if (ua.includes("win")) return "windows";
  if (ua.includes("mac")) return "macos";
  return "linux";
}

function suggestMachineName(os: OS): string {
  const now = new Date();
  const day = String(now.getDate()).padStart(2, "0");
  const month = now.toLocaleString("en", { month: "short" }).toLowerCase();
  const prefix = os === "macos" ? "mac" : os;
  return `${prefix}-pc-${day}${month}`;
}

export function Deploy() {
  const [os, setOs] = useState<OS>(detectOS);
  const [machineName, setMachineName] = useState("");
  const [config, setConfig] = useState<AgentConfig | null>(null);
  // The key stays only here, in memory: leaving the page forgets it.
  const [madeName, setMadeName] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const versions = useVersions();
  // The dashboard can be ahead of the last release, whose agent can't run these commands.
  const tooOld = versions?.latest && compareVersions(versions.latest.version, FIRST_KEY_AGENT) < 0 ? versions.latest.version : null;

  // Auto-suggest machine name when OS changes or on mount
  useEffect(() => {
    if (!machineName || (["windows", "linux", "macos"] as const).some((o) => machineName === suggestMachineName(o))) {
      setMachineName(suggestMachineName(os));
    }
  }, [os]); // eslint-disable-line react-hooks/exhaustive-deps

  // Set initial suggestion on mount
  useEffect(() => {
    setMachineName(suggestMachineName(detectOS()));
  }, []);

  const handleGenerate = async () => {
    if (!machineName.trim()) return;
    setLoading(true);
    setError(null);
    try {
      const name = machineName.trim();
      setConfig(await generateAgentConfig(name, os));
      setMadeName(name);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to generate config");
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <div>
        <h2 className="text-xl font-semibold">Add a machine</h2>
        <p className="mt-1 text-xs text-slate-500">
          Name the computer and run one command on it
        </p>
      </div>

      {/* Config form */}
      <div className="card p-5 space-y-4">
        <div>
          <label className="block text-xs font-medium text-slate-400 mb-1">
            Machine Name
          </label>
          <input
            type="text"
            value={machineName}
            onChange={(e) => setMachineName(e.target.value)}
            placeholder="e.g., Desktop-Casa, Laptop-Work, Server-Prod"
            className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-2 text-sm outline-none focus:border-sky-500/50"
          />
        </div>

        <div>
          <label className="block text-xs font-medium text-slate-400 mb-1">
            Operating System
          </label>
          <div className="flex gap-2">
            {(["windows", "linux", "macos"] as const).map((o) => (
              <button
                key={o}
                onClick={() => setOs(o)}
                className={`rounded-lg px-4 py-2 text-xs font-medium transition-colors ${
                  os === o
                    ? "bg-sky-500/20 text-sky-400 border border-sky-500/30"
                    : "border border-white/[0.06] text-slate-400 hover:bg-white/[0.04]"
                }`}
              >
                {o === "macos" ? "macOS" : o.charAt(0).toUpperCase() + o.slice(1)}
              </button>
            ))}
          </div>
        </div>

        <button
          onClick={handleGenerate}
          disabled={loading || !machineName.trim() || !!tooOld}
          className="rounded-lg bg-sky-500 px-4 py-2 text-sm font-medium text-white transition-colors hover:bg-sky-600 disabled:opacity-50"
        >
          {loading ? "Adding..." : config ? "Add another machine" : "Add machine"}
        </button>

        {tooOld && (
          <p role="status" className="flex items-start gap-2 text-xs text-amber-400">
            <IconAlert size={14} className="mt-px shrink-0" />
            <span>
              New machines need agent {FIRST_KEY_AGENT}, which isn't released yet: the latest one is {tooOld} and can't run these commands.
              Come back when {FIRST_KEY_AGENT} is out.
            </span>
          </p>
        )}
        {error && (
          <p className="text-xs text-rose-400">{error}</p>
        )}
      </div>

      {config && (
        <div className="card p-5">
          <SetupCommand key={config.machine_id} os={os} config={config}>
            <h3 className="text-sm font-medium text-white">Run this on {madeName}</h3>
            <p className="mt-0.5 text-xs text-slate-500">
              Paste it in {os === "windows" ? "PowerShell" : "a terminal"}. It installs the agent, sets it up and checks it.
            </p>
          </SetupCommand>
        </div>
      )}
    </div>
  );
}
