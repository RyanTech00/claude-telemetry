import type { ReactNode } from "react";

/** Title on the left, filters on the right; the filters go below on a phone. */
export function PageHeader({ title, sub, loading, children }: { title: string; sub?: ReactNode; loading?: boolean; children?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div className="min-w-0">
        <h2 className="flex items-center gap-2 text-xl font-semibold text-white">
          {title}
          {loading && (
            <span role="status" aria-label="Loading" className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
          )}
        </h2>
        {sub && <p className="text-xs text-slate-500">{sub}</p>}
      </div>
      {children && <div className="flex flex-wrap items-center gap-2">{children}</div>}
    </div>
  );
}
