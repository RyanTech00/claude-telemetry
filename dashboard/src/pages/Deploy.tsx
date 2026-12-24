import { useState, useEffect } from "react";
import { generateAgentConfig, type AgentConfig } from "../lib/api";
import { IconAlert } from "../components/icons";
import { CopyButton, OneTimeKeyModal, setupCommand, type OS } from "../components/MachineKey";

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

type Method = "script" | "cargo" | "pip";

const RELEASE = "https://github.com/RyanTech00/claude-telemetry/releases/latest/download";

const METHODS: Array<{ id: Method; label: string }> = [
  { id: "script", label: "Install script" },
  { id: "cargo", label: "Cargo" },
  { id: "pip", label: "pip" },
];

/** The same native program three ways; the setup that follows is the same. */
function installStep(method: Method, os: OS): { code: string; note: string } {
  switch (method) {
    case "cargo":
      return {
        code: "cargo install cc-telemetry",
        note: "Needs Rust and builds the agent, which takes a few minutes. With cargo-binstall, use cargo binstall cc-telemetry to download it ready-made.",
      };
    case "pip":
      return {
        code: "pip install cc-telemetry",
        note: "Needs Python 3.8 or newer for pip only: the agent runs without it.",
      };
    default:
      return os === "windows"
        ? { code: `irm ${RELEASE}/install.ps1 | iex`, note: "Run it in PowerShell. Nothing else to install, no administrator rights." }
        : {
            code: `curl -fsSL ${RELEASE}/install.sh | sh`,
            note: "Nothing else to install, no root. Open a new terminal before the next step.",
          };
  }
}

interface CommandStep {
  step: string;
  label: string;
  code: string;
  warning?: string;
  /** Plain advice, not something to watch out for. */
  note?: string;
}

function getCommands(
  os: OS,
  method: Method,
  config: AgentConfig,
  machineName: string,
): CommandStep[] {
  const install = installStep(method, os);

  const setupCmd = setupCommand(os, config, machineName);

  return [
    {
      step: "1",
      label: "Install",
      code: install.code,
      note: install.note,
    },
    {
      step: "2",
      label: "Run setup wizard",
      code: setupCmd,
      warning:
        "Paste the machine's key from the previous step. The wizard configures hooks, MCP server, statusline, and daemon automatically.",
    },
    {
      step: "3",
      label: "Verify",
      code: "cc-telemetry doctor",
      warning: os === "windows"
        ? "A failed check says how to fix it. No administrator rights are needed."
        : undefined,
    },
  ];
}

export function Deploy() {
  const [os, setOs] = useState<OS>(detectOS);
  const [method, setMethod] = useState<Method>("script");
  const [machineName, setMachineName] = useState("");
  const [config, setConfig] = useState<AgentConfig | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showKeyModal, setShowKeyModal] = useState(false);
  const [oneTimeKey, setOneTimeKey] = useState<string | null>(null);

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
      const cfg = await generateAgentConfig(machineName.trim(), os);
      setConfig(cfg);
      // Show the machine's key once
      setOneTimeKey(cfg.api_key);
      setShowKeyModal(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to generate config");
    } finally {
      setLoading(false);
    }
  };

  const handleCloseKeyModal = () => {
    setShowKeyModal(false);
    // Clear the key from memory — never shown again
    setOneTimeKey(null);
  };

  const commands = config ? getCommands(os, method, config, machineName) : [];

  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <div>
        <h2 className="text-xl font-semibold">Deploy New Agent</h2>
        <p className="mt-1 text-xs text-slate-500">
          Install a tracking agent on a new machine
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
          disabled={loading || !machineName.trim()}
          className="rounded-lg bg-sky-500 px-4 py-2 text-sm font-medium text-white transition-colors hover:bg-sky-600 disabled:opacity-50"
        >
          {loading ? "Generating..." : "Generate Commands"}
        </button>

        {error && (
          <p className="text-xs text-rose-400">{error}</p>
        )}
      </div>

      {/* Generated commands */}
      {config && (
        <div className="space-y-4">
          <div className="rounded-lg border border-emerald-500/20 bg-emerald-500/5 p-3">
            <p className="text-xs text-emerald-400">
              Machine registered! ID:{" "}
              <span className="font-mono">{config.machine_id.slice(0, 8)}...</span>
            </p>
          </div>

          {commands.map((cmd) => (
            <div
              key={cmd.step}
              className="card p-4"
            >
              <div className="mb-2 flex items-center justify-between">
                <h3 className="text-sm font-medium">
                  <span className="text-sky-400">Step {cmd.step}</span> — {cmd.label}
                </h3>
                <CopyButton text={cmd.code} />
              </div>
              {cmd.step === "1" && (
                <div role="radiogroup" aria-label="How to install" className="mb-2 flex gap-1">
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
              )}
              <pre className="overflow-x-auto rounded-lg bg-slate-900 p-3 font-mono text-xs text-slate-300">
                {cmd.code}
              </pre>
              {cmd.note && <p className="mt-2 text-xs text-slate-400">{cmd.note}</p>}
              {cmd.warning && (
                <p className="mt-2 flex items-start gap-2 text-xs text-amber-400">
                  <IconAlert size={14} className="mt-px shrink-0" />
                  <span>{cmd.warning}</span>
                </p>
              )}
            </div>
          ))}
        </div>
      )}

      {/* One-time key modal */}
      {showKeyModal && oneTimeKey && (
        <OneTimeKeyModal
          machineKey={oneTimeKey}
          onClose={handleCloseKeyModal}
        />
      )}
    </div>
  );
}
