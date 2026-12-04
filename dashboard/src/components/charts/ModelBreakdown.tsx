import { useMemo } from "react";
import { PieChart, Pie, Cell, Tooltip, ResponsiveContainer } from "recharts";
import { byFamily, type ModelUsageRow } from "../../lib/models";
import { ChartTooltip } from "./chartTheme";

/** Cost split by model family — every family present in the data. */
export function ModelBreakdown({ rows }: { rows: ModelUsageRow[] }) {
  const families = useMemo(() => byFamily(rows).filter((f) => f.cost > 0), [rows]);
  const total = families.reduce((s, f) => s + f.cost, 0);

  return (
    <div className="card flex flex-col p-5">
      <h3 className="card-title mb-2">Model Distribution</h3>
      <div className="relative">
        <ResponsiveContainer width="100%" height={200}>
          <PieChart>
            <Pie
              data={families}
              cx="50%"
              cy="50%"
              innerRadius={62}
              outerRadius={86}
              paddingAngle={2}
              dataKey="cost"
              nameKey="label"
              stroke="none"
            >
              {families.map((f) => (
                <Cell key={f.family} fill={f.color} />
              ))}
            </Pie>
            <Tooltip content={<ChartTooltip money />} />
          </PieChart>
        </ResponsiveContainer>
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
          <span className="font-mono text-lg font-semibold text-white">${total.toFixed(0)}</span>
          <span className="text-[10px] uppercase tracking-wider text-slate-500">total</span>
        </div>
      </div>
      <ul className="mt-3 space-y-2">
        {families.map((f) => (
          <li key={f.family} className="flex items-center gap-2 text-xs">
            <span className="h-2 w-2 rounded-full" style={{ backgroundColor: f.color }} />
            <span className="text-slate-300">{f.label}</span>
            <span className="ml-auto font-mono text-slate-400">${f.cost.toFixed(2)}</span>
            <span className="w-10 text-right font-mono text-slate-500">{(f.share * 100).toFixed(0)}%</span>
          </li>
        ))}
        {families.length === 0 && <li className="text-xs text-slate-500">No usage in this period.</li>}
      </ul>
    </div>
  );
}
