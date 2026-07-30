<div align="center">

<img src="docs/logo.svg" alt="Claude Telemetry logo" width="95">

# Claude Telemetry

<img src="docs/screenshot-overview.png" alt="Claude Telemetry dashboard" width="800">

**Centralized Claude Code usage tracking across multiple computers**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Python 3.11+](https://img.shields.io/badge/Python-3.11+-yellow.svg)](https://python.org)
[![React 18](https://img.shields.io/badge/React-18-61dafb.svg)](https://react.dev)
[![Vercel](https://img.shields.io/badge/Hosted_on-Vercel-black.svg)](https://vercel.com)

</div>

---

Claude Telemetry runs a Python agent on every managed computer, syncs Claude
Code usage to Supabase, and displays the combined data in a React dashboard
hosted on Vercel.

This fork includes:

- Vercel Functions support through `dashboard/api/[...path].ts`
- Supabase email/password login and password recovery
- Windows `npx.cmd` and PowerShell hook support
- A pinned `ccusage@18.0.11` collector with flexible JSON parsing
- A 10-minute collector timeout for slower first-time `npx` runs

## Production Inventory

| Item | Current value |
| --- | --- |
| GitHub repository | `https://github.com/mundra-aman/claude-telemetry` |
| Dashboard | `https://claude-telemetry.vercel.app` |
| Vercel Root Directory | `dashboard` |
| Authentication | Supabase email and password |

The login password, Supabase `service_role` key, database password, machine API
keys, and `CRON_SECRET` are intentionally **not stored in this repository**.
The Supabase project reference, login email, and account-specific project names
are also kept out of public documentation. Retrieve or rotate them in their
respective control planes.

## Architecture

![Architecture](docs/architecture.svg)

| Component | Technology | Location |
| --- | --- | --- |
| Agent | Python 3.11+, `ccusage@18.0.11` | `agent/` and every enrolled computer |
| Dashboard | React, Vite, TailwindCSS, Recharts | `dashboard/src/` |
| API | Vercel catch-all function | `dashboard/api/[...path].ts` |
| API handlers | Cloudflare-compatible function modules | `dashboard/functions/` |
| Database and auth | Supabase PostgreSQL and Auth | Project configured through Vercel environment variables |
| Database migrations | SQL | `supabase/migrations/` |
| Production hosting | Vercel | `claude-telemetry.vercel.app` |

## Repository Paths

| Path | Purpose |
| --- | --- |
| `agent/claude_telemetry/` | Agent CLI, collector, daemon, hooks, sync, and MCP server |
| `agent/tests/` | Python agent tests |
| `dashboard/src/` | React dashboard |
| `dashboard/api/[...path].ts` | Vercel-to-function compatibility adapter |
| `dashboard/functions/api/` | Authentication and dashboard API endpoints |
| `dashboard/vercel.json` | Vercel routes, SPA fallback, and daily cron |
| `dashboard/VERCEL.md` | Short Vercel deployment reference |
| `supabase/migrations/` | Schema migrations, applied in filename order |
| `docs/` | Logo, architecture diagram, and screenshot |

## First-Time Deployment

### 1. Supabase

Create a Supabase project and run these files in the SQL Editor in order:

1. `supabase/migrations/001_initial_schema.sql`
2. `supabase/migrations/002_stats_extra_unique.sql`
3. `supabase/migrations/003_user_preferences.sql`
4. `supabase/migrations/004_blocks.sql`
5. `supabase/migrations/005_notifications.sql`

Then configure:

1. Open **Authentication → URL Configuration**.
2. Set **Site URL** to `https://claude-telemetry.vercel.app`.
3. Add `https://claude-telemetry.vercel.app` as an allowed redirect URL.
4. Open **Authentication → Users** and create the dashboard user.
5. Open **Project Settings → API Keys** to retrieve the `service_role` key.

For a new environment, replace the production URL and project reference with
the new values. Do not reuse a production service key in a test project.

### 2. Vercel

Import `mundra-aman/claude-telemetry` into Vercel and use:

| Setting | Value |
| --- | --- |
| Root Directory | `dashboard` |
| Framework Preset | Vite |
| Build Command | `npm run build` |
| Output Directory | `dist` |

Add these environment variables for Production, Preview, and Development:

| Variable | Value type |
| --- | --- |
| `SUPABASE_URL` | Supabase project URL |
| `SUPABASE_SERVICE_KEY` | Supabase `service_role` key |
| `ALLOWED_EMAILS` | Comma-separated dashboard email allowlist |
| `CRON_SECRET` | A long random secret |

`ALLOWED_EMAILS` should not be empty in production. An empty value allows any
valid user in that Supabase Auth project to attempt dashboard access.

Deploy from the Vercel UI or CLI:

```bash
cd dashboard
npm ci
npm run build
npm run typecheck:server
npx vercel --prod
```

The cron in `dashboard/vercel.json` runs notification checks once daily. More
frequent schedules may require a paid Vercel plan or an external scheduler.

## Dashboard Login

1. Open `https://claude-telemetry.vercel.app`.
2. Enter an email listed in `ALLOWED_EMAILS`.
3. Enter that Supabase Auth user's password.

Passwords are managed in **Supabase → Authentication → Users**, not Vercel.
Use Supabase password recovery to reset a password. Supabase's built-in email
provider has a low send-rate limit; configure custom SMTP for reliable team use.

## Install an Agent

Install the agent separately on every computer. Never copy
`.claude-telemetry/config.json` between devices: every machine must have its own
machine ID and API key.

### Prerequisites

- Python 3.11, 3.12, or 3.13
- Node.js 20 or newer
- Claude Code already used at least once on the computer

Verify Node and `npx`:

```bash
node --version
npx --version
```

On Windows Command Prompt, use:

```bat
where node
where npx
```

If `node --version` works but `npx` is not found, reinstall Node.js with
**Add to PATH** enabled, close the terminal, and open a new terminal.

### macOS or Linux

```bash
git clone https://github.com/mundra-aman/claude-telemetry.git
cd claude-telemetry/agent
python3 -m venv .venv
source .venv/bin/activate
python -m pip install --upgrade pip
python -m pip install -e .
cc-telemetry setup
cc-telemetry doctor
cc-telemetry sync --force --verbose
```

### Windows PowerShell

```powershell
git clone https://github.com/mundra-aman/claude-telemetry.git
Set-Location .\claude-telemetry\agent
py -3.12 -m venv .venv
.\.venv\Scripts\python.exe -m pip install --upgrade pip
.\.venv\Scripts\python.exe -m pip install -e .
.\.venv\Scripts\cc-telemetry.exe setup
.\.venv\Scripts\cc-telemetry.exe doctor
.\.venv\Scripts\cc-telemetry.exe sync --force --verbose
```

Run PowerShell as Administrator only if Windows denies creation of the
scheduled task during `cc-telemetry install-service`.

### Setup Values

The setup wizard asks for:

| Prompt | Enter |
| --- | --- |
| Supabase URL | The project URL |
| Supabase `service_role` key | The current service key from Supabase |
| Machine name | A unique readable name such as `aman-dell-pc` |
| Machine ID | Let setup generate a unique ID unless one was created in the dashboard |
| Machine API key | Let setup generate a unique key unless one was created in the dashboard |

After setup:

```bash
cc-telemetry doctor
cc-telemetry sync --force --verbose
cc-telemetry service-status
cc-telemetry hook-status
```

Do not place two commands on the same line without a separator. Run
`cc-telemetry sync --force --verbose` first, then run `cc-telemetry doctor`.

## Local Paths

All paths below are on the enrolled computer.

| Purpose | macOS/Linux | Windows |
| --- | --- | --- |
| Agent config | `~/.claude-telemetry/config.json` | `%USERPROFILE%\.claude-telemetry\config.json` |
| Daemon log | `~/.claude-telemetry/daemon.log` | `%USERPROFILE%\.claude-telemetry\daemon.log` |
| Hook log | `~/.claude-telemetry/logs/hooks.log` | `%USERPROFILE%\.claude-telemetry\logs\hooks.log` |
| Hook lock | `~/.claude-telemetry/.hook_lock` | `%USERPROFILE%\.claude-telemetry\.hook_lock` |
| Claude settings | `~/.claude/settings.json` | `%USERPROFILE%\.claude\settings.json` |
| Hook script | `~/.claude/hook-session-sync.sh` | `%USERPROFILE%\.claude\hook-session-sync.ps1` |
| MCP config | `~/.claude.json` | `%USERPROFILE%\.claude.json` |
| macOS service | `~/Library/LaunchAgents/com.cc-telemetry.plist` | Not applicable |
| Linux service | `~/.config/systemd/user/cc-telemetry.service` | Not applicable |
| Windows service | Not applicable | Task Scheduler task `ClaudeUsageTracker` |

The local config contains a highly privileged Supabase key. Restrict file and
device access. If a device is lost or leaves team control, rotate the key in
Supabase and update Vercel plus every remaining agent.

## Multi-Device Enrollment

For each additional computer:

1. Install from this repository.
2. Run `cc-telemetry setup`.
3. Give the computer a unique machine name.
4. Generate a new machine ID and machine API key.
5. Run `cc-telemetry sync --force --verbose`.
6. Run `cc-telemetry doctor`.
7. Confirm the machine appears in **Dashboard → Machines**.

Reusing a config file can cause:

```text
duplicate key value violates unique constraint "machines_api_key_key"
```

Delete the copied config on the new computer, rerun setup, and generate a new
machine identity. Do not delete the working source computer's config.

## CLI Reference

| Command | Purpose |
| --- | --- |
| `cc-telemetry setup` | Configure base settings, hooks, MCP, statusline, and service |
| `cc-telemetry doctor` | Run the 10-point health check |
| `cc-telemetry sync --force --verbose` | Recollect and upload all available usage |
| `cc-telemetry setup-hooks` | Configure SessionEnd and Stop hooks |
| `cc-telemetry setup-mcp` | Register the MCP server |
| `cc-telemetry setup-statusline` | Configure Claude Code statusline integration |
| `cc-telemetry install-service` | Install the background service |
| `cc-telemetry uninstall-service` | Remove the background service |
| `cc-telemetry service-status` | Check background service state |
| `cc-telemetry hook-status` | Check hook configuration and recent hook sync |
| `cc-telemetry status` | Show local configuration and last sync |
| `cc-telemetry uninstall` | Remove agent configuration from the machine |

## Troubleshooting

### Windows setup fails with `FileNotFoundError: [WinError 2]`

This usually means Python cannot resolve `npx`. This fork resolves the Windows
`npx.cmd` wrapper, but Node.js still must be installed and visible in the new
terminal:

```bat
where node
where npx
npx ccusage@18.0.11 --version
```

Reinstall this repository's agent after pulling the latest code.

### `Unknown option '--instances'`

Older or incompatible `ccusage` output caused this error. This fork pins
`ccusage@18.0.11`. Pull the latest code and reinstall the editable package.

### `'list' object has no attribute 'get'`

`ccusage` returned a flat JSON array instead of the older object structure.
The collector in this fork accepts both shapes. Pull the latest code, reinstall
the agent, and run:

```bash
cc-telemetry sync --force --verbose
```

### Initial sync times out

The first `npx` run may download `ccusage` and take several minutes. This fork
uses a 600-second timeout. Run this once to warm the cache:

```bash
npx ccusage@18.0.11 daily --json --instances --no-color
```

Then retry the telemetry sync.

### `cc-telemetry install-service` returns access denied on Windows

Open PowerShell or Command Prompt with **Run as administrator**, run:

```bat
cc-telemetry install-service
cc-telemetry service-status
```

The scheduled task name is `ClaudeUsageTracker`.

### Doctor passes but the dashboard does not update

```bash
cc-telemetry sync --force --verbose
cc-telemetry status
cc-telemetry hook-status
cc-telemetry service-status
```

Refresh the dashboard, check the selected date range and machine filter, then
inspect the daemon and hook logs listed under **Local Paths**.

### `Hook sync active` fails

Run:

```bash
cc-telemetry setup-hooks
cc-telemetry hook-status
```

Finish a Claude Code session to trigger the SessionEnd or Stop hook. Hooks have
a two-minute debounce, so repeated tests may not create a new sync immediately.

### Login or recovery email returns HTTP 429

Supabase's built-in email provider has reached its send limit. Wait for the
limit to reset or configure custom SMTP under Supabase Authentication settings.

## Security

- Never commit `.env` files, `.vercel`, agent config files, database passwords,
  dashboard passwords, service keys, machine API keys, or cron secrets.
- Never prefix the service key with `VITE_`; that would expose it in the browser.
- Keep `ALLOWED_EMAILS` restricted to approved users.
- Every machine must use a unique machine ID and machine API key.
- The `service_role` key bypasses Supabase Row Level Security. Enroll only
  trusted, managed computers.
- Rotate the Supabase service key after device loss, staff departure, or any
  accidental exposure.
- Store human passwords in a password manager, not in README files or chat.

## Development and Validation

Agent:

```bash
cd agent
python -m pytest -q
```

Dashboard:

```bash
cd dashboard
npm ci
npm run build
npm run typecheck:server
```

## Uninstall

On each computer:

```bash
cc-telemetry uninstall-service
cc-telemetry uninstall
pip uninstall cc-telemetry
```

Deleting the Vercel or Supabase project is permanent. Export required data and
rotate/revoke secrets before deleting production resources.

## License

The project is MIT licensed; see [LICENSE](LICENSE).
