import { useEffect, useState } from "react";
import { fetchDbStatus } from "../lib/api";

/** Shown on every page while the database is older than this dashboard. */
export function DbUpdateBanner({ onOpen }: { onOpen: () => void }) {
  const [pending, setPending] = useState(0);

  useEffect(() => {
    const check = () =>
      fetchDbStatus()
        .then((s) => setPending(s.pending.length))
        .catch(() => setPending(0)); // never block the dashboard over this
    check();
    window.addEventListener("db-updated", check);
    return () => window.removeEventListener("db-updated", check);
  }, []);

  if (!pending) return null;
  return (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/25 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
      <span>
        Your database needs {pending === 1 ? "an update" : `${pending} updates`} for this version of the dashboard. Some
        features won't work until then.
      </span>
      <button onClick={onOpen} className="rounded-lg bg-amber-500/20 px-3 py-1.5 font-medium text-amber-100 hover:bg-amber-500/30">
        Update in Settings →
      </button>
    </div>
  );
}
