import type { ComponentType } from "react";
import { summarize, useAttention, useVersions } from "../../hooks/useVersions";
import { AttentionDot } from "../AttentionDot";
import {
  IconBulb,
  IconCalendar,
  IconChip,
  IconFolder,
  IconList,
  IconMonitor,
  IconOverview,
  IconRocket,
  IconSettings,
  IconTimer,
  IconActivity,
} from "../icons";

interface SidebarProps {
  activePage: string;
  onNavigate: (page: string) => void;
  alertCount?: number;
}

type NavItem = { id: string; label: string; icon: ComponentType<{ size?: number }> };

const NAV_GROUPS: Array<{ label: string; items: NavItem[] }> = [
  {
    label: "Analytics",
    items: [
      { id: "overview", label: "Overview", icon: IconOverview },
      { id: "daily", label: "Daily", icon: IconCalendar },
      { id: "blocks", label: "Blocks", icon: IconTimer },
      { id: "limits", label: "Limits", icon: IconActivity },
      { id: "projects", label: "Projects", icon: IconFolder },
      { id: "models", label: "Models", icon: IconChip },
      { id: "sessions", label: "Sessions", icon: IconList },
      { id: "insights", label: "Insights", icon: IconBulb },
    ],
  },
  {
    label: "Fleet",
    items: [
      { id: "machines", label: "Machines", icon: IconMonitor },
      { id: "deploy", label: "Deploy", icon: IconRocket },
    ],
  },
  {
    label: "Account",
    items: [{ id: "settings", label: "Settings", icon: IconSettings }],
  },
];

export const APP_VERSION = __APP_VERSION__;

/** "v0.4.0 · up to date" in green, or the new version in amber (links to Settings). */
function VersionLine() {
  const info = useVersions();
  const s = info && summarize(info);
  const latest = info?.latest?.version;
  if (!s || !latest) return <p className="text-[10px] text-slate-500">v{APP_VERSION}</p>;
  return (
    <a
      href="#settings/machines"
      title={s.outdated ? "Something is out of date. Open Settings → Machines & versions." : "Dashboard, database and agents are up to date."}
      className="flex items-center gap-1 text-[10px] text-slate-500 hover:text-slate-300"
    >
      <span className={`h-1.5 w-1.5 rounded-full ${s.outdated ? "bg-amber-400" : "bg-emerald-400"}`} />
      v{APP_VERSION}
      <span className={s.outdated ? "text-amber-300" : "text-emerald-400/80"}>· {s.outdated ? `${latest} available` : "up to date"}</span>
    </a>
  );
}

export function Brand() {
  return (
    <div className="flex items-center gap-2.5">
      <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-gradient-to-br from-sky-500/20 to-violet-500/20 ring-1 ring-inset ring-white/10">
        <img src="/favicon.svg" alt="" className="h-5 w-5" />
      </div>
      <div className="leading-tight">
        <p className="text-sm font-semibold tracking-tight text-white">Claude Telemetry</p>
        <VersionLine />
      </div>
    </div>
  );
}

/** The navigation list, shared by the desktop sidebar and the mobile drawer. */
export function NavList({ activePage, onNavigate, alertCount = 0 }: SidebarProps) {
  const { machinesLabel, dataLabel } = useAttention();
  const settingsLabel = [machinesLabel, dataLabel].filter(Boolean).join(". ");
  return (
    <nav className="flex-1 space-y-5 overflow-y-auto px-3 py-4" aria-label="Main">
      {NAV_GROUPS.map((group) => (
        <div key={group.label}>
          <p className="mb-1.5 px-3 text-[10px] font-semibold uppercase tracking-[0.12em] text-slate-600">
            {group.label}
          </p>
          <div className="space-y-0.5">
            {group.items.map(({ id, label, icon: Icon }) => {
              const active = activePage === id;
              return (
                <button
                  key={id}
                  onClick={() => onNavigate(id)}
                  aria-current={active ? "page" : undefined}
                  className={`group relative flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-150 ${
                    active
                      ? "bg-white/[0.07] text-white shadow-[inset_0_1px_0_0_rgba(255,255,255,0.05)]"
                      : "text-slate-400 hover:bg-white/[0.04] hover:text-slate-100"
                  }`}
                >
                  {active && (
                    <span className="absolute left-0 top-1/2 h-5 w-[3px] -translate-y-1/2 rounded-r-full bg-gradient-to-b from-sky-400 to-violet-500" />
                  )}
                  <span className={active ? "text-sky-300" : "text-slate-500 group-hover:text-slate-300"}>
                    <Icon size={16} />
                  </span>
                  <span className="flex-1 text-left">{label}</span>
                  {id === "insights" && alertCount > 0 && (
                    <span className="flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-rose-500/90 px-1 text-[10px] font-semibold text-white">
                      {alertCount}
                    </span>
                  )}
                  {id === "settings" && settingsLabel && <AttentionDot label={settingsLabel} className="mr-1" />}
                </button>
              );
            })}
          </div>
        </div>
      ))}
    </nav>
  );
}

export function Sidebar(props: SidebarProps) {
  return (
    <aside className="hidden w-60 flex-shrink-0 border-r border-white/[0.06] bg-slate-950/60 backdrop-blur lg:flex lg:flex-col">
      <div className="flex h-16 items-center border-b border-white/[0.06] px-5">
        <Brand />
      </div>
      <NavList {...props} />
      <div className="border-t border-white/[0.06] px-5 py-3 text-[10px] text-slate-600">
        Open source ·{" "}
        <a
          href="https://github.com/RyanTech00/claude-telemetry"
          target="_blank"
          rel="noreferrer"
          className="text-slate-500 hover:text-slate-300"
        >
          GitHub
        </a>
      </div>
    </aside>
  );
}
