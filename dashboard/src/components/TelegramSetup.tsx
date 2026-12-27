import { useCallback, useEffect, useRef, useState } from "react";
import { telegramAction, type TelegramStatus } from "../lib/api";
import { IconCheck, IconExternal, IconSend } from "./icons";

const POLL_MS = 2500;
const POLL_LIMIT_MS = 10 * 60 * 1000;

function Step({ n, done, active, title, children }: { n: number; done: boolean; active: boolean; title: string; children?: React.ReactNode }) {
  return (
    <li className="flex gap-3">
      <span
        className={`mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold ${
          done ? "bg-emerald-500 text-white" : active ? "bg-sky-500 text-white" : "bg-white/[0.06] text-slate-500"
        }`}
      >
        {done ? <IconCheck size={12} strokeWidth={3} /> : n}
      </span>
      <div className={`min-w-0 flex-1 ${active || done ? "" : "opacity-60"}`}>
        <p className={`text-xs font-medium ${done ? "text-slate-400" : "text-slate-200"}`}>{title}</p>
        {active && children && <div className="mt-2">{children}</div>}
      </div>
    </li>
  );
}

/**
 * Telegram: the owner gives the dashboard a bot once (create it, paste its
 * token); everybody connects with one button and Start. The chat is detected
 * automatically, so there is no chat id to look up.
 */
export function TelegramSetup() {
  const [status, setStatus] = useState<TelegramStatus | null>(null);
  const [unavailable, setUnavailable] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [opened, setOpened] = useState(false);
  const [changingBot, setChangingBot] = useState(false);
  const [copied, setCopied] = useState(false);
  const pollStart = useRef<number>(0);

  useEffect(() => {
    telegramAction("status")
      .then(setStatus)
      .catch((e: Error) => setUnavailable(e.message));
  }, []);

  const run = useCallback(async (action: Parameters<typeof telegramAction>[0], extra?: Record<string, unknown>) => {
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const s = await telegramAction(action, extra);
      if (action !== "test") setStatus(s);
      return s;
    } catch (e) {
      setError((e as Error).message);
      return null;
    } finally {
      setBusy(false);
    }
  }, []);

  // Step 3: wait for the user to press Start, then the server links the chat.
  const waiting = !!status?.link && !status.connected;
  useEffect(() => {
    if (!waiting) return;
    pollStart.current = Date.now();
    const id = window.setInterval(async () => {
      if (Date.now() - pollStart.current > POLL_LIMIT_MS) return window.clearInterval(id);
      try {
        const s = await telegramAction("verify");
        if (s.connected) {
          setStatus(s);
          setNote("Connected. We sent you a hello message on Telegram.");
        }
      } catch {
        /* keep waiting */
      }
    }, POLL_MS);
    return () => window.clearInterval(id);
  }, [waiting]);

  if (unavailable) {
    return (
      <div className="rounded-xl border border-white/[0.06] p-3">
        <p className="flex items-center gap-2 text-xs font-medium text-slate-300">
          <IconSend size={14} className="text-sky-400" /> Telegram
        </p>
        <p className="mt-1 text-[11px] text-slate-500">{unavailable}</p>
      </div>
    );
  }
  if (!status) return <p className="text-xs text-slate-500">Loading Telegram…</p>;

  // The t.me page's Start button only opens the desktop app; the same
  // "/start <code>" message typed from a phone links the chat too.
  const startCode = status.link ? new URL(status.link).searchParams.get("start") : null;
  const startCommand = startCode ? `/start ${startCode}` : null;

  const connectBot = (t: string) =>
    run("connect", { token: t }).then((s) => {
      if (!s) return;
      setToken("");
      setChangingBot(false);
    });
  const botForm = (
    <form
      className="flex gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (token.trim()) connectBot(token.trim());
      }}
    >
      <input
        value={token}
        onChange={(e) => setToken(e.target.value)}
        onPaste={(e) => {
          const t = e.clipboardData.getData("text").trim();
          if (/^\d{5,15}:[A-Za-z0-9_-]{30,50}$/.test(t)) {
            e.preventDefault();
            setToken(t);
            connectBot(t);
          }
        }}
        placeholder="123456789:AAE…"
        autoComplete="off"
        spellCheck={false}
        className="min-w-0 flex-1 rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-1.5 font-mono text-xs outline-none focus:border-sky-500/50"
      />
      <button
        type="submit"
        disabled={busy || !token.trim()}
        className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600 disabled:opacity-50"
      >
        {busy ? "Checking…" : "Connect"}
      </button>
    </form>
  );

  // The bot is everybody's: changing it says so first.
  const botPanel = status.can_manage && changingBot && (
          <div className="mt-3 border-t border-white/[0.06] pt-3">
            <p className="mb-2 text-[11px] text-slate-400">
              Everybody on this dashboard uses this bot. With another one, each person connects again.
            </p>
            {botForm}
            <div className="mt-2 flex gap-3 text-[11px]">
              <button onClick={() => setChangingBot(false)} className="text-slate-400 hover:text-slate-200">Cancel</button>
              <button
                onClick={async () => { if (await run("remove_bot")) setChangingBot(false); }}
                disabled={busy}
                className="text-rose-400 hover:text-rose-300 disabled:opacity-50"
              >
                Remove the bot for everybody
              </button>
            </div>
          </div>
        );

  // Connected
  if (status.connected) {
    return (
      <div className="rounded-xl border border-emerald-500/20 bg-emerald-500/[0.04] p-3">
        <div className="flex flex-wrap items-center gap-2">
          <span className="flex h-7 w-7 items-center justify-center rounded-full bg-sky-500/15 text-sky-400">
            <IconSend size={14} />
          </span>
          <div className="min-w-0">
            <p className="text-xs font-medium text-slate-200">Telegram connected</p>
            <p className="truncate text-[11px] text-slate-500">
              Alerts and sign-in codes go to {status.chat_name ?? "you"} via @{status.bot_username}
            </p>
            <p className="text-[11px] text-slate-500">
              Only you get them. You can also ask the bot{" "}
              <code className="text-slate-400">/status</code>, <code className="text-slate-400">/limits</code>,{" "}
              <code className="text-slate-400">/today</code> or <code className="text-slate-400">/mute 2h</code>.
            </p>
            {status.enabled && status.muted_until && (
              <p className="text-[11px] text-amber-400">
                Muted from the chat until {new Date(status.muted_until).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" })}.
                Send /unmute to the bot to turn alerts back on.
              </p>
            )}
            {!status.enabled && status.last_error && (
              <p className="text-[11px] text-rose-400">Alerts stopped: {status.last_error.message}</p>
            )}
          </div>
          <label className="ml-auto flex cursor-pointer items-center gap-2 text-[11px] text-slate-400">
            <input
              type="checkbox"
              checked={status.enabled}
              disabled={busy}
              onChange={(e) => run("toggle", { enabled: e.target.checked })}
              className="rounded border-white/[0.1] bg-white/[0.05]"
            />
            Send alerts
          </label>
        </div>
        <div className="mt-3 flex flex-wrap gap-2">
          <button
            onClick={async () => {
              if (await run("test")) setNote("Test alert sent. Check Telegram.");
            }}
            disabled={busy}
            className="rounded-lg border border-white/[0.08] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.04] disabled:opacity-50"
          >
            {busy ? "Sending…" : "Send test"}
          </button>
          <button
            onClick={() => run("disconnect")}
            disabled={busy}
            className="rounded-lg px-3 py-1.5 text-xs text-rose-400 hover:bg-rose-500/10 disabled:opacity-50"
          >
            Disconnect
          </button>
          {status.own_bot && (
            <button
              onClick={() => run("link")}
              disabled={busy}
              className="rounded-lg px-3 py-1.5 text-xs text-sky-400 hover:bg-sky-500/10 disabled:opacity-50"
            >
              Use this dashboard's bot (@{status.shared_bot_username})
            </button>
          )}
          {status.can_manage && !status.own_bot && !changingBot && (
            <button onClick={() => setChangingBot(true)} className="ml-auto rounded-lg px-3 py-1.5 text-xs text-slate-400 hover:bg-white/[0.04]">
              Change bot
            </button>
          )}
        </div>
        {botPanel}
        {note && <p className="mt-2 text-[11px] text-emerald-400">{note}</p>}
        {error && <p className="mt-2 text-[11px] text-rose-400">{error}</p>}
      </div>
    );
  }

  const title = (note: string) => (
    <p className="flex items-center gap-2 text-xs font-medium text-slate-200">
      <IconSend size={14} className="text-sky-400" /> Telegram
      <span className="font-normal text-slate-500">· {note}</span>
    </p>
  );
  const problem = error && <p className="mt-3 text-[11px] text-rose-400">{error}</p>;

  // The dashboard has a bot: connect this account's chat to it
  if (status.configured) {
    return (
      <div className="rounded-xl border border-white/[0.06] p-3">
        {title("alerts and sign-in codes, only for you")}
        {!status.link ? (
          <div className="mt-3">
            <button
              onClick={() => run("link")}
              disabled={busy}
              className="rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600 disabled:opacity-50"
            >
              {busy ? "Preparing…" : "Connect Telegram"}
            </button>
            <p className="mt-1.5 text-[11px] text-slate-500">
              Opens this dashboard's bot (@{status.shared_bot_username}); press Start there.
            </p>
          </div>
        ) : (
          <div className="mt-3">
            <p className="mb-2 text-xs font-medium text-slate-200">Press Start in Telegram (@{status.bot_username})</p>
          {status.link && (
            <a
              href={status.link}
              target="_blank"
              rel="noreferrer"
              onClick={() => setOpened(true)}
              className="inline-flex items-center gap-1.5 rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600"
            >
              Open @{status.bot_username} <IconExternal size={12} />
            </a>
          )}
          <p className="mt-1.5 flex items-center gap-2 text-[11px] text-slate-500">
            <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-slate-600 border-t-sky-400" />
            {opened ? "Waiting for you to press Start…" : "Then press Start. This page notices it by itself."}
          </p>
          {startCommand && (
            <div className="mt-2 rounded-lg border border-white/[0.06] bg-white/[0.02] p-2.5">
              <p className="text-[11px] text-slate-400">
                Telegram isn't installed on this computer? On your phone, open @{status.bot_username} and send:
              </p>
              <div className="mt-1.5 flex items-center gap-2">
                <code className="flex-1 truncate rounded bg-black/20 px-2 py-1 font-mono text-xs text-slate-200">{startCommand}</code>
                <button
                  onClick={() => {
                    void navigator.clipboard?.writeText(startCommand).then(() => {
                      setCopied(true);
                      setTimeout(() => setCopied(false), 2000);
                    });
                  }}
                  className="inline-flex items-center gap-1 rounded-md border border-white/[0.08] px-2 py-1 text-[11px] text-slate-300 hover:bg-white/[0.04]"
                >
                  {copied ? <IconCheck size={12} /> : null}
                  {copied ? "Copied" : "Copy"}
                </button>
              </div>
            </div>
          )}
          </div>
        )}
        {status.can_manage && !changingBot && (
          <button onClick={() => setChangingBot(true)} className="mt-2 text-[11px] text-slate-500 underline hover:text-slate-300">
            Use a different bot
          </button>
        )}
        {botPanel}
        {problem}
      </div>
    );
  }

  if (!status.can_manage) {
    return (
      <div className="rounded-xl border border-white/[0.06] p-3">
        {title("not set up yet")}
        <p className="mt-1.5 text-[11px] text-slate-500">
          The owner of this dashboard connects its bot first. After that, you only have to press Start.
        </p>
      </div>
    );
  }

  // The owner sets up the bot
  const step = token ? 2 : 1;
  return (
    <div className="rounded-xl border border-white/[0.06] p-3">
      {title("one bot for this dashboard, about 1 minute")}
      <ol className="mt-3 space-y-3">
        <Step n={1} done={step > 1} active={step === 1} title="Create the dashboard's bot">
          <a
            href="https://t.me/BotFather"
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center gap-1.5 rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-600"
          >
            Open @BotFather <IconExternal size={12} />
          </a>
          <p className="mt-1.5 text-[11px] text-slate-500">
            Send <code className="text-slate-300">/newbot</code>, choose any name, and copy the token it gives you.
          </p>
        </Step>
        <Step n={2} done={false} active title="Paste the token">
          {botForm}
          <p className="mt-1.5 text-[11px] text-slate-500">Pasting a valid token connects right away.</p>
        </Step>
      </ol>
      <p className="mt-2 text-[11px] text-slate-500">Then you press Start in it. The other people on this dashboard connect to the same bot, each with their own chat.</p>
      {problem}
    </div>
  );
}
