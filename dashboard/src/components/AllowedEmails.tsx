import { useCallback, useEffect, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { changeAllowedEmail, fetchAllowedEmails, type AllowedEmails as Data } from "../lib/api";

type Pending = { action: "add" | "remove"; email: string };

/** "API error 409: {"error":"..."}" → the message in it. */
function reason(e: unknown): string {
  const text = e instanceof Error ? e.message : String(e);
  try {
    return (JSON.parse(text.slice(text.indexOf("{"))) as { error?: string }).error || text;
  } catch {
    return text;
  }
}

function ConfirmEmail({ pending, busy, error, onConfirm, onCancel }: {
  pending: Pending; busy: boolean; error: string | null; onConfirm: () => void; onCancel: () => void;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape" && !busy) onCancel(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onCancel]);

  const add = pending.action === "add";
  // On the body: an animated parent would keep it inside the page area.
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4" role="dialog" aria-modal="true" aria-label={add ? "Add email" : "Remove email"}>
      <div className="absolute inset-0 bg-black/60" onClick={busy ? undefined : onCancel} />
      <div className="relative z-10 w-full max-w-md rounded-xl border border-white/[0.06] bg-slate-900 p-6 shadow-2xl">
        <h3 className="text-sm font-semibold text-white">{add ? "Let this person in?" : "Remove this person?"}</h3>
        <p className="mt-3 break-all rounded-lg bg-slate-950 px-3 py-2 font-mono text-sm text-slate-200">{pending.email}</p>
        <p className="mt-3 text-xs leading-relaxed text-slate-400">
          {add
            ? "They will see the usage of every machine, and can add and delete machines. Check the address: whoever owns it can sign in."
            : "They lose access at once, and their alerts stop. No usage data is deleted."}
        </p>
        {error && <p className="mt-3 text-xs text-rose-400" role="alert">{error}</p>}
        <div className="mt-5 flex justify-end gap-2">
          <button onClick={onCancel} disabled={busy} className="rounded-lg border border-white/[0.06] px-4 py-2 text-xs font-medium text-slate-400 hover:bg-white/[0.04] disabled:opacity-40">
            Cancel
          </button>
          <button
            onClick={onConfirm}
            disabled={busy}
            autoFocus
            className={`rounded-lg px-4 py-2 text-xs font-medium text-white transition-colors disabled:opacity-40 ${add ? "bg-sky-500 hover:bg-sky-400" : "bg-rose-600 hover:bg-rose-700"}`}
          >
            {busy ? "Saving..." : add ? "Yes, add" : "Remove"}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** Settings → General: who may sign in. */
export function AllowedEmails() {
  const [data, setData] = useState<Data | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [typing, setTyping] = useState(false);
  const [email, setEmail] = useState("");
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(
    () => fetchAllowedEmails().then((d) => { setData(d); setLoadError(d.error); }, (e) => setLoadError(reason(e))),
    [],
  );
  useEffect(() => { load(); }, [load]);

  const cancel = useCallback(() => { setPending(null); setError(null); }, []);
  const ask = (p: Pending) => { setNote(null); setError(null); setPending(p); };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (email.trim()) ask({ action: "add", email: email.trim().toLowerCase() });
  };

  const confirm = async () => {
    if (!pending) return;
    setBusy(true);
    setError(null);
    try {
      const r = await changeAllowedEmail(pending.action, pending.email);
      if (pending.action === "add") {
        setNote(`${pending.email} can sign in now, at ${window.location.origin}`);
        setEmail("");
        setTyping(false);
      } else {
        setNote(r.alerts_stopped === false
          ? `${pending.email} can't sign in any more, but their alerts couldn't be turned off.`
          : `${pending.email} can't sign in any more.`);
      }
      setPending(null);
      await load();
    } catch (e) {
      setError(reason(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="card p-4">
      <div className="mb-3 flex items-center justify-between gap-3">
        <h3 className="text-sm font-medium">Authorized Emails</h3>
        {data?.can_manage && !typing && (
          <button onClick={() => { setNote(null); setTyping(true); }} className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-sky-400">
            Add email
          </button>
        )}
      </div>

      {typing && (
        <form onSubmit={submit} className="mb-3 flex flex-wrap gap-2">
          <input
            type="email"
            required
            autoFocus
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            placeholder="name@example.com"
            aria-label="Email to add"
            autoComplete="off"
            className="min-w-0 flex-1 rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-2 text-sm text-white placeholder-slate-600 outline-none focus:border-sky-500/50"
          />
          <button type="submit" className="rounded-lg bg-sky-500 px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-sky-400">Add</button>
          <button type="button" onClick={() => { setTyping(false); setEmail(""); }} className="rounded-lg border border-white/[0.06] px-3 py-2 text-xs font-medium text-slate-400 hover:bg-white/[0.04]">Cancel</button>
        </form>
      )}

      {data && (
        <ul className="divide-y divide-white/[0.04]">
          {data.owners.map((e, i) => (
            <li key={`owner-${i}`} className="flex items-center justify-between gap-3 py-2">
              <span className="min-w-0 break-all font-mono text-xs text-slate-300">{e}</span>
              <span className="shrink-0 text-[11px] text-slate-500">Owner</span>
            </li>
          ))}
          {data.added.map((e, i) => (
            <li key={`added-${i}`} className="flex items-center justify-between gap-3 py-2">
              <span className="min-w-0 break-all font-mono text-xs text-slate-300">{e}</span>
              {data.can_manage && (
                <button onClick={() => ask({ action: "remove", email: e })} aria-label={`Remove ${e}`} className="shrink-0 text-[11px] font-medium text-rose-400 hover:text-rose-300">
                  Remove
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {note && <p className="mt-2 break-words text-xs text-emerald-400" role="status">{note}</p>}
      {loadError && <p className="mt-2 text-xs text-rose-400" role="alert">{loadError}</p>}
      {data && (
        <p className="mt-3 text-[11px] text-slate-500">
          {data.can_manage
            ? "Owners are set in Cloudflare (the ALLOWED_EMAILS secret) and can't be removed here."
            : "Only an owner can add or remove emails."}
        </p>
      )}

      {pending && <ConfirmEmail pending={pending} busy={busy} error={error} onConfirm={confirm} onCancel={cancel} />}
    </div>
  );
}
