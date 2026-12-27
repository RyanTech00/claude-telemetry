import { useEffect, useState, type ReactNode } from "react";
import { fetchMachines, type AgentConfig } from "../lib/api";
import { compareVersions, useVersions, versionsChanged } from "../hooks/useVersions";
import { IconAlert, IconKey } from "./icons";

/** The first agent that sets itself up with the machine's own key. */
const FIRST_KEY_AGENT = "0.6.0";

/** The latest release when its agent is too old for these commands: the dashboard can be ahead of it. */
export function useTooOldRelease(): string | null {
  const latest = useVersions()?.latest?.version;
  return latest && compareVersions(latest, FIRST_KEY_AGENT) < 0 ? latest : null;
}

export function NotReleasedYet({ latest }: { latest: string }) {
  return (
    <p role="status" className="flex items-start gap-2 text-xs text-amber-400">
      <IconAlert size={14} className="mt-px shrink-0" />
      <span>
        New machines need agent {FIRST_KEY_AGENT}, which isn't released yet: the latest one is {latest} and can't run these commands. Come
        back when {FIRST_KEY_AGENT} is out.
      </span>
    </p>
  );
}

export type OS = "windows" | "linux" | "macos";
export type Method = "script" | "cargo" | "pip";

const RELEASE = "https://github.com/RyanTech00/claude-telemetry/releases/latest/download";

const METHODS: Array<{ id: Method; label: string; note: string }> = [
  { id: "script", label: "Install script", note: "Nothing else to install, and no administrator rights." },
  { id: "cargo", label: "Cargo", note: "Needs Rust and builds the agent, which takes a few minutes." },
  { id: "pip", label: "pip", note: "Needs Python 3.8 or newer for pip only: the agent runs without it." },
];

/**
 * One command that installs the agent, sets it up and checks it. All it needs is
 * in the setup code (agent-rs/src/setup.rs reads it), which goes in an environment
 * variable: on the command line other programs on the machine could see the key.
 */
export function deployCommand(os: OS, method: Method, config: AgentConfig): string {
  const code = `${config.api_key}:${config.machine_id}@${config.dashboard_url}`;
  if (os === "windows") {
    const env = `$env:CC_TELEMETRY_SETUP='${code}'`;
    return method === "script"
      ? `${env}; irm ${RELEASE}/install.ps1 | iex`
      : `${method} install cc-telemetry; ${env}; cc-telemetry setup; Remove-Item Env:CC_TELEMETRY_SETUP`;
  }
  return method === "script"
    ? `curl -fsSL ${RELEASE}/install.sh | CC_TELEMETRY_SETUP='${code}' sh`
    : `${method} install cc-telemetry && CC_TELEMETRY_SETUP='${code}' cc-telemetry setup`;
}

function CopyButton({ text }: { text: string }) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setState("copied");
    } catch {
      setState("failed");
    }
    setTimeout(() => setState("idle"), 2500);
  };
  return (
    <button onClick={copy} className="shrink-0 rounded-lg bg-sky-500 px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-sky-600">
      {state === "copied" ? "Copied!" : state === "failed" ? "Couldn't copy" : "Copy command"}
    </button>
  );
}

/** Watches for the machine's first sync, so nobody has to wonder whether it worked. */
function useConnected(id: string): boolean {
  const [connected, setConnected] = useState(false);
  useEffect(() => {
    setConnected(false);
    const started = Date.now();
    const timer = setInterval(async () => {
      if (document.visibilityState !== "visible") return;
      const rows = (await fetchMachines(false).catch(() => [])) as Array<{ id: string; last_sync_at: string | null }>;
      const seen = rows.find((m) => m.id === id)?.last_sync_at;
      // A machine that gets a new key has synced before: only a sync from now on counts.
      if (seen && Date.parse(seen) > started - 5000) {
        setConnected(true);
        versionsChanged(); // its dot goes away
        clearInterval(timer);
      } else if (Date.now() - started > 30 * 60_000) clearInterval(timer);
    }, 5000);
    return () => clearInterval(timer);
  }, [id]);
  return connected;
}

/** The one command to run on the machine, and whether it has connected. */
export function SetupCommand({ os, config, children }: { os: OS; config: AgentConfig; children: ReactNode }) {
  const [method, setMethod] = useState<Method>("script");
  const connected = useConnected(config.machine_id);
  const chosen = METHODS.find((m) => m.id === method)!;
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">{children}</div>
        <CopyButton text={deployCommand(os, method, config)} />
      </div>
      {/* The key is hidden here, but it is in what gets copied. */}
      <pre className="select-none whitespace-pre-wrap break-all rounded-lg bg-slate-900 p-3 font-mono text-xs leading-relaxed text-slate-300">
        {deployCommand(os, method, { ...config, api_key: `${config.api_key.slice(0, 5)}${"\u2022".repeat(8)}` })}
      </pre>
      <p role="status" className={`flex items-center gap-2 text-xs ${connected ? "text-emerald-400" : "text-slate-400"}`}>
        {connected ? (
          <span className="h-2 w-2 rounded-full bg-emerald-400" />
        ) : (
          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
        )}
        {connected ? "Connected: its data is already here." : "Waiting for this computer. It shows up here when the command ends."}
      </p>
      <p className="flex items-start gap-2 text-[11px] text-slate-500">
        <IconKey size={14} className="mt-px shrink-0" />
        <span>
          The command has this machine's own key, which only opens its own data. It is gone when you leave this page: for another one, go to
          Settings {"\u2192"} Machines & versions.
        </span>
      </p>
      <details className="text-xs text-slate-400">
        <summary className="cursor-pointer text-[11px] text-slate-500 hover:text-slate-300">Install with Cargo or pip instead</summary>
        <div role="radiogroup" aria-label="How to install" className="mt-2 flex gap-1">
          {METHODS.map((m) => (
            <button
              key={m.id}
              role="radio"
              aria-checked={method === m.id}
              onClick={() => setMethod(m.id)}
              className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors ${
                method === m.id ? "bg-sky-500/20 text-sky-400" : "text-slate-400 hover:bg-white/[0.04] hover:text-slate-200"
              }`}
            >
              {m.label}
            </button>
          ))}
        </div>
        <p className="mt-2 text-[11px] text-slate-500">{chosen.note}</p>
      </details>
    </div>
  );
}
