import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { AgentConfig } from "../lib/api";
import { IconKey } from "./icons";

export type OS = "windows" | "linux" | "macos";

/**
 * The setup command for one machine. The key goes in an environment variable,
 * not on the command line, where other programs on the machine could see it.
 */
export function setupCommand(os: OS, config: Pick<AgentConfig, "machine_id" | "dashboard_url">, name: string): string {
  // The name ends up inside quotes in a shell.
  const safe = name.replace(/["`$\\]/g, "");
  return os === "windows"
    ? [
        `$env:CC_TELEMETRY_MACHINE_KEY = "PASTE_THE_KEY_HERE"`,
        `cc-telemetry setup --non-interactive --name "${safe}" --dashboard "${config.dashboard_url}" --machine-id "${config.machine_id}"`,
        `Remove-Item Env:CC_TELEMETRY_MACHINE_KEY`,
      ].join("\n")
    : [
        `CC_TELEMETRY_MACHINE_KEY="PASTE_THE_KEY_HERE" cc-telemetry setup --non-interactive \\`,
        `  --name "${safe}" \\`,
        `  --dashboard "${config.dashboard_url}" \\`,
        `  --machine-id "${config.machine_id}"`,
      ].join("\n");
}

export function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      onClick={() => {
        navigator.clipboard.writeText(text);
        setCopied(true);
        setTimeout(() => setCopied(false), 2000);
      }}
      className="rounded-md border border-white/[0.06] bg-white/[0.04] px-2 py-1 text-[10px] font-medium text-slate-400 transition-colors hover:bg-white/[0.08] hover:text-white"
    >
      {copied ? "Copied!" : "Copy"}
    </button>
  );
}

export function OneTimeKeyModal({
  machineKey,
  onClose,
}: {
  machineKey: string;
  onClose: () => void;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  }, [onClose]);

  const handleCopy = () => {
    navigator.clipboard.writeText(machineKey);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  // On the body: an animated parent would keep it inside the page area.
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center">
      <div className="absolute inset-0 bg-black/70" />
      <div className="relative z-10 w-full max-w-lg rounded-xl border border-amber-500/20 bg-slate-900 p-6 shadow-2xl">
        <div className="flex items-center gap-2 mb-3">
          <IconKey size={18} className="text-amber-400" />
          <h3 className="text-sm font-semibold text-amber-400">
            This machine's key
          </h3>
        </div>

        <p className="text-xs text-slate-400 mb-4">
          This key will only be shown <span className="font-semibold text-white">once</span>.
          Copy it now and paste it in the setup command. It only opens this machine's data, not the whole database.
        </p>

        <div className="relative rounded-lg bg-slate-950 border border-white/[0.06] p-4">
          <code className="block break-all font-mono text-xs text-amber-300 select-all">
            {machineKey}
          </code>
          <button
            onClick={handleCopy}
            className="absolute top-2 right-2 rounded-md bg-amber-500/20 px-3 py-1.5 text-xs font-medium text-amber-300 transition-colors hover:bg-amber-500/30"
          >
            {copied ? "Copied!" : "Copy Key"}
          </button>
        </div>

        <div className="mt-4 rounded-lg border border-rose-500/20 bg-rose-500/5 p-3">
          <p className="text-[11px] text-rose-400">
            After closing this dialog, the key cannot be shown again. If you lose it, make a new one in Settings {"\u2192"} Machines & versions.
          </p>
        </div>

        <div className="mt-5 flex justify-end">
          <button
            onClick={onClose}
            className="rounded-lg bg-white/[0.06] px-4 py-2 text-xs font-medium text-slate-300 transition-colors hover:bg-white/[0.1]"
          >
            I've copied the key — close
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}
