import { useState } from "react";
import { useAuth } from "../contexts/AuthContext";

export function ResetPassword() {
  const { resetPassword, clearRecovery } = useAuth();
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [complete, setComplete] = useState(false);

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);

    if (password.length < 6) {
      setError("Password must be at least 6 characters.");
      return;
    }
    if (password !== confirmation) {
      setError("Passwords do not match.");
      return;
    }

    setLoading(true);
    const result = await resetPassword(password);
    setLoading(false);

    if (result.success) {
      setComplete(true);
      return;
    }
    setError(result.error || "Unable to reset your password.");
  };

  return (
    <div className="flex min-h-screen items-center justify-center bg-slate-950 p-4">
      <div className="w-full max-w-sm space-y-6">
        <div className="flex flex-col items-center gap-3">
          <img src="/favicon.svg" alt="Logo" className="h-12 w-12" />
          <h1 className="text-xl font-semibold text-white">Claude Tracker</h1>
          <p className="text-xs text-slate-500">
            {complete ? "Password updated" : "Choose a new password"}
          </p>
        </div>

        {complete ? (
          <div className="space-y-4 rounded-xl border border-white/[0.06] bg-white/[0.02] p-5 text-center">
            <p className="text-sm text-emerald-400">
              Your password has been reset successfully.
            </p>
            <button
              type="button"
              onClick={clearRecovery}
              className="w-full rounded-lg bg-sky-500 py-2.5 text-sm font-medium text-white transition-colors hover:bg-sky-600"
            >
              Continue to Sign In
            </button>
          </div>
        ) : (
          <form onSubmit={handleSubmit} className="space-y-4">
            <div className="space-y-4 rounded-xl border border-white/[0.06] bg-white/[0.02] p-5">
              <div>
                <label
                  htmlFor="new-password"
                  className="mb-1.5 block text-xs font-medium text-slate-400"
                >
                  New password
                </label>
                <input
                  id="new-password"
                  type="password"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  autoComplete="new-password"
                  required
                  autoFocus
                  className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-sm text-white outline-none placeholder:text-slate-600 focus:border-sky-500/50"
                />
              </div>

              <div>
                <label
                  htmlFor="confirm-password"
                  className="mb-1.5 block text-xs font-medium text-slate-400"
                >
                  Confirm password
                </label>
                <input
                  id="confirm-password"
                  type="password"
                  value={confirmation}
                  onChange={(event) => setConfirmation(event.target.value)}
                  autoComplete="new-password"
                  required
                  className="w-full rounded-lg border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-sm text-white outline-none placeholder:text-slate-600 focus:border-sky-500/50"
                />
              </div>

              <button
                type="submit"
                disabled={loading || !password || !confirmation}
                className="w-full rounded-lg bg-sky-500 py-2.5 text-sm font-medium text-white transition-colors hover:bg-sky-600 disabled:opacity-50"
              >
                {loading ? "Updating password..." : "Update Password"}
              </button>
            </div>

            {error && (
              <div className="rounded-lg border border-rose-500/20 bg-rose-500/5 p-3 text-center">
                <p className="text-xs text-rose-400">{error}</p>
              </div>
            )}
          </form>
        )}
      </div>
    </div>
  );
}
