<div align="center">

<img src="docs/logo.svg" alt="Logo" width="95">

# claude-telemetry

<img src="docs/screenshot-overview.png" alt="Dashboard Overview" width="800">

**Centralized Claude Code usage tracking across multiple PCs**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Agent-Rust-dea584.svg)](https://www.rust-lang.org)
[![React 18](https://img.shields.io/badge/React-18-61dafb.svg)](https://react.dev)
[![Ask DeepWiki](https://img.shields.io/badge/Ask-DeepWiki-1f6feb.svg)](https://deepwiki.com/RyanTech00/claude-telemetry)
[![Cloudflare Pages](https://img.shields.io/badge/Cloudflare-Pages-f38020.svg)](https://pages.cloudflare.com)
[![PyPI version](https://img.shields.io/pypi/v/cc-telemetry.svg?cacheSeconds=3600)](https://pypi.org/project/cc-telemetry/)

</div>

---

## What is this?

CLI tools like [ccusage](https://github.com/ryoppippi/ccusage) and ccost are single-machine. If you use Claude Code across multiple PCs, you have no unified view of your total spending.

**claude-telemetry** solves this with an Elastic/Wazuh-style architecture: a lightweight native agent on each PC (one ~3 MB binary, no Python or Node.js) sends its usage to your dashboard with its own key, a central Supabase database stores it, and the React dashboard shows everything aggregated with filters by machine, project, model, and time period.

The agent reads Claude Code's JSONL logs itself and prices them with the same rules as [ccusage](https://github.com/ryoppippi/ccusage) (deduplication, LiteLLM prices, long-context and fast-mode rates), so its numbers match ccusage's without running it. It syncs after every Claude Code answer through hooks, with the daemon as a backup.

## Features

- Multi-PC aggregation with per-machine tracking
- Auto-sync daemon (Elastic/Wazuh style agent)
- Dark-mode dashboard with interactive charts (Recharts)
- **5-hour windows** with the real limit from Claude, the pace and what each window cost, per PC
- **Plan vs API cost comparison** (your plan is detected from Claude, nothing to pick; or enter your own price)
- **Plan limits from Claude** (5-hour session, weekly, per model), kept up to date every few minutes and refreshed in place on open pages
- **Usage pace calculator** with trend detection
- **Project budget tracker** with alerts at 90%/100%
- **Weekly usage reports** with daily/weekly toggle
- Cross-machine usage pace comparison
- Model mix analysis (Opus/Sonnet/Haiku breakdown)
- Reasoning effort breakdown (low → max) per model and per machine, read directly from Claude Code transcripts
- Sign in with a code from the dashboard's Telegram bot, or a Supabase magic link; let other people in from Settings
- **A key for each machine** that only opens that machine's data; replace it from Settings if you lose a computer
- Cloudflare Workers proxy: the Supabase service key never leaves the server
- Add a computer with one command from the Deploy page (script, cargo or pip)
- Statusline auto-setup for rate limit tracking
- Export data as CSV/JSON
- **Native agent** — one small binary per OS that reads and prices the logs itself, with the same results as ccusage
- **Real-time hooks** — instant sync on session end (SessionEnd + Stop hooks)
- **MCP server** with 12 tools — query usage data directly from Claude Code
- **Insights** — trend analysis, anomaly detection, cost forecasting, period comparison
- **Ask Claude about your usage** in the dashboard: Claude Code on a computer you choose answers with your own plan, next to charts of the stored figures. It gets no tools and no files
- **Weekly limit advice** — a warning when this week's pace won't last until the reset, with the machine working at high effort and the model to swap
- **Notifications** — Telegram (one bot per dashboard: the owner pastes its token in Settings, everybody else presses a button and Start; each account's alerts and sign-in codes only go to its own chat) or Discord/Slack/JSON webhooks, for project budgets and plan limits at 90% and 100%, plan limits that stopped updating (an expired Claude login), plan renewals and new releases (on Telegram with a button that updates your agents). Each alert goes out once per channel, in your time zone, with a link to the right page; the Telegram bot also answers `/status`, `/limits`, `/today` and `/mute 2h`
- **Every Claude model** — families and versions (Opus, Sonnet, Haiku, Fable, and future ones) are detected from your data
- **Light and dark theme** — or follow the system setting
- **Setup wizard** (`cc-telemetry setup`) — one command configures hooks, MCP, statusline, daemon
- **Doctor** (`cc-telemetry doctor`) — 13-point health check for all components
- **Data retention policy** — daily cleanup keeps the database inside the Supabase free tier, with storage usage in Settings

## Quick Start

### Step 1 — Supabase (free tier)

1. Create account at [supabase.com](https://supabase.com)
2. New Project — choose name and region
3. SQL Editor — paste and run each migration in order:
   1. [`supabase/migrations/001_initial_schema.sql`](supabase/migrations/001_initial_schema.sql)
   2. [`supabase/migrations/002_stats_extra_unique.sql`](supabase/migrations/002_stats_extra_unique.sql)
   3. [`supabase/migrations/003_user_preferences.sql`](supabase/migrations/003_user_preferences.sql)
   4. [`supabase/migrations/004_blocks.sql`](supabase/migrations/004_blocks.sql)
   5. [`supabase/migrations/005_notifications.sql`](supabase/migrations/005_notifications.sql)
   6. [`supabase/migrations/006_effort_usage.sql`](supabase/migrations/006_effort_usage.sql)
   7. [`supabase/migrations/007_retention_and_fixes.sql`](supabase/migrations/007_retention_and_fixes.sql)
   8. [`supabase/migrations/008_plan_usage.sql`](supabase/migrations/008_plan_usage.sql)
   9. [`supabase/migrations/009_versions_and_updates.sql`](supabase/migrations/009_versions_and_updates.sql)
   10. [`supabase/migrations/010_app_settings.sql`](supabase/migrations/010_app_settings.sql)
   11. [`supabase/migrations/011_machine_keys.sql`](supabase/migrations/011_machine_keys.sql)
   12. [`supabase/migrations/012_insights_chat.sql`](supabase/migrations/012_insights_chat.sql)

   Or skip this step: once the dashboard is up and you've signed in, *Settings → Data* applies them for you with a Supabase access token (it also does this on every future upgrade).
4. Authentication > URL Configuration:
   - **Site URL:** `https://your-app.pages.dev`
   - **Redirect URLs:** add same URL
5. Settings > API — copy **Project URL** and **service_role key**

### Step 2 — Dashboard (Cloudflare Pages)

```bash
git clone https://github.com/RyanTech00/claude-telemetry.git
cd claude-telemetry/dashboard
npm install
npx wrangler pages project create claude-telemetry
npx wrangler pages secret put SUPABASE_URL        # paste Project URL
npx wrangler pages secret put SUPABASE_SERVICE_KEY # paste service_role key
npx wrangler pages secret put ALLOWED_EMAILS       # e.g. "you@email.com,friend@email.com"
npx wrangler pages secret put CRON_SECRET          # random string, for an external scheduler (optional from 0.5.1)
# Optional, for forks: follow your own releases (default RyanTech00/claude-telemetry)
# npx wrangler pages secret put GITHUB_REPO        # e.g. "you/claude-telemetry"
# Optional: a GitHub token with no scopes, so release checks never hit the anonymous API limit
# npx wrangler pages secret put GITHUB_TOKEN
npm run build
npx wrangler pages deploy dist
```

### Step 3 — Agent (each PC)

Open **Deploy** in your dashboard, name the computer and press **Add machine**. It gives you one command to paste there: it installs the agent (a small native program, no Python or Node.js needed), sets up the hooks, MCP server, status line and daemon, and checks it all. The page says when the computer has connected.

```powershell
# What it looks like on Windows; on Linux and macOS it is a curl line
$env:CC_TELEMETRY_SETUP='<setup code>'; irm https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.ps1 | iex
```

Prefer cargo or pip? Deploy has those too (`cargo install cc-telemetry`, `pip install cc-telemetry`). To check a computer later: `cc-telemetry doctor`.

<details>
<summary>Alternative: install from source</summary>

```bash
git clone https://github.com/RyanTech00/claude-telemetry.git
cd claude-telemetry/agent-rs
cargo install --path .
cc-telemetry setup
```
</details>

Coming from the Python agent (0.4.x)? `pip install -U cc-telemetry` installs the native one, and `cc-telemetry migrate` points the service, hooks, status line and MCP server at it (it also runs by itself the first time).

## Screenshots

Sample data.

| Plan limits | 5-hour windows |
|---|---|
| ![Plan limits from Claude](docs/screenshot-limits.png) | ![The current 5-hour window on each PC](docs/screenshot-blocks.png) |
| **Machines, keys and versions** | **Alerts** |
| ![Settings: each machine's key and the versions](docs/screenshot-machines.png) | ![Settings: alerts and where to send them](docs/screenshot-alerts.png) |
| **Insights** | **Ask Claude about your usage** |
| ![Insights: trends, forecast and recommendations](docs/screenshot-insights.png) | ![A question answered with a chart of the stored figures](docs/screenshot-chat.png) |

## Architecture

![Architecture](docs/architecture.svg)

## Dashboard Pages

| Page | Description |
|---|---|
| **Overview** | Total cost, daily chart, model pie, machine cards, plan savings, rate limits |
| **Daily** | Stacked area chart with daily/weekly toggle, top 10 days, hour heatmap |
| **Blocks** | The 5-hour and weekly limits, whether the week will last, the current window on each PC |
| **Limits** | Plan limits over time, weekly pace, subscription and renewal |
| **Projects** | Cost by project, pie distribution, budget progress bars, full table |
| **Models** | Opus/Sonnet/Haiku breakdown, mix over time, savings alert |
| **Machines** | Per-machine cards, comparison chart, daily pace, status badges |
| **Deploy** | Registers a new machine, gives the one command to run on it and says when it has connected |
| **Sessions** | Paginated table with sorting, filters by machine/project/type |
| **Insights** | A chat about your usage, trends, forecast, unusual days, what changed, recommendations |
| **Settings** | General, Alerts, Budgets, Machines & versions (keys, updates), Data (database updates, retention, export) |

## CLI Reference

**Setup**

| Command | Description |
|---|---|
| `cc-telemetry setup` | Setup wizard — configure everything in one command |
| `cc-telemetry doctor` | Health check — verify all components |
| `cc-telemetry setup-hooks` | Configure real-time sync hooks |
| `cc-telemetry setup-mcp` | Register MCP server with Claude Code |
| `cc-telemetry setup-statusline` | Configure rate limit tracking |

**Operation**

| Command | Description |
|---|---|
| `cc-telemetry sync` | Manual sync |
| `cc-telemetry sync --verbose` | Sync with detailed output |
| `cc-telemetry sync --force` | Re-sync all data |
| `cc-telemetry status` | Show config and last sync |
| `cc-telemetry local --daily` | View local data without syncing |

**Service**

| Command | Description |
|---|---|
| `cc-telemetry daemon` | Run auto-sync in foreground |
| `cc-telemetry install-service` | Install as system service |
| `cc-telemetry uninstall-service` | Remove system service |
| `cc-telemetry service-status` | Check daemon status |

**Cleanup**

| Command | Description |
|---|---|
| `cc-telemetry uninstall` | Remove agent config from this machine |

## Security

- **Dashboard access**: only the owners, listed in `ALLOWED_EMAILS`, and the emails an owner adds in *Settings → General* can sign in and use the API; every `/api` call checks it. Only the owners can set up the Telegram bot, give a machine a new key or let it read all machines, change who signs in, update the database and use the chat. Without `ALLOWED_EMAILS` nobody gets in (it fails closed). Set the owners via:
  ```bash
  npx wrangler pages secret put ALLOWED_EMAILS
  # value: "you@email.com" or "you@email.com,teammate@email.com"
  ```
- **Supabase sign-ups**: turn off *Authentication → Sign In / Providers → Allow new users to sign up*. The dashboard creates the accounts it needs for allowed emails itself.
- **API proxy**: All Supabase keys are server-side only (Cloudflare Pages Functions). Zero secrets in the browser bundle, and the browser gets a strict Content-Security-Policy.
- **Agents**: each machine sends its data to the dashboard with its own key, which only opens that machine's data; the service key stays on the server. A new key (*Settings → Machines & versions*) shuts the old one out at once. The key is kept in `~/.claude-telemetry/config.json`, readable only by you, and setup reads it from `CC_TELEMETRY_MACHINE_KEY` so it stays out of the process list. Agents before 0.6 hold the service key instead; after updating they move over by themselves. Then replace the service key in Supabase (and in the dashboard's secrets), so old copies stop working.
- **Database**: Row-Level Security on every table, and the `anon` / `authenticated` roles have no access at all; only the service key reads or writes.
- **Reporting a problem**: see [SECURITY.md](SECURITY.md).

## Uninstall

To completely remove claude-telemetry from all services:

**Step 1 — Remove agent (each PC)**

```bash
# Stop and remove the service
cc-telemetry uninstall-service

# Remove config and data
cc-telemetry uninstall

# Or manually:
# Windows: rd /s /q %USERPROFILE%\.claude-telemetry
# Linux/macOS: rm -rf ~/.claude-telemetry

# Remove the binary, the way you installed it
pip uninstall cc-telemetry        # pip
cargo uninstall cc-telemetry      # cargo
# install script: it lives in ~/.claude-telemetry/bin, removed with the folder above
```

**Step 2 — Delete Cloudflare Pages**

```bash
npx wrangler pages project delete claude-telemetry
# Or: Cloudflare Dashboard > Workers & Pages > claude-telemetry > Settings > Delete project
```

**Step 3 — Delete Supabase project**

Supabase Dashboard > Project Settings > General > Delete project.
This permanently deletes all data.

After these 3 steps, nothing remains — no data, no services, no secrets.

## Tech Stack

| Component | Technology | Hosting |
|---|---|---|
| Agent | Rust, one native binary per OS (no Python or Node.js) | Local (each PC) |
| Dashboard | React 18, Vite, TailwindCSS, Recharts | Cloudflare Pages |
| Database | PostgreSQL | Supabase (free tier) |
| Auth | Telegram code or magic link | Supabase Auth |
| API Proxy | Pages Functions | Cloudflare Workers |

## Contributors

Thank you to everyone who made claude-telemetry better:

| | Contributor | Contribution | Version |
|---|---|---|---|
| <img src="https://github.com/simoosh.png?size=80" width="40" height="40" alt="simoosh" /> | [@simoosh](https://github.com/simoosh) | Reasoning effort tracking per model and per machine ([#6](https://github.com/RyanTech00/claude-telemetry/pull/6)) | v0.4.0 |

Want to be on this list? See [CONTRIBUTING.md](CONTRIBUTING.md). Every merged pull request is credited here, in the release notes and on the [docs site](https://claude-telemetry.ryanbarbosa.com/contributors).

## Support

If this tool saved you from rate limit blindness, consider buying me a coffee:

[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/ryanbarbosa)

Or just star the repo — it helps a lot!

## Star History

<a href="https://www.star-history.com/?repos=RyanTech00%2Fclaude-telemetry&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=RyanTech00/claude-telemetry&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=RyanTech00/claude-telemetry&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=RyanTech00/claude-telemetry&type=date&legend=top-left" />
 </picture>
</a>

## Releases

See [GitHub Releases](https://github.com/RyanTech00/claude-telemetry/releases) for changelog.

Latest: **v0.6.0** — a key for each machine. Agents send their data through your dashboard with a key that only opens that machine's data, so the Supabase service key stays on the server. Also: an alert when the plan limits stop updating, a chat about your usage in Insights, advice when the weekly limit won't last, your plan detected from Claude, Settings in tabs, and clearer 5-hour windows. Upgrading: redeploy the dashboard, apply migrations `011` and `012` from *Settings → Data*, update the agents, then replace the service key ([steps](https://claude-telemetry.ryanbarbosa.com/guide/upgrading#to-v0-6-0)).

v0.5.1 — alerts without a scheduler: the agents ask the dashboard for the alert checks, alerts rebuilt with Telegram commands, a security audit, and signed releases.

v0.5.0 — the native agent. The agent is now one small Rust binary per OS (about 3 MB) instead of a Python package: it reads and prices Claude Code's logs itself (same numbers as ccusage, without running it), so Python and Node.js are no longer needed. Install it with `pip`, `cargo binstall`, or the one-line script for Windows, macOS and Linux. `cc-telemetry migrate` moves an existing 0.4.x machine over: service, hooks, status line and MCP server (it also runs by itself the first time). The dashboard reads the latest release from the GitHub feed when the API rate limit is hit.

v0.4.1 — bug fixes: the MCP server starts again (v0.4.0 had a SyntaxError in `mcp_server.py`), session project names with ccusage 20, daily usage no longer lost in timezones behind UTC, projects that map to one name are added up instead of keeping the biggest, the daemon survives a half-written config, `cc-telemetry sync` exits 1 when an upload fails, `doctor` checks that the MCP server starts, and the MCP rate limits show every machine. Upgrade with `pip install -U cc-telemetry`.

v0.4.0 — refreshed dashboard with a light theme, every model family and version (Fable included), Telegram alerts, data retention policy, reasoning effort tracking (thanks to simoosh), version status and agent updates from the dashboard or Telegram, shell-independent hooks, project search and top 10, and a bug-fix sweep (current week missing from weekly usage, Online/Offline status, local timestamps). Upgrading: redeploy the dashboard, update the database from *Settings → Data* (or run migrations `006`–`009` by hand), then run `cc-telemetry setup-hooks` and `cc-telemetry setup-statusline` once on each machine.

## License

MIT — see [LICENSE](LICENSE)

## Author

Ryan Barbosa — [@RyanTech00](https://github.com/RyanTech00)
