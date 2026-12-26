import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Area, AreaChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { askChat, chooseChatMachine, errorText, fetchChatAnswer, openChat, type ChatDataset, type ChatStatus } from "../lib/api";
import { effortColor, effortRank } from "../lib/effort";
import { formatTokens } from "../lib/dateUtils";
import { ago } from "../lib/rateLimits";
import { AXIS_TICK, ChartTooltip } from "./charts/chartTheme";
import { compareVersions, useVersions } from "../hooks/useVersions";
import { IconSend, IconSparkle } from "./icons";

const EXAMPLES = [
  "Which machine uses the most tokens?",
  "Which machine works at the highest effort?",
  "How does this week compare with last week?",
];
/** The first agent that answers questions. */
const FIRST_AGENT = "0.6.0";
const POLL_MS = 2000;
/** Tells the computer the chat is still open, so it keeps looking for questions often. */
const KEEP_OPEN_MS = 2 * 60_000;

interface Message { question: string; answer: string | null; evidence: ChatDataset[]; failed: boolean }

const format = (unit: ChatDataset["unit"], v: number) =>
  unit === "usd" ? `$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}` : unit === "percent" ? `${v}%` : formatTokens(v);

/** The stored figures behind an answer, drawn as they are. */
function Evidence({ data }: { data: ChatDataset }) {
  const max = data.unit === "percent" ? 100 : Math.max(...data.rows.map((r) => r.value), 0) || 1;
  const levels = data.kind === "stacked" ? [...new Set(data.rows.flatMap((r) => Object.keys(r.parts ?? {})))].sort((a, b) => effortRank(a) - effortRank(b)) : [];
  return (
    <figure className="min-w-0 rounded-lg border border-white/[0.06] bg-white/[0.02] p-3">
      <figcaption className="mb-2 text-[11px] font-medium text-slate-400">{data.title}</figcaption>
      {data.kind === "line" ? (
        <ResponsiveContainer width="100%" height={130}>
          <AreaChart data={data.rows} margin={{ top: 4, right: 4, left: -18, bottom: 0 }}>
            <XAxis dataKey="label" tick={AXIS_TICK} tickFormatter={(d: string) => d.slice(5)} minTickGap={28} />
            <YAxis tick={AXIS_TICK} tickFormatter={(v: number) => `$${v}`} />
            <Tooltip content={<ChartTooltip money />} />
            <Area type="monotone" dataKey="value" name="Cost" stroke="#38bdf8" fill="#38bdf8" fillOpacity={0.18} strokeWidth={2} isAnimationActive={false} />
          </AreaChart>
        </ResponsiveContainer>
      ) : (
        <ul className="space-y-1.5">
          {data.rows.map((r) => (
            <li key={r.label} className="flex items-center gap-3 text-[11px]">
              <span className="w-28 shrink-0 truncate text-slate-300 sm:w-36" title={r.label}>{r.label}</span>
              <span className="h-2.5 min-w-0 flex-1 overflow-hidden rounded-full bg-white/[0.04]">
                <span className="flex h-full overflow-hidden rounded-full" style={{ width: `${Math.max(1, (r.value / max) * 100)}%` }}>
                  {data.kind === "stacked"
                    ? levels.map((l) => <span key={l} title={`${l}: ${format(data.unit, r.parts?.[l] ?? 0)}`} style={{ width: `${((r.parts?.[l] ?? 0) / r.value) * 100}%`, backgroundColor: effortColor(l) }} />)
                    : <span className="w-full bg-sky-500" />}
                </span>
              </span>
              <span className="w-16 shrink-0 text-right font-mono tabular-nums text-slate-300">{format(data.unit, r.value)}</span>
            </li>
          ))}
        </ul>
      )}
      {levels.length > 0 && (
        <p className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-[10px] text-slate-500">
          {levels.map((l) => (
            <span key={l} className="flex items-center gap-1"><span className="h-2 w-2 rounded-full" style={{ backgroundColor: effortColor(l) }} /> {l}</span>
          ))}
        </p>
      )}
    </figure>
  );
}

function ChooseMachine({ status, onChosen }: { status: ChatStatus; onChosen: () => void }) {
  const ready = status.machines.filter((m) => m.can_answer);
  const [id, setId] = useState(ready[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const versions = useVersions();
  if (!ready.length) {
    const have = [...new Set((versions?.machines ?? []).filter((m) => m.is_active !== false && m.agent_version).map((m) => m.agent_version))].join(", ");
    // The dashboard can be ahead of the last release: then there is nothing to update to yet.
    const notOut = versions?.latest && compareVersions(versions.latest.version, FIRST_AGENT) < 0;
    if (notOut) {
      return (
        <p className="text-xs leading-relaxed text-slate-400">
          The chat needs agent {FIRST_AGENT}, which isn't released yet. The latest one is {versions.latest!.version}
          {have ? `, and your computers have ${have}` : ""}: there is nothing to update for now. This dashboard is already on {versions.dashboard}.
        </p>
      );
    }
    return (
      <p className="text-xs leading-relaxed text-slate-400">
        The answers come from Claude Code on one of your computers, and none has an agent new enough yet{have ? ` (you have ${have})` : ""}. Update one to {FIRST_AGENT} or newer in{" "}
        <a href="#settings/machines" className="text-sky-400 hover:text-sky-300">Settings → Machines & versions</a>.
      </p>
    );
  }
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await chooseChatMachine(id);
      onChosen();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="text-xs">
      <p className="leading-relaxed text-slate-400">
        Which computer should answer? It asks the Claude Code installed there, so answers use that computer's Claude plan and it has to be on.
        Claude only gets your usage figures: no files, no tools.
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <select value={id} onChange={(e) => setId(e.target.value)} aria-label="Computer that answers" className="rounded-lg border border-white/[0.08] bg-slate-900 px-3 py-2 text-white outline-none focus:border-sky-500/50">
          {ready.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}
        </select>
        <button onClick={save} disabled={busy} className="rounded-lg bg-sky-500 px-4 py-2 font-medium text-white hover:bg-sky-400 disabled:opacity-40">
          {busy ? "Saving..." : "Use this computer"}
        </button>
      </div>
      {error && <p className="mt-2 text-rose-400" role="alert">{error}</p>}
    </div>
  );
}

/** Ask Claude about the usage, answered by Claude Code on the owner's computer. */
export function InsightsChat() {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<ChatStatus | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  const [text, setText] = useState("");
  const [waiting, setWaiting] = useState<number | null>(null); // seconds
  const list = useRef<HTMLDivElement>(null);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const refresh = useCallback(
    () => openChat().then((s) => { setStatus(s); setProblem(null); return s; }, (e) => { setProblem(errorText(e)); return null; }),
    [],
  );
  useEffect(() => {
    if (!open) return;
    void refresh();
    const t = setInterval(() => { if (document.visibilityState === "visible") void refresh(); }, KEEP_OPEN_MS);
    return () => clearInterval(t);
  }, [open, refresh]);

  // The last question on top, so its answer is read from the start and not from its charts.
  useEffect(() => {
    const last = list.current?.lastElementChild as HTMLElement | null;
    if (messages.length && last) list.current!.scrollTo({ top: last.offsetTop - list.current!.offsetTop });
  }, [messages]);

  const ask = async (question: string) => {
    const q = question.trim();
    if (!q || waiting !== null) return;
    const history = messages.filter((m) => m.answer && !m.failed).map((m) => ({ question: m.question, answer: m.answer! }));
    setMessages((m) => [...m, { question: q, answer: null, evidence: [], failed: false }]);
    setText("");
    setWaiting(0);
    const started = Date.now();
    const finish = (r: Pick<Message, "answer" | "evidence" | "failed">) =>
      setMessages((m) => m.map((x, i) => (i === m.length - 1 ? { ...x, ...r } : x)));
    try {
      const { id } = await askChat(q, history);
      for (;;) {
        await new Promise((r) => setTimeout(r, POLL_MS));
        if (!alive.current) return;
        setWaiting(Math.round((Date.now() - started) / 1000));
        const a = await fetchChatAnswer(id);
        if (a.status === "done" || a.status === "failed") {
          finish({ answer: a.answer ?? "No answer.", evidence: a.evidence, failed: a.status === "failed" });
          break;
        }
      }
    } catch (e) {
      finish({ answer: errorText(e), evidence: [], failed: true });
    }
    setWaiting(null);
    void refresh(); // when it was last seen
  };

  const example = async (q: string) => {
    setOpen(true);
    const s = status ?? (await refresh());
    if (s?.machine) void ask(q);
    else setText(q);
  };
  const submit = (e: FormEvent) => { e.preventDefault(); void ask(text); };

  const machine = status?.machine ?? null;
  const seen = machine?.seen_at ? new Date(machine.seen_at) : null;
  const awake = seen != null && Date.now() - seen.getTime() < 3 * 60_000;

  return (
    <section className="card overflow-hidden" aria-label="Ask Claude about your usage">
      <button onClick={() => setOpen((o) => !o)} aria-expanded={open} className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-white/[0.02]">
        <IconSparkle size={18} className="shrink-0 text-violet-400" />
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-medium">Ask Claude about your usage</span>
          <span className="block truncate text-[11px] text-slate-500">
            {machine ? `Answered by Claude Code on ${machine.name}${awake ? "" : seen ? `, last seen ${ago(seen)}` : ", which hasn't connected yet"}` : "Machines, effort, models, projects: ask, and see the figures behind the answer"}
          </span>
        </span>
        <span className="shrink-0 rounded-lg border border-white/[0.08] px-3 py-1 text-xs text-slate-300">{open ? "Close" : "Open chat"}</span>
      </button>

      {!open && (
        <div className="flex flex-wrap gap-2 px-4 pb-3">
          {EXAMPLES.map((q) => (
            <button key={q} onClick={() => void example(q)} className="rounded-full border border-white/[0.08] px-3 py-1 text-[11px] text-slate-400 transition-colors hover:border-sky-500/40 hover:text-sky-300">
              {q}
            </button>
          ))}
        </div>
      )}

      {open && (
        <div className="border-t border-white/[0.06] p-4">
          {problem && <p className="text-xs text-rose-400" role="alert">{problem}</p>}
          {!problem && !status && <p className="text-xs text-slate-500">Loading...</p>}
          {!problem && status && !machine && <ChooseMachine status={status} onChosen={() => void refresh()} />}
          {!problem && machine && (
            <>
              <div ref={list} className="max-h-[26rem] space-y-4 overflow-y-auto" aria-live="polite">
                {messages.length === 0 && (
                  <div className="flex flex-wrap gap-2">
                    {EXAMPLES.map((q) => (
                      <button key={q} onClick={() => void ask(q)} className="rounded-full border border-white/[0.08] px-3 py-1 text-[11px] text-slate-400 hover:border-sky-500/40 hover:text-sky-300">{q}</button>
                    ))}
                  </div>
                )}
                {messages.map((m, i) => (
                  <div key={i}>
                    <p className="ml-auto w-fit max-w-[85%] whitespace-pre-wrap break-words rounded-xl rounded-br-sm bg-sky-500/15 px-3 py-2 text-xs text-slate-200">{m.question}</p>
                    <div className="mt-2 text-xs leading-relaxed">
                      {m.answer === null ? (
                        <p className="flex items-center gap-2 text-slate-500">
                          <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
                          Asking Claude on {machine.name}... {waiting ? `${waiting} s` : ""}
                          {waiting !== null && waiting > 20 && (awake ? " Longer than usual." : " It can take 2 minutes to connect the first time. Is that computer on?")}
                        </p>
                      ) : (
                        <p className={`max-w-3xl whitespace-pre-wrap break-words ${m.failed ? "text-rose-400" : "text-slate-200"}`}>{m.answer}</p>
                      )}
                      {m.evidence.length > 0 && (
                        <div className={`mt-3 grid items-start gap-3 ${m.evidence.length > 1 ? "lg:grid-cols-2" : "max-w-3xl"}`}>
                          {m.evidence.map((d) => <Evidence key={d.id} data={d} />)}
                        </div>
                      )}
                    </div>
                  </div>
                ))}
              </div>
              <form onSubmit={submit} className="mt-4 flex gap-2">
                <input
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                  maxLength={500}
                  autoFocus
                  placeholder="Ask about your usage"
                  aria-label="Your question"
                  className="min-w-0 flex-1 rounded-lg border border-white/[0.08] bg-white/[0.02] px-3 py-2 text-sm text-white placeholder-slate-600 outline-none focus:border-sky-500/50"
                />
                <button type="submit" disabled={waiting !== null || !text.trim()} aria-label="Send" className="rounded-lg bg-sky-500 px-3 text-white hover:bg-sky-400 disabled:opacity-40">
                  <IconSend size={16} />
                </button>
              </form>
              <p className="mt-2 text-[10px] text-slate-500">
                Uses the Claude plan on {machine.name}. The charts are your stored figures; Claude writes the text and can make mistakes.{" "}
                <button onClick={() => void chooseChatMachine(null).then(refresh, (e) => setProblem(errorText(e)))} className="text-slate-400 underline hover:text-slate-200">Change computer</button>
              </p>
            </>
          )}
        </div>
      )}
    </section>
  );
}
