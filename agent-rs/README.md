# cc-telemetry agent in Rust

The native agent that replaces the Python one in `../agent`: one ~3 MB
program (`cc-telemetry`, plus the windowless `cc-telemetryw.exe` on Windows)
instead of Python, about 200 MB of packages and Node.js. Why and how:
[PLAN.md](PLAN.md).

It has every command of the Python CLI (`cc-telemetry --help`), with the same
flags, config file, `features` flags, log files and Supabase requests, plus
`migrate`, `update` and `collect`.

| Module | What it does |
|---|---|
| `scan.rs`, `parse.rs`, `dedupe.rs`, `pricing.rs`, `report.rs` | the collector: reads `~/.claude/projects/**/*.jsonl`, dedupes and prices it with ccusage 20.1.2's rules (response chains included), every Claude model from the LiteLLM table (embedded, refreshed once a day) |
| `effort.rs`, `stats.rs` | effort usage and `stats-cache.json` |
| `sync.rs`, `supabase.rs`, `http.rs` | the sync, through the dashboard with the machine's own key or straight to PostgREST (ureq + rustls); `own_key.rs` moves machines to the first |
| `plan_usage.rs`, `limits_watch.rs`, `statusline.rs` | plan limits from the Claude login, the watcher, the status line command |
| `daemon.rs`, `hook_sync.rs`, `service.rs` | the background loop, the Claude Code hook, Task Scheduler / launchd / systemd |
| `setup.rs`, `claude_settings.rs`, `doctor.rs`, `migrate.rs` | setup, hooks / status line / MCP registration, health check, moving a PC off the Python agent |
| `updater.rs` | remote and manual updates (pip for wheel installs, GitHub Releases otherwise) |
| `mcp.rs` | the MCP server (12 tools, stdio JSON-RPC) |

## Checked against the Python agent and ccusage

On the development PC (250 files, 1.6 GB of logs, 2026-12-08):

- `scripts/compare.py --offline` (with `PYTHONPATH=../agent`): 218 daily, 108
  session, 2 block and 224 effort records, identical to the Python agent's,
  in the same order, costs equal to the last bit.
- `scripts/sync_parity.py --python-src <agent 0.4.1>`: both agents run `sync`
  against a local fake PostgREST that records the requests. 19 of 21 requests
  are identical; the other two are effort usage, where Rust also reads the
  transcripts whose path is longer than 260 characters (Python skips them, as
  ccusage does not), and the rows of the session writing logs during the run.
- The status line command, the plan-limits parsing and signature, and 91 MCP
  tool calls give byte-identical output to the Python code; the MCP server
  also matched it on 74 read-only calls against the real database.
- `tests/fixtures`: ccusage itself gives the same tokens and costs
  (`CLAUDE_CONFIG_DIR=tests/fixtures`, and `tests/fixtures/chain` for
  response chains).

`cargo test` runs about 230 unit tests and the end-to-end tests
(`tests/collect.rs`, `tests/mcp.rs`); CI runs them on Linux, macOS and Windows.

| | Python agent 0.4 | Rust agent |
|---|---|---|
| Installed size | 204 MB of packages (120 MB Node.js) | 3.2 MB (6.4 MB with `cc-telemetryw.exe`) |
| Reading the logs for one sync | 3.2 s (three ccusage runs) | 0.5 s (one pass) |
| Memory while reading | 74–111 MB per ccusage run, plus Python | about 80 MB peak, once |

## Known gaps

- Model names that are not in the LiteLLM table cost 0 (ccusage also tries a
  fuzzy match through models.dev).
- The Unix-only code (signals, launchd, systemd, keychain) is compiled and
  tested only in CI, and `install-service` / `migrate` were tested on
  generated files, not against a real Task Scheduler.

## Installing

Each release (tag `v<version>`, built by `.github/workflows/release-agent.yml`)
ships one program per target as GitHub release assets:
`cc-telemetry-<target>[.exe]` and `cc-telemetryw-<target>[.exe]` (the same
program; on Windows it has no console window, for the logon task), plus
`install.sh`, `install.ps1` and `SHA256SUMS`. Targets:
`x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-apple-darwin`,
`aarch64-apple-darwin`, `x86_64-unknown-linux-musl`,
`aarch64-unknown-linux-musl` (static, any distribution).

**Install script.** No admin/root rights. It puts the program in
`~/.claude-telemetry/bin`, checks it against `SHA256SUMS`, adds the folder to
the user PATH. With the setup code from the dashboard's Deploy page in
`CC_TELEMETRY_SETUP` it also sets the computer up and checks it (`setup` reads
the code). Without it, it tells you to run `cc-telemetry setup`, or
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

**Cargo** (0.5.0 and later). `cargo binstall cc-telemetry` downloads the
release programs above for your target; `cargo install cc-telemetry` builds
them from crates.io. Both put them in `~/.cargo/bin`.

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
`publish-pypi.yml` (pure-Python agent) was removed in 0.5.1.

Releases are signed: the `sign` job signs `SHA256SUMS` with the Ed25519 key
stored as `RELEASE_SIGNING_KEY` in the `release-signing` environment (v* tags
only) and uploads `SHA256SUMS.sig`. The agent carries the public keys in
`data/release-keys.txt` and installs a release from GitHub only if the
signature checks out. `node agent-rs/release/release-key.mjs` creates the key,
the environment and the secret (once; `--rotate` adds a second key).
