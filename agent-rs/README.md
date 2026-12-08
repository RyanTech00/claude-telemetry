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
