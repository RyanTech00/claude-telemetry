export type ModelFamily = "opus" | "sonnet" | "haiku" | "other";

export function modelFamily(model: string | null | undefined): ModelFamily {
  const m = (model ?? "").toLowerCase();
  if (m.includes("opus")) return "opus";
  if (m.includes("sonnet")) return "sonnet";
  if (m.includes("haiku")) return "haiku";
  return "other";
}

/**
 * Human label for a model id, for both naming schemes:
 *   claude-opus-5-5            -> "Opus 5.5"
 *   claude-sonnet-4-20250514   -> "Sonnet 4"
 *   claude-3-5-haiku-20241022  -> "Haiku 3.5"
 * The old `model.split("-").pop()` showed "5" or a date instead.
 */
export function modelLabel(model: string | null | undefined): string {
  if (!model) return "?";
  const family = modelFamily(model);
  const version = model
    .toLowerCase()
    .split("-")
    .filter((p) => /^\d{1,2}$/.test(p)) // skip 8-digit date suffixes
    .join(".");
  if (family === "other") return model.replace(/^claude-/, "");
  const name = family[0].toUpperCase() + family.slice(1);
  return version ? `${name} ${version}` : name;
}

export const MODEL_BADGE_CLASS: Record<ModelFamily, string> = {
  opus: "bg-rose-500/15 text-rose-300 ring-rose-500/25",
  sonnet: "bg-sky-500/15 text-sky-300 ring-sky-500/25",
  haiku: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/25",
  other: "bg-slate-500/15 text-slate-300 ring-slate-500/25",
};
