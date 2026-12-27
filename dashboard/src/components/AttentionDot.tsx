/** A small amber dot: something here needs you. The label is for the tooltip and screen readers. */
export function AttentionDot({ label, className = "" }: { label: string; className?: string }) {
  return (
    <span title={label} className={`relative inline-flex h-2 w-2 shrink-0 ${className}`}>
      <span className="absolute inset-0 rounded-full bg-amber-400 opacity-60 motion-safe:animate-ping" />
      <span className="relative h-2 w-2 rounded-full bg-amber-400" />
      <span className="sr-only">{label}</span>
    </span>
  );
}
