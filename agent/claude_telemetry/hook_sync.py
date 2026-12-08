"""Hook-triggered sync for Claude Code real-time data capture.

Designed to be spawned as a detached process from a Claude Code Stop hook.
Runs a single sync cycle then exits. Uses a lock file to debounce — skips
if the last sync was less than MIN_INTERVAL seconds ago.

Usage:
    python -m claude_telemetry.hook_sync            # run one sync in the foreground
    python -m claude_telemetry.hook_sync --detach   # what the hook runs: spawn the
                                                    # sync in the background, exit now
"""

from __future__ import annotations

import logging
import os
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

from .config import CONFIG_DIR, load_config
from .logging_config import get_rotating_handler

LOCK_FILE = CONFIG_DIR / ".hook_lock"
MIN_INTERVAL = 120  # seconds — minimum gap between hook syncs


def _setup_logging() -> logging.Logger:
    logger = logging.getLogger("claude-telemetry-hook")
    logger.setLevel(logging.INFO)
    if not logger.handlers:
        try:
            logger.addHandler(get_rotating_handler("hooks.log"))
        except Exception:
            pass
    return logger


def _should_sync() -> bool:
    """Return False if a sync happened less than MIN_INTERVAL seconds ago."""
    if LOCK_FILE.exists():
        try:
            if time.time() - LOCK_FILE.stat().st_mtime < MIN_INTERVAL:
                return False
        except OSError:
            pass
    return True


def _touch_lock() -> None:
    LOCK_FILE.parent.mkdir(parents=True, exist_ok=True)
    LOCK_FILE.touch()


def _run_hook_sync(config: dict[str, Any], logger: logging.Logger) -> None:
    """Single sync cycle — collect data and upsert to Supabase."""
    import platform as _platform

    from supabase import create_client

    from .collector import collect_daily_usage, collect_session_usage, collect_blocks_usage, collect_rate_limits
    from .effort import collect_effort_usage, since_from_last_sync
    from .sync import sync_daily_usage, sync_effort_usage, sync_sessions, sync_blocks, sync_rate_limits

    machine_id = config["machine_id"]
    client = create_client(config["supabase_url"], config["supabase_service_key"])

    # Ensure machine is registered
    client.table("machines").upsert({
        "id": machine_id,
        "name": config.get("machine_name", _platform.node()),
        "api_key": config.get("api_key", ""),
        "hostname": _platform.node(),
    }, on_conflict="id").execute()

    from .updater import report_version
    report_version(client, machine_id)

    results: dict[str, int] = {}

    # Daily usage (incremental)
    since = None
    last = config.get("last_sync", {}).get("daily_usage")
    if last:
        since = (since_from_last_sync(last) or "").replace("-", "") or None  # local date, 1 day margin
    daily = collect_daily_usage(since=since)
    r = sync_daily_usage(daily, machine_id, client)
    results["daily_usage"] = r.records_upserted

    # Sessions
    sessions = collect_session_usage()
    r = sync_sessions(sessions, machine_id, client)
    results["sessions"] = r.records_upserted

    # Blocks
    blocks = collect_blocks_usage()
    if blocks:
        r = sync_blocks(blocks, machine_id, client)
        results["blocks"] = r.records_upserted

    # Effort usage (incremental, read directly from transcripts)
    claude_dir = Path(config.get("claude_data_dir", str(Path.home() / ".claude")))
    last_effort = config.get("last_sync", {}).get("effort_usage")
    effort = collect_effort_usage(claude_dir, since=since_from_last_sync(last_effort))
    if effort:
        r = sync_effort_usage(effort, machine_id, client)
        results["effort_usage"] = r.records_upserted

    # Plan limits: fresh after every answer, so the dashboard and alerts keep up.
    rate_data = collect_rate_limits(claude_dir, plan_usage=config.get("features", {}).get("plan_usage", True))
    if rate_data:
        r = sync_rate_limits(rate_data, machine_id, client)
        results["rate_limits"] = r.records_upserted

    total = sum(results.values())
    logger.info(
        "Hook sync complete: %d records (%s)",
        total,
        ", ".join(f"{k}={v}" for k, v in results.items()),
    )


def _spawn_detached() -> None:
    """Re-run this module as a background process that outlives the hook.

    No stdin/stdout/stderr handles are inherited, so the shell that runs the hook
    (Git Bash, cmd, the VS Code extension) is not kept waiting on an open pipe.
    """
    args = [sys.executable, "-m", "claude_telemetry.hook_sync"]
    kwargs: dict[str, Any] = {
        "stdin": subprocess.DEVNULL,
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "close_fds": True,
        "cwd": str(Path.home()),
    }
    if os.name == "nt":
        kwargs["creationflags"] = (
            subprocess.DETACHED_PROCESS
            | subprocess.CREATE_NEW_PROCESS_GROUP
            | subprocess.CREATE_NO_WINDOW
        )
    else:
        kwargs["start_new_session"] = True
    subprocess.Popen(args, **kwargs)


def main(argv: list[str] | None = None) -> None:
    argv = sys.argv[1:] if argv is None else argv
    logger = _setup_logging()

    if "--detach" in argv:
        # Cheap debounce check first, so a burst of Stop events does not spawn
        # a burst of processes.
        if not _should_sync():
            return
        try:
            _spawn_detached()
        except Exception as e:
            logger.error("Could not start background hook sync: %s", e)
        return

    if not _should_sync():
        logger.debug("Skipping — last hook sync < %ds ago", MIN_INTERVAL)
        return

    _touch_lock()

    try:
        config = load_config()
    except FileNotFoundError:
        logger.warning("Config not found — run 'cc-telemetry setup' first")
        return

    try:
        _run_hook_sync(config, logger)
    except Exception as e:
        logger.error("Hook sync failed: %s", e)


if __name__ == "__main__":
    main()
