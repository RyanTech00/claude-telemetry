import { badgeStyle, modelLabel } from "../lib/models";

export function ModelBadge({ model }: { model: string | null | undefined }) {
  return (
    <span
      title={model ?? undefined}
      style={badgeStyle(model)}
      className="inline-flex items-center whitespace-nowrap rounded-md px-1.5 py-0.5 text-[10px] font-medium"
    >
      {modelLabel(model)}
    </span>
  );
}
