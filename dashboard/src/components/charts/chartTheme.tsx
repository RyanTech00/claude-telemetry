// Shared chart styling so every Recharts chart looks the same, in both themes.

export const AXIS_TICK = { fontSize: 10, fill: "#94a3b8" };
export const GRID_STROKE = "rgba(148,163,184,0.12)";

interface TooltipEntry {
  name: string;
  value: number;
  color?: string;
  payload?: { fill?: string; color?: string };
}

/** Tooltip card used by the charts (dark in both themes, like most dashboards). */
export function ChartTooltip({
  active,
  payload,
  label,
  money,
  showTotal,
  format,
}: {
  active?: boolean;
  payload?: TooltipEntry[];
  label?: string;
  money?: boolean;
  showTotal?: boolean;
  format?: (v: number) => string;
}) {
  if (!active || !payload?.length) return null;
  const fmt = format ?? ((v: number) => (money ? `$${v.toFixed(2)}` : v.toLocaleString()));
  const items = payload.filter((p) => Number(p.value) > 0);
  const total = items.reduce((s, p) => s + Number(p.value), 0);
  return (
    <div className="min-w-[160px] rounded-xl border border-white/10 bg-[#0b1220]/95 p-3 text-xs shadow-2xl backdrop-blur">
      {label && <p className="mb-2 font-medium text-[#cbd5e1]">{label}</p>}
      <div className="space-y-1">
        {items.map((p) => (
          <div key={p.name} className="flex items-center gap-2">
            <span
              className="inline-block h-2 w-2 rounded-full"
              style={{ backgroundColor: p.color ?? p.payload?.fill ?? p.payload?.color }}
            />
            <span className="text-[#e2e8f0]">{p.name}</span>
            <span className="ml-auto pl-3 font-mono font-medium text-[#f8fafc]">{fmt(Number(p.value))}</span>
          </div>
        ))}
      </div>
      {showTotal && items.length > 1 && (
        <div className="mt-2 flex border-t border-white/10 pt-2 font-medium text-[#f8fafc]">
          Total <span className="ml-auto font-mono">{fmt(total)}</span>
        </div>
      )}
    </div>
  );
}
