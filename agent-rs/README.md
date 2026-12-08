# cc-telemetry agent in Rust (work in progress)

A native replacement for the Python agent in `../agent`, so that installing the
agent is one small file instead of Python + 200 MB of packages + Node.js.
Why and how: [PLAN.md](PLAN.md).

## Milestone 1: local collection (done)

`cc-telemetry-rs collect` reads Claude Code's transcripts
(`~/.claude/projects/**/*.jsonl`, or `CLAUDE_CONFIG_DIR`) and prints the
daily usage, session and block records the Python agent sends to Supabase:

```
cargo build --release
target/release/cc-telemetry-rs collect [--since YYYYMMDD] [--only daily|sessions|blocks] [--timings]
```

No ccusage and no Node.js: the logs are parsed, deduplicated and priced
in-process, following ccusage 20.1.2's rules (the version the Python agent
pins), so the numbers are the same.

| Module | What it does |
|---|---|
| `scan.rs` | finds the `projects` folders and `.jsonl` files, file identity (project, session) |
| `parse.rs` | one JSONL line -> usage entries (strict where ccusage is strict) |
| `dedupe.rs` | each API response counted once across files, sidechain replays dropped |
| `pricing.rs` | embedded Claude price table, long-context tiers, fast mode |
| `report.rs` | `DailyUsage`, `SessionUsage`, `BlockUsage`, shaped like `agent/claude_telemetry/models.py` |
| `project.rs` | the Python agent's project-name rule |
| `config.rs` | reads `~/.claude-telemetry/config.json` (not used by `collect` yet) |

### Checked against the Python agent

`scripts/compare.py` runs the Python agent's collectors (which call ccusage)
and the Rust binary back to back and diffs every record:

```
python scripts/compare.py target/release/cc-telemetry-rs.exe
```

On the development PC (240 files, 1.6 GB of logs, 2026-12-08): 216 daily,
107 session and 3 block records, all identical, in the same order, with costs
equal to the last bit. With `CLAUDE_CONFIG_DIR` pointing at
`tests/fixtures`, ccusage and the Rust collector also agree on the test
fixture (fast mode, long-context tier, subagent files, duplicates, sidechain
replay).

Tests: `cargo test` (unit tests per module, `tests/collect.rs` end to end
on `tests/fixtures`).

## What is left

In the order of PLAN.md §3:

1. **Sync to Supabase** through PostgREST with the service key: machine
   upsert, `daily_usage`, `sessions`, `blocks` (with deactivation),
   `sync_log`, `machines.last_sync_at` / `agent_version`, `last_sync` in the
   config. Then effort usage and `stats-cache.json` in the same pass.
2. Plan limits from the Claude Code OAuth login and the limits watcher.
3. `setup`, `doctor`, `status`, `local`.
4. `setup-hooks`, `setup-statusline`, `setup-mcp`, `hook-status`.
5. Daemon, scheduled task / launchd / systemd.
6. Remote self-update from GitHub Releases.
7. MCP server.
8. Release builds per OS, install scripts, the PyPI bridge release.

Known gaps in the collector:

- ccusage's response-chain merge, for lines with a `message.id` but no
  `requestId`. Only `<synthetic>` lines are like that today, and they carry
  no tokens.
- The price table covers the Claude models in use (fable 5.2, opus 4.6–5.5,
  sonnet 4.5–5.5, haiku 4.5/5.5). Other models cost 0 until the LiteLLM
  refresh (PLAN.md §2) is in.
- The session `project` field copies a Python agent bug: it is derived from
  the session UUID. See PLAN.md §6.

## Installing

Each release (tag `v<version>`, built by `.github/workflows/release-agent.yml`)
ships one program per target as GitHub release assets:
`cc-telemetry-<target>[.exe]`, on Windows also `cc-telemetryw-<target>.exe`
(the same program without a console window, for the logon task), plus
`install.sh`, `install.ps1` and `SHA256SUMS`. Targets:
`x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-apple-darwin`,
`aarch64-apple-darwin`, `x86_64-unknown-linux-musl`,
`aarch64-unknown-linux-musl` (static, any distribution).

**Install script.** No admin/root rights. It puts the program in
`~/.claude-telemetry/bin`, checks it against `SHA256SUMS`, adds the folder to
the user PATH, then tells you to run `cc-telemetry setup`, or
`cc-telemetry migrate` if an old Python setup exists:

```
# Windows (PowerShell)
irm https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.ps1 | iex

# macOS / Linux
curl -fsSL https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.sh | sh
```

To install a given version, set `$env:CC_TELEMETRY_VERSION="0.5.0"` before the PowerShell
line, or use `| sh -s -- --version 0.5.0`. Both scripts also take a custom folder
(`-InstallDir` / `--dir`), `-NoModifyPath` / `--no-modify-path`, local release
files (`-FromDir` / `--from-dir`) and a dry run (`-DryRun` or `-WhatIf` /
`--dry-run`). Sources: `install/`.

**pip** (`pip install cc-telemetry`, 0.5.0 and later). These are platform wheels with no
dependencies (`Requires-Python >=3.8`) that put the program into the Python
scripts folder, so `cc-telemetry` is on PATH as before. They also carry a
small standard-library package, `claude_telemetry`, so that what the Python
agent wrote on a machine keeps working after `pip install -U cc-telemetry`:

| Old command | Runs |
|---|---|
| `python -m claude_telemetry.daemon [N] [--verbose]` | `cc-telemetry daemon --interval N [--verbose]` (`cc-telemetryw.exe` on Windows) |
| `python -m claude_telemetry.hook_sync [--detach]` | `cc-telemetry hook-sync [--detach]` |
| `python -m claude_telemetry.statusline` | `cc-telemetry statusline` |
| `python -m claude_telemetry.mcp_server` | `cc-telemetry mcp` |
| `python -m claude_telemetry[.cli] ARGS` | `cc-telemetry ARGS` |

stdin, stdout and stderr go to the program untouched (`exec` on macOS/Linux,
the same handles on Windows), and its exit code is passed on. The program sees
`CC_TELEMETRY_PIP_PYTHON=<python>`, so it knows to update itself through
pip. The first time one of these commands runs, `cc-telemetry migrate --quiet` is
started once in the background, so the old references get rewritten to point
at the program and Python is no longer involved. It logs to
`~/.claude-telemetry/logs/migrate.log` and leaves the marker
`~/.claude-telemetry/pip-migrated`. If it fails it is retried after 6 h, and
`CC_TELEMETRY_NO_MIGRATE=1` turns it off.

To build a wheel locally (standard library only):

```
cargo build --release
python packaging/build_wheel.py --target x86_64-pc-windows-msvc --bin-dir target/release --out dist
python -m unittest discover -s packaging/tests
```

**Releasing.** Set `version` in `Cargo.toml`, then tag `v<version>` and push the
tag. The workflow runs the tests, builds every target, tries the install scripts and
the wheels on Linux, macOS and Windows, creates the GitHub release, and then
publishes the wheels to PyPI. PyPI uses trusted publishing, so the PyPI project must list
`release-agent.yml` with environment `pypi` as a trusted publisher. Running the workflow
by hand (Actions, "Release agent", Run workflow) is a dry run: it publishes
nothing and keeps the assets and wheels as artifacts. The old
`publish-pypi.yml` (pure-Python agent) no longer runs on releases; it is
manual-only and accepts only 0.4.x versions.
