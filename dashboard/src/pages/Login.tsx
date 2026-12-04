import { useEffect, useRef, useState } from "react";
import { useAuth } from "../contexts/AuthContext";
import { IconMail, IconSend } from "../components/icons";

const EMAIL_KEY = "claude_tracker_login_email";

type Step = "email" | "code" | "magic-sent";

interface TelegramAuthResponse {
  sent?: boolean;
  bot_username?: string | null;
  access_token?: string;
  refresh_token?: string;
  error?: string;
  fallback?: string;
  retry_in?: number;
}

async function telegramAuth(body: Record<string, string>): Promise<{ status: number; data: TelegramAuthResponse }> {
  try {
    const res = await fetch("/api/auth/telegram", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = (await res.json().catch(() => ({}))) as TelegramAuthResponse;
    return { status: res.status, data };
  } catch {
    return { status: 0, data: { error: "Network error. Check your connection." } };
  }
}

export function Login() {
  const { login, loginWithTokens } = useAuth();
  const [email, setEmail] = useState(() => localStorage.getItem(EMAIL_KEY) ?? "");
  const [step, setStep] = useState<Step>("email");
  const [code, setCode] = useState("");
  const [bot, setBot] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [loading, setLoading] = useState<"telegram" | "email" | "verify" | null>(null);
  const [resendIn, setResendIn] = useState(0);
  const codeRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (resendIn <= 0) return;
    const t = setTimeout(() => setResendIn((s) => s - 1), 1000);
    return () => clearTimeout(t);
  }, [resendIn]);

  // Focus the code box when it appears and again once a check finishes
  // (it is disabled while checking, and a disabled input cannot take focus).
  useEffect(() => {
    if (step === "code" && loading === null) codeRef.current?.focus();
  }, [step, loading]);

  const cleanEmail = email.trim().toLowerCase();

  const sendTelegram = async () => {
    if (!cleanEmail) return;
    setLoading("telegram");
    setError(null);
    setNotice(null);
    const { status, data } = await telegramAuth({ action: "send", email: cleanEmail });
    setLoading(null);
    if (status === 200 && data.sent) {
      localStorage.setItem(EMAIL_KEY, cleanEmail);
      setBot(data.bot_username ?? null);
      setCode("");
      setStep("code");
      setResendIn(30);
      return;
    }
    if (data.fallback === "email") {
      setNotice("Telegram sign-in isn't set up for this account yet. Sign in with an email link once, then connect Telegram in Settings.");
      return;
    }
    if (status === 429 && data.retry_in && step === "code") setResendIn(data.retry_in);
    setError(data.error || "Could not send the code.");
  };

  const sendMagicLink = async () => {
    if (!cleanEmail) return;
    setLoading("email");
    setError(null);
    setNotice(null);
    const result = await login(cleanEmail);
    setLoading(null);
    if (result.success) {
      localStorage.setItem(EMAIL_KEY, cleanEmail);
      setStep("magic-sent");
    } else {
      setError(result.error || "Failed to send the email link.");
    }
  };

  const verify = async (value: string) => {
    setLoading("verify");
    setError(null);
    const { status, data } = await telegramAuth({ action: "verify", email: cleanEmail, code: value });
    if (status === 200 && data.access_token && data.refresh_token) {
      const ok = await loginWithTokens(data.access_token, data.refresh_token);
      setLoading(null);
      if (!ok) setError("Signed in, but the session was rejected. Try again.");
      return;
    }
    setLoading(null);
    setCode("");
    setError(data.error || "That code didn't work.");
  };

  const onCodeChange = (raw: string) => {
    const digits = raw.replace(/\D/g, "").slice(0, 6);
    setCode(digits);
    if (digits.length === 6 && loading !== "verify") void verify(digits);
  };

  const backToEmail = () => {
    setStep("email");
    setCode("");
    setError(null);
    setNotice(null);
  };

  return (
    <div className="app-backdrop flex min-h-screen items-center justify-center p-4">
      <div className="w-full max-w-sm space-y-6">
        <div className="flex flex-col items-center gap-3">
          <img src="/favicon.svg" alt="" className="h-12 w-12" />
          <h1 className="text-xl font-semibold text-white">Claude Telemetry</h1>
          <p className="text-xs text-slate-500">Centralized token usage tracking</p>
        </div>

        {step === "email" && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void sendTelegram();
            }}
            className="space-y-4"
          >
            <div className="card space-y-4 p-5">
              <div>
                <label htmlFor="email" className="mb-1.5 block text-xs font-medium text-slate-400">
                  Email address
                </label>
                <input
                  id="email"
                  type="email"
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  placeholder="you@example.com"
                  required
                  autoFocus={!email}
                  autoComplete="email"
                  className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-sm text-white placeholder-slate-600 outline-none focus:border-sky-500/50"
                />
              </div>

              <button
                type="submit"
                autoFocus={!!email}
                disabled={loading !== null || !cleanEmail}
                className="flex w-full items-center justify-center gap-2 rounded-lg bg-sky-500 py-2.5 text-sm font-medium text-white transition-colors hover:bg-sky-600 disabled:opacity-50"
              >
                <IconSend size={15} />
                {loading === "telegram" ? "Sending code..." : "Send code to Telegram"}
              </button>

              <div className="flex items-center gap-3 text-[11px] text-slate-600">
                <span className="h-px flex-1 bg-white/[0.06]" />
                or
                <span className="h-px flex-1 bg-white/[0.06]" />
              </div>

              <button
                type="button"
                onClick={() => void sendMagicLink()}
                disabled={loading !== null || !cleanEmail}
                className="flex w-full items-center justify-center gap-2 rounded-lg border border-white/[0.08] py-2.5 text-sm text-slate-300 transition-colors hover:bg-white/[0.04] disabled:opacity-50"
              >
                <IconMail size={15} />
                {loading === "email" ? "Sending..." : "Email me a sign-in link"}
              </button>
            </div>

            {notice && (
              <div className="rounded-lg border border-amber-500/20 bg-amber-500/5 p-3 text-center">
                <p className="text-xs text-amber-300">{notice}</p>
              </div>
            )}
            {error && (
              <div role="alert" className="rounded-lg border border-rose-500/20 bg-rose-500/5 p-3 text-center">
                <p className="text-xs text-rose-400">{error}</p>
              </div>
            )}
          </form>
        )}

        {step === "code" && (
          <div className="space-y-4">
            <div className="card space-y-4 p-5">
              <div className="text-center">
                <p className="text-sm font-medium text-white">Check Telegram</p>
                <p className="mt-1 text-xs text-slate-400">
                  {bot ? (
                    <>
                      <span className="font-medium text-slate-300">@{bot}</span> sent you a 6-digit code.
                    </>
                  ) : (
                    "Your bot sent you a 6-digit code."
                  )}{" "}
                  It is valid for 5 minutes.
                </p>
              </div>

              <input
                ref={codeRef}
                aria-label="6-digit code"
                inputMode="numeric"
                autoComplete="one-time-code"
                pattern="[0-9]*"
                maxLength={6}
                value={code}
                onChange={(e) => onCodeChange(e.target.value)}
                disabled={loading === "verify"}
                placeholder="000000"
                className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-3 text-center font-mono text-2xl tracking-[0.5em] text-white placeholder-slate-700 outline-none focus:border-sky-500/50 disabled:opacity-60"
              />

              <p className="h-4 text-center text-xs text-slate-500">
                {loading === "verify" ? "Checking..." : ""}
              </p>

              <div className="flex items-center justify-between text-xs">
                <button type="button" onClick={backToEmail} className="text-slate-500 hover:text-slate-300">
                  Use a different email
                </button>
                <button
                  type="button"
                  onClick={() => void sendTelegram()}
                  disabled={resendIn > 0 || loading !== null}
                  className="text-sky-400 hover:text-sky-300 disabled:text-slate-600"
                >
                  {resendIn > 0 ? `Resend in ${resendIn}s` : "Send a new code"}
                </button>
              </div>
            </div>

            {error && (
              <div role="alert" className="rounded-lg border border-rose-500/20 bg-rose-500/5 p-3 text-center">
                <p className="text-xs text-rose-400">{error}</p>
              </div>
            )}
          </div>
        )}

        {step === "magic-sent" && (
          <div className="rounded-xl border border-emerald-500/20 bg-emerald-500/5 p-6 text-center">
            <p className="text-sm font-medium text-emerald-400">Check your email</p>
            <p className="mt-2 text-xs text-slate-400">
              We sent a sign-in link to <span className="font-medium text-white">{cleanEmail}</span>. Click it to
              sign in. Tip: connect Telegram in Settings to sign in with a code next time.
            </p>
            <button onClick={backToEmail} className="mt-4 text-xs text-slate-500 hover:text-slate-300">
              Back
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
