// Reasoning effort levels, lowest first, and their colours.

export const EFFORT_ORDER = ["low", "medium", "high", "xhigh", "max", "unknown"];
const EFFORT_COLORS: Record<string, string> = {
  low: "#34d399",
  medium: "#38bdf8",
  high: "#fbbf24",
  xhigh: "#fb923c",
  max: "#f43f5e",
  unknown: "#64748b",
};

export const effortRank = (e: string) => {
  const i = EFFORT_ORDER.indexOf(e);
  return i === -1 ? EFFORT_ORDER.length : i;
};
export const effortColor = (e: string) => EFFORT_COLORS[e] ?? "#a78bfa";
export const isHighEffort = (e: string) => e === "high" || e === "xhigh" || e === "max";
