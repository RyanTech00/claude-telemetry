// Model naming, colours and aggregation — data-driven, so new Claude families
// (Fable, ...) and versions show up without code changes.

/** A family is the model's name without "claude-" and the version: opus, sonnet, fable... */
export type ModelFamily = string;

const KNOWN_COLORS: Record<string, string> = {
  opus: "#f43f5e",
  sonnet: "#38bdf8",
  haiku: "#34d399",
  fable: "#a78bfa",
};
// For families we do not know yet: stable colour from the name.
const EXTRA_COLORS = ["#fbbf24", "#f472b6", "#22d3ee", "#a3e635", "#fb923c", "#818cf8"];

export function modelFamily(model: string | null | undefined): ModelFamily {
  const parts = (model ?? "").toLowerCase().replace(/^claude-/, "").split(/[-_.\s]/);
  const name = parts.find((p) => /^[a-z]+$/.test(p) && p !== "claude");
  return name ?? "other";
}

export function familyLabel(family: ModelFamily): string {
  return family === "other" ? "Other" : family[0].toUpperCase() + family.slice(1);
}

export function familyColor(family: ModelFamily): string {
  if (KNOWN_COLORS[family]) return KNOWN_COLORS[family];
  let h = 0;
  for (const c of family) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return EXTRA_COLORS[h % EXTRA_COLORS.length];
}

/**
 * Human label for a model id, for both naming schemes:
 *   claude-opus-5-5            -> "Opus 5.5"
 *   claude-fable-5-1           -> "Fable 5.1"
 *   claude-sonnet-4-20250514   -> "Sonnet 4"
 *   claude-3-5-haiku-20241022  -> "Haiku 3.5"
 */
export function modelLabel(model: string | null | undefined): string {
  if (!model) return "?";
  const family = modelFamily(model);
  const version = model
    .toLowerCase()
    .split(/[-_]/)
    .filter((p) => /^\d{1,2}$/.test(p)) // skip 8-digit date suffixes
    .join(".");
  if (family === "other") return model.replace(/^claude-/, "");
  return version ? `${familyLabel(family)} ${version}` : familyLabel(family);
}

/** Sort key so versions read newest first within a family (5.5 > 5 > 4.8). */
function versionKey(model: string): number[] {
  return model
    .toLowerCase()
    .split(/[-_]/)
    .filter((p) => /^\d{1,2}$/.test(p))
    .map(Number);
}

export interface ModelUsageRow {
  date: string;
  model: string;
  total_cost: number;
  total_tokens: number;
}

export interface Aggregate {
  key: string;
  label: string;
  family: ModelFamily;
  color: string;
  cost: number;
  tokens: number;
  share: number; // of total cost, 0..1
}

function finish(map: Map<string, Omit<Aggregate, "share">>): Aggregate[] {
  const total = [...map.values()].reduce((s, a) => s + a.cost, 0);
  return [...map.values()]
    .map((a) => ({ ...a, share: total > 0 ? a.cost / total : 0 }))
    .sort((a, b) => b.cost - a.cost);
}

export function byFamily(rows: ModelUsageRow[]): Aggregate[] {
  const map = new Map<string, Omit<Aggregate, "share">>();
  for (const r of rows) {
    const f = modelFamily(r.model);
    const a = map.get(f) ?? { key: f, label: familyLabel(f), family: f, color: familyColor(f), cost: 0, tokens: 0 };
    a.cost += Number(r.total_cost) || 0;
    a.tokens += Number(r.total_tokens) || 0;
    map.set(f, a);
  }
  return finish(map);
}

export function byModel(rows: ModelUsageRow[]): Aggregate[] {
  const map = new Map<string, Omit<Aggregate, "share">>();
  for (const r of rows) {
    const f = modelFamily(r.model);
    const a = map.get(r.model) ?? {
      key: r.model,
      label: modelLabel(r.model),
      family: f,
      color: familyColor(f),
      cost: 0,
      tokens: 0,
    };
    a.cost += Number(r.total_cost) || 0;
    a.tokens += Number(r.total_tokens) || 0;
    map.set(r.model, a);
  }
  return finish(map);
}

/** Models grouped by family (biggest family first), newest version first inside. */
export function modelsByFamily(rows: ModelUsageRow[]): Array<{ family: Aggregate; models: Aggregate[] }> {
  const models = byModel(rows);
  return byFamily(rows).map((family) => ({
    family,
    models: models
      .filter((m) => m.family === family.family)
      .sort((a, b) => {
        const va = versionKey(a.key), vb = versionKey(b.key);
        for (let i = 0; i < Math.max(va.length, vb.length); i++) {
          const d = (vb[i] ?? -1) - (va[i] ?? -1);
          if (d) return d;
        }
        return b.cost - a.cost;
      }),
  }));
}

/** One row per date with a cost column per family: { date, opus: 1.2, fable: 0.4, ... }. */
export function familyCostByDate(rows: ModelUsageRow[]): Array<Record<string, number | string>> {
  const byDate = new Map<string, Record<string, number | string>>();
  for (const r of rows) {
    const f = modelFamily(r.model);
    const row = byDate.get(r.date) ?? { date: r.date };
    row[f] = ((row[f] as number) ?? 0) + (Number(r.total_cost) || 0);
    byDate.set(r.date, row);
  }
  return [...byDate.values()].sort((a, b) => String(a.date).localeCompare(String(b.date)));
}

/** Same as familyCostByDate, summed per week: { week: "2026-W14", startDate, opus: 3.1, ... }. */
export function familyCostByWeek(
  rows: ModelUsageRow[],
  weekStart: (date: string) => string,
  weekLabel: (start: string) => string,
): Array<Record<string, number | string>> {
  const byWeek = new Map<string, Record<string, number | string>>();
  for (const r of rows) {
    const start = weekStart(r.date);
    const f = modelFamily(r.model);
    const row = byWeek.get(start) ?? { week: weekLabel(start), startDate: start };
    row[f] = ((row[f] as number) ?? 0) + (Number(r.total_cost) || 0);
    byWeek.set(start, row);
  }
  return [...byWeek.values()].sort((a, b) => String(a.startDate).localeCompare(String(b.startDate)));
}

/**
 * Fallback for databases without migration 007 (no get_model_usage): rebuild
 * rows from get_usage_summary's fixed opus/sonnet/haiku columns.
 */
export function rowsFromSummary(
  summary: Array<{ date: string; opus_cost: number; sonnet_cost: number; haiku_cost: number; total_cost: number }>,
): ModelUsageRow[] {
  const out: ModelUsageRow[] = [];
  for (const s of summary) {
    const known = (s.opus_cost || 0) + (s.sonnet_cost || 0) + (s.haiku_cost || 0);
    out.push({ date: s.date, model: "claude-opus", total_cost: s.opus_cost || 0, total_tokens: 0 });
    out.push({ date: s.date, model: "claude-sonnet", total_cost: s.sonnet_cost || 0, total_tokens: 0 });
    out.push({ date: s.date, model: "claude-haiku", total_cost: s.haiku_cost || 0, total_tokens: 0 });
    const rest = (s.total_cost || 0) - known;
    if (rest > 0.0001) out.push({ date: s.date, model: "other", total_cost: rest, total_tokens: 0 });
  }
  return out;
}

export function badgeStyle(model: string | null | undefined): { backgroundColor: string; color: string; boxShadow: string } {
  const c = familyColor(modelFamily(model));
  return {
    backgroundColor: `${c}22`,
    color: c,
    boxShadow: `inset 0 0 0 1px ${c}40`,
  };
}
