# Rust agent: measurements and migration plan

Goal: replace the Python agent (`agent/`, PyPI `cc-telemetry`) with one small
native binary per OS, with the same config file, the same Supabase schema
(migrations 001–009 unchanged) and the same rows on the dashboard.

## 1. What makes the Python agent heavy (measured on one Windows 11 PC, 2026-12-08)

Install footprint of `pip install cc-telemetry` 0.4.0 (62 distributions):

| Part | Size |
|---|---|
| `nodejs-wheel-binaries` 24.19 (Node.js, only used to launch ccusage) | 120.5 MB |
| `pywin32` (pulled in by `mcp`) | 25.7 MB |
| `pyiceberg` + `pyroaring` + `zstandard` + `fsspec` + `strictyaml` (pulled in by `supabase` → `storage3`, never used) | 17.0 MB |
| `pygments` + `rich` + `markdown-it` (pulled in by `mcp`/`typer`) | 11.2 MB |
| `pydantic` + `pydantic-core` | 9.6 MB |
| everything else (httpx, click, starlette, uvicorn, websockets, …) | ~20 MB |
| **Python packages total** | **204 MB** |
| ccusage 20.1.2 in `~/.claude-telemetry/tools` (npm wrapper + its native `ccusage.exe`) | 8 MB |
| Python 3.11+ itself (must be installed first; not counted above) | ~100 MB |

Finding: ccusage 20 is already a native Rust binary (7.5 MB); Node.js is only
its npm launcher. So 120 MB of Node is spent to start one `.exe`.

Memory:

| Process | Working set | Private | Peak |
|---|---|---|---|
| daemon `pythonw -m claude_telemetry.daemon 15` (idle, between syncs) | 33 MB | 86 MB | 90 MB |
| `ccusage claude session --json` (one call, 1.6 GB of JSONL in 239 files) | — | — | 109 MB |

Time per sync (`cc-telemetry sync`, warm disk, 1.6 GB of logs):

| Step | Time |
|---|---|
| Python start + imports (`supabase`, `click`, …) + machine upsert + version report | 2.4 s |
| 3 ccusage calls (daily, session, blocks), each Node start + ccusage ~0.4 s | 3.2 s |
| 6 tables × (upsert + `sync_log` insert + `machines` update) | 1.5 s |
| effort scan, plan limits, stats cache | 0.6 s |
| **Total** | **8.1 s** |

Daemon log (last weeks): cycles took 16 s–93 s, the spread coming from cold
disk caches, ccusage reading every file each call (three times per sync), and
network retries. The old 35 s–2.5 min figure is from ccusage < 20 (pure JS).
Import alone of `claude_telemetry.cli` + `supabase` is 1.4 s.

## 2. What Rust replaces

| Today | Rust agent |
|---|---|
| Node.js + npm + pinned ccusage, run 3× per sync | in-process JSONL reader: one pass over the logs produces daily, session, block and effort records together |
| ccusage's LiteLLM price fetch | embedded price table for Claude models (same numbers ccusage uses), optional refresh from LiteLLM, cached in `~/.claude-telemetry/pricing.json` |
| `supabase-py` (+ pydantic, httpx, storage3, realtime, pyiceberg…) | plain PostgREST calls over HTTPS (`ureq` + rustls): `POST /rest/v1/<table>?on_conflict=…` with `Prefer: resolution=merge-duplicates`, `PATCH` for updates |
| `click` | small hand-rolled argument parser (same subcommands and flags) |
| `mcp` SDK (stdio JSON-RPC) | small JSON-RPC 2.0 stdio loop; the tools are read-only PostgREST queries |
| `pythonw` daemon + `schtasks`/launchd/systemd | the same binary in `daemon` mode, registered the same way |

Milestone 1, same PC and logs (`cc-telemetry-rs collect`, release build):

| | Python agent + ccusage | Rust |
|---|---|---|
| Install size | 204 MB of packages + 8 MB ccusage (+ Python) | 0.5 MB, one file |
| Collect daily + sessions + blocks | 3.2 s (3 ccusage runs) | 0.45 s (one pass over 1.6 GB, 240 files) |
| Peak memory while collecting | 74–111 MB per ccusage run, plus the Python process | 80 MB |

Expected once sync and the daemon are ported: a 3–5 MB binary, a sync of
~1–2 s dominated by the network, and a small idle daemon (no interpreter).
Collection memory can come down further: entries hold their ids as separate
strings today.

## 3. Order of work

Each step ships behind the same config and is checked against the Python agent
on real data before the next one starts.

1. **Collector (done, milestone 1).** Read `~/.claude/projects/**.jsonl`
   (and `CLAUDE_CONFIG_DIR`), dedupe and price like ccusage 20.1.2, and emit the
   exact `DailyUsage`, `SessionUsage` and `BlockUsage` records the Python agent
   builds, including its project-name mapping. `cc-telemetry-rs collect` prints
   them as JSON; `scripts/compare.py` diffs them against the Python agent.
2. **Sync to Supabase.** Port `sync.py` 1:1: machine upsert, the six tables with
   the same `on_conflict` keys and dedup rules, `sync_log` rows, `last_sync`
   bookkeeping, the migration-008 fallback for `rate_limits`, block
   deactivation. Add effort usage (`effort.py`) and stats extra (`extras.py`:
   `stats-cache.json`) to the same pass: both are plain file reads.
3. **Plan limits** (`plan_usage.py`): read the Claude Code OAuth login from
   `~/.claude/.credentials.json` (macOS: Keychain via `security`), refresh with
   Claude Code's token URL under the same lock file, call
   `/api/oauth/usage`, profile and account; keep `plan_usage_last.json` and
   `subscription.json` in the same format so both agents can share them during
   the switch. Never log or print the token. Status-line fallback
   (`statusline.jsonl`).
4. **`setup`, `doctor`, `status`, `local`.** Same prompts, same config keys.
   `doctor` checks: config, Supabase reachability, Claude data dir, hooks,
   status line, MCP registration, service, login for plan limits.
5. **Hooks, status line, MCP registration** (`setup-hooks`, `setup-statusline`,
   `setup-mcp`, `hook-status`). The hook command becomes
   `"<path>/cc-telemetry" hook-sync --detach` — still a direct command, no shell
   script. `merge_hooks` replaces both Python hook forms (`-m
   claude_telemetry.hook_sync`) and the legacy `.ps1`/`.sh` ones. The status
   line becomes `cc-telemetry statusline` (reads stdin JSON, appends
   `statusline.jsonl`, prints the summary).
6. **Daemon and service** (`daemon`, `install-service`, `uninstall-service`,
   `service-status`): same loop (backoff, 60-min interval when hooks are on,
   config reload each cycle), the limits watcher (`limits_watch.py`) as a timer
   in the same loop, the update check every minute. Windows: same scheduled
   task name `ClaudeUsageTracker`, pointing at the binary (a GUI-subsystem
   build, so no console window, which today needs `pythonw` +
   `CREATE_NO_WINDOW`). macOS launchd and Linux systemd units: same labels,
   new `ExecStart`.
7. **Remote self-update** (`updater.py`): same `agent_updates` rows (migration
   009). Instead of `pip install cc-telemetry==X`, download
   `cc-telemetry-<os>-<arch>` for tag `vX` from GitHub Releases, check its
   SHA-256 against the release's `SHA256SUMS` (and later a signature), swap the
   binary (Windows: rename the running exe aside, then move the new one in),
   restart. The row still carries only a version number, never a URL or command.
   `features.remote_update: false` still turns it off. Telegram reply unchanged.
8. **MCP server** (`mcp_server.py`): the 12 tools (`get_daily_usage`,
   `get_weekly_usage`, `get_active_blocks`, `get_rate_limits`, `get_machines`,
   `get_projects`, `get_plan_savings`, `compare_periods`, `get_trends`,
   `detect_anomalies`, `compare_projects`, `get_cost_forecast`) as
   `cc-telemetry mcp`, same names, arguments and text output.
9. **`uninstall`**, then remove the Python agent from the docs.

Data retention needs no agent work: it runs on the server
(`apply_retention()` from migration 007, called by the dashboard's cron
worker). The agent only has to keep writing the same tables.

## 4. Shipping

- One binary per target from GitHub Actions on tag: `x86_64-pc-windows-msvc`,
  `aarch64-pc-windows-msvc`, `x86_64/aarch64-apple-darwin` (or a universal
  binary), `x86_64/aarch64-unknown-linux-musl` (static). Release assets plus
  `SHA256SUMS`.
- Install: a one-line script per OS (`install.ps1` / `install.sh`) that
  downloads the right asset to `~/.claude-telemetry/bin/` (no admin rights) and
  runs `cc-telemetry setup`. Also `cargo install cc-telemetry`, and later
  winget / Homebrew tap.
- Update: `cc-telemetry update` (same code as the remote update), and the
  dashboard/Telegram flow from step 7.
- PyPI: publish one last `cc-telemetry` 0.5.x whose only job is to bridge:
  `cc-telemetry migrate` downloads the native binary, re-points the scheduled
  task, hooks, status line and MCP entry at it, and stops the Python daemon.
  The remote updater in 0.4.x installs that release when asked, so machines can
  be moved from the dashboard. After that, the PyPI package is marked
  deprecated (README + classifier) and gets no new features.
  Alternative to consider: ship the binaries inside platform wheels (like ruff
  does) so `pip install cc-telemetry` keeps working with no Python at runtime.

## 5. Compatibility rules

- Config: same file `~/.claude-telemetry/config.json`, same keys
  (`machine_id`, `machine_name`, `supabase_url`, `supabase_service_key`,
  `api_key`, `claude_data_dir`, `sync_interval_minutes`, `last_sync.*`,
  `features.*`). Unknown keys are kept on write (read into a JSON value, change
  only what we own). Flags honoured: `features.hooks_configured`,
  `features.plan_usage`, `features.limits_watch`, `features.remote_update`;
  the dead `ccost_installed` / `ccost_path` are dropped as the Python setup does.
- Files shared with the Python agent keep their format: `plan_usage_last.json`,
  `subscription.json`, the lock files, `logs/daemon.log`, `logs/hooks.log`,
  `~/.claude/statusline.jsonl`. Both agents can run side by side during the
  switch without fighting.
- Supabase: no new migration. Same tables, columns, `on_conflict` keys and
  value formats (dates `YYYY-MM-DD` in local time, timestamps ISO-8601 UTC
  with `Z`, `models` as JSON arrays). `machines.agent_version` reports the
  Rust version so the dashboard shows which agent a PC runs.
- Records are checked to be identical to the Python agent's before sync is
  turned on (milestone 1 tooling).

## 6. Known differences / bugs carried over on purpose

- Session `project`: ccusage 20 reports `sessionId` as the session UUID (it
  used to be the project folder), so the Python agent's
  `_session_id_to_project` turns it into fragments such as `84e0-885755716d4e`.
  The Rust collector reproduces this so rows stay identical; fix it in both
  agents at once later (derive it from `projectPath` with the same rule as the
  daily `project`), since it changes what the dashboard shows.
- Daily `project` uses the same prefix rule (`documents-`, `projects-`, …) on
  the encoded folder name, so `C--` and the user folder name show up for
  sessions started outside a project folder. Kept as is.

## 7. Status

Milestone 1 is done and checked, see `README.md` in this folder for how to
run it and what is left.
