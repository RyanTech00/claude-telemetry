import { useCallback, useEffect, useState } from "react";
import { IconCheck } from "./icons";
import { applyDbMigrations, fetchDbStatus, type DbStatus, type DbUpdateResult } from "../lib/api";

const TOKENS_URL = "https://supabase.com/dashboard/account/tokens";
const pad = (v: number) => String(v).padStart(3, "0");

/** Settings → Data: see which schema updates this database needs, and apply them. */
export function DatabaseSection() {
  const [status, setStatus] = useState<DbStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<DbUpdateResult | null>(null);

  const load = useCallback(() => {
    fetchDbStatus()
      .then((s) => {
        setStatus(s);
        setLoadError(null);
      })
      .catch((e) => setLoadError((e as Error).message));
  }, []);
  useEffect(load, [load]);

  const looksLikeToken = /^sbp_[A-Za-z0-9_]{20,}$/.test(token.trim());

  const update = async () => {
    setBusy(true);
    setError(null);
    setResult(null);
    const t = token.trim();
    setToken(""); // used once, never kept
    try {
      const r = await applyDbMigrations(t);
      setResult(r);
      load();
      window.dispatchEvent(new Event("db-updated"));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const pending = status?.pending ?? [];

  return (
    <div className="card p-4">
      <div className="mb-1 flex items-baseline justify-between gap-3">
        <h3 className="text-sm font-medium">Database</h3>
        {status && (
          <span
            className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
              pending.length ? "bg-amber-500/20 text-amber-300" : "bg-emerald-500/20 text-emerald-300"
            }`}
          >
            {pending.length ? `${pending.length} update${pending.length > 1 ? "s" : ""} needed` : "Up to date"}
          </span>
        )}
      </div>
      <p className="mb-4 text-[11px] text-slate-500">
        New versions of the dashboard sometimes need new tables or columns. Apply them here instead of the Supabase SQL Editor.
      </p>

      {loadError && <p className="text-xs text-rose-400">Couldn't check the database: {loadError}</p>}

      {status && (
        <p className="mb-3 text-xs text-slate-400">
          Schema <span className="font-mono text-slate-200">{pad(status.current)}</span> of{" "}
          <span className="font-mono text-slate-200">{pad(status.latest)}</span>
        </p>
      )}

      {pending.length > 0 && (
        <ul className="mb-4 space-y-1">
          {pending.map((m) => (
            <li key={m.version} className="flex items-center gap-2 text-xs">
              <span className="font-mono text-slate-500">{pad(m.version)}</span>
              <span className="text-slate-300">{m.title}</span>
            </li>
          ))}
        </ul>
      )}

      {pending.length > 0 && status && !status.project_ref && (
        <p className="rounded-lg border border-amber-500/20 bg-amber-500/5 p-3 text-xs text-amber-300">
          This dashboard isn't using a hosted Supabase project, so it can't update the database itself. Run these files from{" "}
          <code className="font-mono">supabase/migrations</code> in your database, in order:{" "}
          {pending.map((m) => `${m.name}.sql`).join(", ")}.
        </p>
      )}

      {pending.length > 0 && status?.project_ref && (
        <div className="space-y-3 rounded-xl border border-white/[0.06] p-3">
          <ol className="list-decimal space-y-1.5 pl-4 text-xs text-slate-400">
            <li>
              Create an access token on{" "}
              <a href={TOKENS_URL} target="_blank" rel="noreferrer" className="text-sky-400 hover:text-sky-300">
                supabase.com/dashboard/account/tokens
              </a>
              . Give it only <span className="text-slate-200">Database: Read and write</span> for this project and a short expiry, or
              delete it when you're done.
            </li>
            <li>Paste it here. It is used for this update only and is never saved.</li>
          </ol>
          <div className="flex flex-col gap-2 sm:flex-row">
            <input
              type="password"
              value={token}
              onChange={(e) => setToken(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && looksLikeToken && !busy && update()}
              placeholder="sbp_…"
              autoComplete="off"
              spellCheck={false}
              aria-label="Supabase access token"
              className="flex-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-3 py-2 font-mono text-xs text-white placeholder:text-slate-600 focus:border-sky-500/50 focus:outline-none"
            />
            <button
              onClick={update}
              disabled={!looksLikeToken || busy}
              className="rounded-lg bg-sky-500 px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-sky-400 disabled:cursor-not-allowed disabled:opacity-40"
            >
              {busy ? "Updating…" : "Update database"}
            </button>
          </div>
          {token && !looksLikeToken && <p className="text-[11px] text-slate-500">Supabase access tokens start with sbp_.</p>}
          <p className="text-[11px] text-slate-600">
            Each update runs in its own transaction: if one fails, nothing from it is kept and the rest wait.
          </p>
        </div>
      )}

      {error && <p className="mt-3 text-xs text-rose-400">{error}</p>}

      {result && (
        <div className="mt-3 space-y-1 text-xs">
          {[...result.applied, ...result.skipped].map((m) => (
            <p key={m.version} className="flex items-center gap-1.5 text-emerald-400">
              <IconCheck size={13} className="shrink-0" /> {pad(m.version)} {m.title}
            </p>
          ))}
          {result.failed ? (
            <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 p-3 text-rose-300">
              <p className="font-medium">
                {pad(result.failed.version)} {result.failed.title} failed. Nothing from it was kept.
              </p>
              <p className="mt-1 break-words font-mono text-[11px] text-rose-300">{result.failed.error}</p>
            </div>
          ) : (
            <p className="text-slate-400">The database is up to date.</p>
          )}
        </div>
      )}
    </div>
  );
}
