import { formatTokens } from "../../lib/dateUtils";
import { getStatusDisplay, formatDateTime, formatRelative } from "../../lib/machineStatus";

interface MachineCardProps {
  name: string;
  /** Last sync timestamp (falls back to lastActivityDate when missing). */
  lastSync?: string | null;
  lastActivityDate?: string | null;
  syncIntervalMinutes?: number | null;
  cost: number;
  tokens: number;
  topProject: string;
  daysActive: number;
}

export function MachineCard({
  name,
  lastSync,
  lastActivityDate,
  syncIntervalMinutes,
  cost,
  tokens,
  topProject,
  daysActive,
}: MachineCardProps) {
  // Before 0.4.0 the dot was always green, whatever the machine's state.
  const badge = lastSync
    ? getStatusDisplay(lastSync, undefined, syncIntervalMinutes)
    : { color: "bg-slate-600", label: lastActivityDate ? "Unknown" : "Never synced" };
  return (
    <div className="rounded-xl border border-white/[0.06] bg-white/[0.02] p-4">
      <div className="flex items-center justify-between">
        <h3 className="font-medium text-sm">{name}</h3>
        <span className="flex items-center gap-1.5" title={badge.label}>
          <span className={`inline-flex h-2 w-2 rounded-full ${badge.color}`} />
          <span className="text-[10px] text-slate-500">{badge.label}</span>
        </span>
      </div>
      <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
        <div>
          <p className="text-slate-500">Cost</p>
          <p className="font-mono font-medium">${cost.toFixed(2)}</p>
        </div>
        <div>
          <p className="text-slate-500">Tokens</p>
          <p className="font-mono font-medium">{formatTokens(tokens)}</p>
        </div>
        <div>
          <p className="text-slate-500">Top Project</p>
          <p className="font-medium truncate">{topProject || "—"}</p>
        </div>
        <div>
          <p className="text-slate-500">Days Active</p>
          <p className="font-mono font-medium">{daysActive}</p>
        </div>
      </div>
      <p className="mt-3 text-[10px] text-slate-600">
        Last sync:{" "}
        {lastSync
          ? `${formatDateTime(lastSync)} (${formatRelative(lastSync)})`
          : lastActivityDate || "never"}
      </p>
    </div>
  );
}
