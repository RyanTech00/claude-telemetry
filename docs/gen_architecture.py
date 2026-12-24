"""Generate docs/architecture.svg: python docs/gen_architecture.py docs/architecture.svg

Dark by default, light through prefers-color-scheme (GitHub follows the
reader's theme)."""
import sys

W, H = 960, 620
out: list[str] = []
a = out.append


def esc(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def text(x, y, s, cls="sub", anchor="start", extra=""):
    a(f'  <text class="{cls}" x="{x}" y="{y}" text-anchor="{anchor}"{extra}>{esc(s)}</text>')


def chip(x, y, w, s, tone="blue", h=24, mono=False, anchor_mid=True):
    a(f'  <rect class="chip-{tone}" x="{x}" y="{y}" width="{w}" height="{h}" rx="{h/2 if h<=24 else 8}"/>')
    cls = f"chip-t-{tone}" + (" mono" if mono else "")
    text(x + w / 2, y + h / 2 + 4, s, cls, "middle")


def panel(x, y, w, h, title, sub, icon_color):
    a(f'  <rect class="panel" x="{x}" y="{y}" width="{w}" height="{h}" rx="18"/>')
    a(f'  <circle cx="{x+26}" cy="{y+30}" r="5" fill="{icon_color}"/>')
    text(x + 40, y + 35, title, "title")
    text(x + 20, y + 56, sub, "sub")


def card(x, y, w, h, cls="card"):
    a(f'  <rect class="{cls}" x="{x}" y="{y}" width="{w}" height="{h}" rx="12"/>')


a(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" fill="none" role="img" aria-label="claude-telemetry architecture: a native agent on each PC sends Claude Code usage to the dashboard on Cloudflare Pages with its own key; only the dashboard reads and writes Supabase">')
a('''  <style>
    text { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif; }
    .mono { font-family: ui-monospace, SFMono-Regular, Consolas, 'Liberation Mono', monospace; }
    .title { font-size: 15px; font-weight: 650; fill: #e6edf3; }
    .h { font-size: 13px; font-weight: 600; fill: #e6edf3; }
    .sub { font-size: 11px; fill: #8b949e; }
    .row { font-size: 11.5px; fill: #c9d1d9; }
    .cap { font-size: 9.5px; font-weight: 600; letter-spacing: 0.08em; fill: #6e7681; }
    .lbl { font-size: 10px; font-weight: 600; }
    .panel { fill: #0d1117; stroke: #30363d; stroke-width: 1; }
    .card { fill: #161b22; stroke: #30363d; stroke-width: 1; }
    .agent { fill: #161b22; stroke: url(#rust); stroke-width: 1.6; }
    .bar { fill: #161b22; stroke: #30363d; stroke-width: 1; }
    .chip-blue { fill: #1f6feb1f; stroke: #1f6feb80; stroke-width: 0.8; }
    .chip-green { fill: #2386361f; stroke: #23863699; stroke-width: 0.8; }
    .chip-amber { fill: #bb80091f; stroke: #bb800999; stroke-width: 0.8; }
    .chip-purple { fill: #8957e51f; stroke: #8957e599; stroke-width: 0.8; }
    .chip-gray { fill: #6e76811a; stroke: #6e768166; stroke-width: 0.8; }
    .chip-orange { fill: #f0883e1f; stroke: #f0883e99; stroke-width: 0.8; }
    .mono { font-size: 10px !important; }
    .chip-t-blue { font-size: 10.5px; fill: #79c0ff; }
    .chip-t-green { font-size: 10.5px; fill: #56d364; }
    .chip-t-amber { font-size: 10.5px; fill: #e3b341; }
    .chip-t-purple { font-size: 10.5px; fill: #d2a8ff; }
    .chip-t-gray { font-size: 10.5px; fill: #8b949e; }
    .chip-t-orange { font-size: 10.5px; fill: #ffa657; }
    .dot-ok { fill: #3fb950; }
    .sep { stroke: #30363d; stroke-width: 1; }
    @media (prefers-color-scheme: light) {
      .title, .h { fill: #1f2328; }
      .row { fill: #31363c; }
      .sub { fill: #59636e; }
      .cap { fill: #818b98; }
      .panel { fill: #f6f8fa; stroke: #d1d9e0; }
      .card, .agent, .bar { fill: #ffffff; }
      .card, .bar, .sep { stroke: #d1d9e0; }
      .chip-t-blue { fill: #0969da; }
      .chip-t-green { fill: #1a7f37; }
      .chip-t-amber { fill: #9a6700; }
      .chip-t-purple { fill: #8250df; }
      .chip-t-gray { fill: #59636e; }
      .chip-t-orange { fill: #bc4c00; }
    }
  </style>
  <defs>
    <linearGradient id="rust" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#f0883e"/>
      <stop offset="1" stop-color="#bc8cff"/>
    </linearGradient>
    <marker id="ag" viewBox="0 0 10 10" refX="8.5" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M1 1L9 5L1 9" fill="none" stroke="#3fb950" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </marker>
    <marker id="aa" viewBox="0 0 10 10" refX="8.5" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M1 1L9 5L1 9" fill="none" stroke="#d29922" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </marker>
    <marker id="ap" viewBox="0 0 10 10" refX="8.5" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M1 1L9 5L1 9" fill="none" stroke="#bc8cff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </marker>
    <marker id="ab" viewBox="0 0 10 10" refX="8.5" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M1 1L9 5L1 9" fill="none" stroke="#58a6ff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
    </marker>
  </defs>
''')

TOP, PH = 16, 536

# ── Column 1: each PC ──────────────────────────────────────────────
X1, W1 = 16, 292
panel(X1, TOP, W1, PH, "Each PC", "Windows · macOS · Linux — one agent per machine", "#3fb950")

cx, cw = X1 + 18, W1 - 36
card(cx, 88, cw, 104)
text(cx + 16, 112, "Claude Code", "h")
chip(cx + 16, 124, cw - 32, "~/.claude/projects/*.jsonl", "gray", mono=True)
bw = (cw - 32 - 16) / 3
for i, (s, t) in enumerate((("hooks", "blue"), ("status line", "amber"), ("MCP", "purple"))):
    chip(cx + 16 + i * (bw + 8), 156, bw, s, t)

# arrow: Claude Code -> agent
a(f'  <line x1="{cx + cw/2}" y1="196" x2="{cx + cw/2}" y2="222" stroke="#3fb950" stroke-width="1.5" marker-end="url(#ag)"/>')
text(cx + cw / 2 + 10, 213, "logs + events", "sub")

card(cx, 228, cw, 252, "agent")
text(cx + 16, 254, "cc-telemetry agent", "h")
chip(cx + cw - 98, 240, 82, "Rust · ~3 MB", "orange", h=20)
rows = [
    "Parses and prices the logs itself",
    "Same numbers as ccusage",
    "Syncs after every answer (hooks)",
    "Daemon as backup, every 60 min",
    "Plan limits as the Claude app shows them",
    "Updates itself (dashboard or Telegram)",
    "MCP server for Claude Code (12 tools)",
]
for i, r in enumerate(rows):
    y = 284 + i * 22
    a(f'  <circle cx="{cx + 22}" cy="{y - 4}" r="2.6" fill="url(#rust)"/>')
    text(cx + 32, y, r, "row")

# install
a(f'  <line x1="{cx + 16}" y1="438" x2="{cx + cw - 16}" y2="438" class="sep"/>')
text(cx + 16, 460, "Install: pip · cargo · one-line script", "sub")

# fleet
fw = (cw - 3 * 8) / 4
for i, s in enumerate(("PC 1", "PC 2", "PC 3", "PC N")):
    x = cx + i * (fw + 8)
    a(f'  <rect class="card" x="{x}" y="496" width="{fw}" height="28" rx="8"/>')
    col = "#3fb950" if i < 2 else ("#58a6ff" if i == 2 else "#6e7681")
    a(f'  <circle cx="{x + 14}" cy="510" r="4" fill="{col}"/>')
    text(x + 24, 514, s, "row")

# ── Column 3: Supabase ─────────────────────────────────────────────
X2, W2 = 692, 252
panel(X2, TOP, W2, PH, "Supabase", "PostgreSQL · free tier", "#3ecf8e")
gx = X2 + 20
cwid = (W2 - 40 - 8) / 2


def group(y, cap, names, tone):
    """Two chips per row; a long name takes the whole row."""
    text(gx, y, cap, "cap")
    row, col = 0, 0
    for n in names:
        wide = len(n) > 16
        if wide and col:
            row, col = row + 1, 0
        w = 2 * cwid + 8 if wide else cwid
        chip(gx + col * (cwid + 8), y + 8 + row * 28, w, n, tone, mono=not n.startswith("+"))
        col += 2 if wide else 1
        if col >= 2:
            row, col = row + 1, 0
    return y + 8 + (row + (1 if col else 0)) * 28


y = group(98, "USAGE", ["daily_usage", "sessions", "blocks", "effort_usage"], "blue")
y = group(y + 16, "LIMITS", ["rate_limits", "stats_extra"], "amber")
y = group(y + 16, "FLEET", ["machines", "sync_log", "agent_updates", "machine_owners"], "green")
y = group(y + 16, "ACCOUNTS", ["users", "user_preferences", "notification_history", "retention_settings"], "purple")

tags = [("RLS", "green"), ("Auth", "amber"), ("RPC", "blue")]
tx = gx
for s, t in tags:
    w = 14 + len(s) * 6.6
    chip(tx, 446, w, s, t, h=22)
    tx += w + 8
text(gx, 494, "Both sign-ins end in a Supabase session", "sub")
text(gx, 512, "Migrations applied from the dashboard", "sub")
text(gx, 530, "A retention policy keeps it in the free tier", "sub")

# ── Column 2: Cloudflare ───────────────────────────────────────────
X3, W3 = 368, 264
panel(X3, TOP, W3, PH, "Cloudflare Pages", "Static site + Functions · free", "#f38020")
kx, kw = X3 + 18, W3 - 36

card(kx, 88, kw, 96)
text(kx + 16, 112, "Pages Functions", "h")
text(kx + 16, 132, "Checks each machine's key", "sub")
text(kx + 16, 150, "Alerts and retention, asked by agents", "sub")
text(kx + 16, 168, "Telegram bot: login codes, buttons", "sub")

a(f'  <line x1="{kx + kw/2}" y1="214" x2="{kx + kw/2}" y2="188" stroke="#58a6ff" stroke-width="1.5" marker-end="url(#ab)"/>')
text(kx + kw / 2 + 10, 205, "fetch /api", "sub")

card(kx, 218, kw, 166)
text(kx + 16, 242, "React dashboard", "h")
text(kx + 16, 260, "Recharts · Tailwind · light and dark", "sub")
pages = ["Overview", "Daily", "Sessions", "Projects", "Models", "Blocks",
         "Limits", "Insights", "Machines", "Deploy", "Settings"]
pw = (kw - 32 - 12) / 3
for i, p in enumerate(pages):
    col, row = i % 3, i // 3
    chip(kx + 16 + col * (pw + 6), 272 + row * 26, pw, p, "gray", h=21)

card(kx, 396, kw, 62)
text(kx + 16, 418, "Sign in", "h")
text(kx + 70, 418, "no passwords", "sub")
nx = kx + 16
for s_, t in (("Telegram code", "blue"), ("email link", "gray")):
    w = 22 + len(s_) * 6.2
    chip(nx, 428, w, s_, t, h=20)
    nx += w + 6

card(kx, 470, kw, 62)
text(kx + 16, 492, "Alerts", "h")
text(kx + 64, 492, "budgets · limits · releases", "sub")
nx = kx + 16
for s_, t in (("Telegram", "blue"), ("Discord", "purple"), ("Slack", "green")):
    w = 18 + len(s_) * 6.2
    chip(nx, 502, w, s_, t, h=20)
    nx += w + 6

# ── Arrows between columns ─────────────────────────────────────────
ax1 = X1 + W1 - 18      # agent card right edge
bx = X3 + 18            # Pages Functions card
a(f'  <path d="M{ax1} 300 C {ax1 + 40} 300, {bx - 44} 160, {bx - 3} 160" stroke="#3fb950" stroke-width="1.6" marker-end="url(#ag)"/>')
text((ax1 + bx) / 2, 322, "HTTPS", "lbl", "middle", ' fill="#3fb950"')
text((ax1 + bx) / 2, 335, "own key", "lbl", "middle", ' fill="#3fb950"')

# MCP reads through the dashboard too (dashed)
a(f'  <path d="M{bx} 118 C {bx - 30} 118, {ax1 + 34} 168, {ax1 + 4} 168" stroke="#bc8cff" stroke-width="1.4" stroke-dasharray="4 3" marker-end="url(#ap)"/>')
text((ax1 + bx) / 2, 97, "MCP", "lbl", "middle", ' fill="#bc8cff"')
text((ax1 + bx) / 2, 110, "12 tools", "lbl", "middle", ' fill="#bc8cff"')

# Functions <-> Supabase
fx = X3 + W3 - 18
sx = X2 + 14
a(f'  <line x1="{fx + 4}" y1="127" x2="{sx}" y2="127" stroke="#d29922" stroke-width="1.6" marker-start="url(#aa)" marker-end="url(#aa)"/>')
text((fx + sx) / 2 + 2, 118, "service key", "lbl", "middle", ' fill="#d29922"')
text((fx + sx) / 2 + 2, 145, "server-side", "lbl", "middle", ' fill="#d29922"')

# Sign in -> Supabase Auth (a session from the admin API or the email link)
a(f'  <path d="M{fx} 427 C {fx + 34} 427, {sx - 30} 457, {sx} 457" stroke="#d29922" stroke-width="1.4" stroke-dasharray="4 3" marker-end="url(#aa)"/>')
text((fx + sx) / 2 + 6, 420, "session", "lbl", "middle", ' fill="#d29922"')

# ── Bottom bar ─────────────────────────────────────────────────────
a(f'  <rect class="bar" x="16" y="{TOP + PH + 18}" width="{W - 32}" height="34" rx="10"/>')
text(W / 2, TOP + PH + 39, "One native binary per PC  ·  one key per PC  ·  zero keys in the browser", "sub", "middle")
a("</svg>")

open(sys.argv[1], "w", encoding="utf-8", newline="\n").write("\n".join(out) + "\n")
