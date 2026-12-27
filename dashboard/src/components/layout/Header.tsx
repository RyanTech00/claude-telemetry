import { useAttention } from "../../hooks/useVersions";
import { AttentionDot } from "../AttentionDot";
import { useMachineFilter } from "../../hooks/useMachineFilter";
import { useAuth } from "../../contexts/AuthContext";
import { IconLogout, IconMenu, IconMoon, IconServer, IconSun } from "../icons";
import { useTheme } from "../../lib/theme";

interface HeaderProps {
  title: string;
  onOpenMenu?: () => void;
}

export function Header({ title, onOpenMenu }: HeaderProps) {
  const { machinesLabel, dataLabel } = useAttention();
  const { machineId, setMachineId, machines } = useMachineFilter();
  const { user, logout } = useAuth();
  const initial = user?.email?.[0]?.toUpperCase() ?? "?";
  const { resolved, setTheme } = useTheme();

  return (
    <header className="sticky top-0 z-20 flex h-16 items-center justify-between gap-3 border-b border-white/[0.06] bg-slate-950/70 px-4 backdrop-blur-xl sm:px-6">
      <div className="flex min-w-0 items-center gap-3">
        {onOpenMenu && (
          <button
            onClick={onOpenMenu}
            aria-label="Open menu"
            className="relative rounded-lg p-2 text-slate-400 hover:bg-white/[0.05] hover:text-white lg:hidden"
          >
            <IconMenu size={18} />
            {machinesLabel || dataLabel ? <AttentionDot label={[machinesLabel, dataLabel].filter(Boolean).join(". ")} className="!absolute right-0.5 top-0.5" /> : null}
          </button>
        )}
        <h1 className="truncate text-base font-semibold tracking-tight text-white">{title}</h1>
      </div>
      <div className="flex items-center gap-2 sm:gap-3">
        <label className="relative flex items-center">
          <span className="pointer-events-none absolute left-2.5 text-slate-500">
            <IconServer size={14} />
          </span>
          <select
            value={machineId || ""}
            onChange={(e) => setMachineId(e.target.value || undefined)}
            aria-label="Filter by machine"
            className="appearance-none rounded-lg border border-white/[0.08] bg-white/[0.03] py-1.5 pl-8 pr-7 text-xs text-slate-200 outline-none transition-colors hover:border-white/[0.14] focus:border-sky-500/60"
          >
            <option value="">All machines</option>
            {machines.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
          <span className="pointer-events-none absolute right-2.5 text-[9px] text-slate-500">▼</span>
        </label>
        <button
          onClick={() => setTheme(resolved === "light" ? "dark" : "light")}
          aria-label={resolved === "light" ? "Switch to dark theme" : "Switch to light theme"}
          title={resolved === "light" ? "Dark theme" : "Light theme"}
          className="rounded-lg border border-white/[0.08] bg-white/[0.03] p-1.5 text-slate-400 transition-colors hover:border-white/[0.14] hover:text-amber-300"
        >
          {resolved === "light" ? <IconMoon size={15} /> : <IconSun size={15} />}
        </button>
        {user && (
          <div className="flex items-center gap-1 rounded-full border border-white/[0.08] bg-white/[0.03] py-1 pl-1 pr-1">
            <span
              title={user.email}
              className="flex h-6 w-6 items-center justify-center rounded-full bg-gradient-to-br from-sky-500 to-violet-500 text-[11px] font-semibold text-white"
            >
              {initial}
            </span>
            <span className="hidden max-w-[180px] truncate px-1.5 text-xs text-slate-400 md:inline">{user.email}</span>
            <button
              onClick={logout}
              aria-label="Logout"
              title="Logout"
              className="rounded-full p-1.5 text-slate-500 transition-colors hover:bg-white/[0.06] hover:text-rose-300"
            >
              <IconLogout size={14} />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
