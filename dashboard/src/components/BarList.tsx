import type { ReactNode } from "react";

export interface BarItem {
  key: string;
  label: ReactNode;
  value: number;
  /** What to write at the end of the row. */
  text: string;
  /** Smaller text after it: a share, a token count. */
  note?: string;
  title?: string;
  color?: string;
}

/** Rows of name, bar and number: a chart you can read without hovering. */
export function BarList({ items, mono, empty = "No usage in this period." }: { items: BarItem[]; mono?: boolean; empty?: string }) {
  const max = Math.max(...items.map((i) => i.value), 0.0001);
  if (items.length === 0) return <p className="text-xs text-slate-500">{empty}</p>;
  return (
    <ul className="space-y-2.5">
      {items.map((i) => (
        <li key={i.key} title={i.title}>
          <div className="flex items-baseline justify-between gap-3 text-xs">
            <span className={`min-w-0 truncate text-slate-300 ${mono ? "font-mono" : ""}`}>{i.label}</span>
            <span className="shrink-0 font-mono tabular-nums text-slate-100">
              {i.text}
              {i.note && <span className="ml-2 inline-block min-w-[2.25rem] text-right text-slate-500">{i.note}</span>}
            </span>
          </div>
          <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-white/[0.05]">
            <div
              className="h-1.5 rounded-full bg-violet-500"
              style={{ width: `${Math.max(1, (i.value / max) * 100)}%`, ...(i.color ? { backgroundColor: i.color } : {}) }}
            />
          </div>
        </li>
      ))}
    </ul>
  );
}
