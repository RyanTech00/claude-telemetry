import { useMemo } from "react";
import {
  BarChart,
  Bar,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  Legend,
} from "recharts";
import { byFamily, familyCostByDate, type ModelUsageRow } from "../../lib/models";
import { ChartTooltip, AXIS_TICK, GRID_STROKE } from "./chartTheme";

interface DailyCostChartProps {
  rows: ModelUsageRow[];
  title?: string;
  height?: number;
}

/** Daily cost stacked by model family (any family in the data, not just three). */
export function DailyCostChart({ rows, title = "Daily Cost", height = 300 }: DailyCostChartProps) {
  const data = useMemo(() => familyCostByDate(rows), [rows]);
  // Biggest family at the bottom of the stack.
  const families = useMemo(() => byFamily(rows), [rows]);

  return (
    <div className="card p-5">
      <div className="mb-4 flex items-center justify-between">
        <h3 className="card-title">{title}</h3>
        <span className="text-[11px] text-slate-500">by model family</span>
      </div>
      <ResponsiveContainer width="100%" height={height}>
        <BarChart data={data} margin={{ top: 0, right: 0, left: -20, bottom: 0 }}>
          <CartesianGrid strokeDasharray="3 3" stroke={GRID_STROKE} vertical={false} />
          <XAxis
            dataKey="date"
            tick={AXIS_TICK}
            tickFormatter={(v: string) => v.slice(5)}
            axisLine={false}
            tickLine={false}
            minTickGap={12}
          />
          <YAxis tick={AXIS_TICK} tickFormatter={(v: number) => `$${v}`} axisLine={false} tickLine={false} />
          <Tooltip content={<ChartTooltip money showTotal />} cursor={{ fill: "rgba(148,163,184,0.06)" }} />
          <Legend wrapperStyle={{ fontSize: 11, paddingTop: 8 }} iconType="circle" iconSize={8} />
          {families.map((f, i) => (
            <Bar
              key={f.family}
              dataKey={f.family}
              name={f.label}
              stackId="cost"
              fill={f.color}
              radius={i === families.length - 1 ? [3, 3, 0, 0] : [0, 0, 0, 0]}
            />
          ))}
        </BarChart>
      </ResponsiveContainer>
    </div>
  );
}
