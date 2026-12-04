import { MODEL_BADGE_CLASS, modelFamily, modelLabel } from "../lib/models";

export function ModelBadge({ model }: { model: string | null | undefined }) {
  return (
    <span
      title={model ?? undefined}
      className={`inline-flex items-center whitespace-nowrap rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset ${MODEL_BADGE_CLASS[modelFamily(model)]}`}
    >
      {modelLabel(model)}
    </span>
  );
}
