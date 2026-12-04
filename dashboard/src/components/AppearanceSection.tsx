import { useTheme, type ThemeChoice } from "../lib/theme";
import { IconMonitor, IconMoon, IconSun } from "./icons";

const OPTIONS: Array<{ value: ThemeChoice; label: string; hint: string; icon: JSX.Element }> = [
  { value: "dark", label: "Dark", hint: "Easy on the eyes at night", icon: <IconMoon size={14} /> },
  { value: "light", label: "Light", hint: "Bright rooms and daylight", icon: <IconSun size={14} /> },
  { value: "system", label: "System", hint: "Follow your device setting", icon: <IconMonitor size={14} /> },
];

/** Small fake dashboard drawn in the colours of each theme. */
function Preview({ value }: { value: ThemeChoice }) {
  const dark = { bg: "#020617", side: "#0b1220", card: "#111a2e", line: "#1e293b", text: "#cbd5e1" };
  const light = { bg: "#f4f6fa", side: "#ffffff", card: "#ffffff", line: "#e2e8f0", text: "#334155" };
  const half = (p: typeof dark) => (
    <div className="flex h-full w-full" style={{ backgroundColor: p.bg }}>
      <div className="w-1/4 space-y-1 p-1.5" style={{ backgroundColor: p.side, borderRight: `1px solid ${p.line}` }}>
        <div className="h-1 w-3/4 rounded-full" style={{ backgroundColor: p.text, opacity: 0.6 }} />
        <div className="h-1 w-1/2 rounded-full" style={{ backgroundColor: p.text, opacity: 0.3 }} />
        <div className="h-1 w-2/3 rounded-full" style={{ backgroundColor: p.text, opacity: 0.3 }} />
      </div>
      <div className="flex-1 space-y-1.5 p-1.5">
        <div className="flex gap-1">
          {[0, 1, 2].map((i) => (
            <div key={i} className="h-3 flex-1 rounded" style={{ backgroundColor: p.card, border: `1px solid ${p.line}` }} />
          ))}
        </div>
        <div className="flex h-7 items-end gap-0.5 rounded p-1" style={{ backgroundColor: p.card, border: `1px solid ${p.line}` }}>
          {[40, 70, 55, 90, 65, 80].map((h, i) => (
            <div key={i} className="flex-1 rounded-sm bg-sky-400" style={{ height: `${h}%` }} />
          ))}
        </div>
      </div>
    </div>
  );
  if (value === "system") {
    return (
      <div className="relative h-full w-full">
        <div className="absolute inset-0">{half(dark)}</div>
        <div className="absolute inset-0" style={{ clipPath: "polygon(55% 0, 100% 0, 100% 100%, 45% 100%)" }}>
          {half(light)}
        </div>
      </div>
    );
  }
  return half(value === "dark" ? dark : light);
}

export function AppearanceSection() {
  const { choice, setTheme } = useTheme();
  return (
    <div className="card p-4">
      <h3 className="text-sm font-medium">Appearance</h3>
      <p className="mb-3 mt-0.5 text-xs text-slate-500">Saved in this browser. You can also switch from the sun/moon button at the top.</p>
      <div className="grid gap-3 sm:grid-cols-3" role="radiogroup" aria-label="Theme">
        {OPTIONS.map((o) => {
          const active = choice === o.value;
          return (
            <button
              key={o.value}
              role="radio"
              aria-checked={active}
              onClick={() => setTheme(o.value)}
              className={`group overflow-hidden rounded-xl border text-left transition ${
                active ? "border-sky-500/70 ring-2 ring-sky-500/30" : "border-white/[0.08] hover:border-white/[0.16]"
              }`}
            >
              <div className="h-20 overflow-hidden border-b border-white/[0.06]">
                <Preview value={o.value} />
              </div>
              <div className="flex items-center gap-2 px-3 py-2">
                <span className={active ? "text-sky-400" : "text-slate-400"}>{o.icon}</span>
                <span className="text-xs font-medium text-slate-200">{o.label}</span>
                {active && <span className="ml-auto h-2 w-2 rounded-full bg-sky-400" />}
              </div>
              <p className="px-3 pb-2.5 text-[11px] text-slate-500">{o.hint}</p>
            </button>
          );
        })}
      </div>
    </div>
  );
}
