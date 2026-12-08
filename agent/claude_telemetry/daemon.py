"""Daemon mode — auto-sync loop with backoff, signal handling, and logging."""

from __future__ import annotations

import logging
import signal
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from .config import CONFIG_DIR, load_config
from .collector import collect_daily_usage, collect_session_usage, collect_rate_limits, collect_blocks_usage
from .effort import collect_effort_usage, since_from_last_sync
from .extras import read_stats_cache
from .logging_config import get_rotating_handler, LOG_FMT

logger = logging.getLogger("claude-telemetry-daemon")


def _setup_logging(verbose: bool = False) -> None:
    level = logging.DEBUG if verbose else logging.INFO
    logger.setLevel(level)

    try:
        logger.addHandler(get_rotating_handler("daemon.log"))
    except Exception:
        pass

    # Stream handler only if not running windowless (pythonw)
    if sys.executable and not sys.executable.endswith("pythonw.exe"):
        stream_handler = logging.StreamHandler()
        stream_handler.setFormatter(logging.Formatter(LOG_FMT))
        logger.addHandler(stream_handler)


def _run_sync_cycle(config: dict[str, Any], interval_minutes: int | None = None) -> dict[str, int]:
    """Run one full sync cycle. Returns {source: records_upserted}."""
    from supabase import create_client
    from .sync import sync_daily_usage, sync_effort_usage, sync_sessions, sync_rate_limits, sync_stats_extra, sync_blocks

    import platform as _platform

    machine_id = config["machine_id"]
    client = create_client(config["supabase_url"], config["supabase_service_key"])
    results: dict[str, int] = {}

    # Ensure machine is registered (prevents FK failures)
    client.table("machines").upsert({
        "id": machine_id,
        "name": config.get("machine_name", _platform.node()),
        "api_key": config.get("api_key", ""),
        "hostname": _platform.node(),
    }, on_conflict="id").execute()

    from .updater import report_version
    report_version(client, machine_id)

    # Report the effective sync interval so the dashboard can tell "Online" from
    # "Idle" correctly (needs migration 007; ignored on older schemas).
    if interval_minutes:
        try:
            client.table("machines").update(
                {"sync_interval_minutes": interval_minutes}
            ).eq("id", machine_id).execute()
        except Exception as e:  # column missing before migration 007
            logger.debug("Could not report sync interval: %s", e)

    # Daily usage
    since = None
    last = config.get("last_sync", {}).get("daily_usage")
    if last:
        since = (since_from_last_sync(last) or "").replace("-", "") or None  # local date, 1 day margin
    daily = collect_daily_usage(since=since)
    r = sync_daily_usage(daily, machine_id, client)
    results["daily_usage"] = r.records_upserted
    if r.errors:
        for err in r.errors:
            logger.warning("daily_usage error: %s", err)

    # Sessions
    sessions = collect_session_usage()
    r = sync_sessions(sessions, machine_id, client)
    results["sessions"] = r.records_upserted
    if r.errors:
        for err in r.errors:
            logger.warning("sessions error: %s", err)

    # Effort usage (read directly from transcripts)
    claude_dir = Path(config.get("claude_data_dir", str(Path.home() / ".claude")))
    last_effort = config.get("last_sync", {}).get("effort_usage")
    effort = collect_effort_usage(claude_dir, since=since_from_last_sync(last_effort))
    if effort:
        r = sync_effort_usage(effort, machine_id, client)
        results["effort_usage"] = r.records_upserted
        for err in r.errors:
            logger.warning("effort_usage error: %s", err)

    # Plan limits (Claude's usage source, else the status line log)
    rate_data = collect_rate_limits(claude_dir, plan_usage=config.get("features", {}).get("plan_usage", True))
    if rate_data:
        r = sync_rate_limits(rate_data, machine_id, client)
        results["rate_limits"] = r.records_upserted

    # Stats extra
    stats = read_stats_cache(claude_dir)
    if stats:
        r = sync_stats_extra(stats, machine_id, client)
        results["stats_extra"] = r.records_upserted

    # Blocks
    blocks = collect_blocks_usage()
    if blocks:
        r = sync_blocks(blocks, machine_id, client)
        results["blocks"] = r.records_upserted

    return results


def run_daemon(interval_minutes: int = 15, verbose: bool = False) -> None:
    """Main daemon loop with exponential backoff on failures."""
    _setup_logging(verbose)

    config = load_config()
    machine_name = config.get("machine_name", "unknown")

    # If hooks are configured, use 60-minute backup interval
    if config.get("features", {}).get("hooks_configured"):
        effective_interval = max(interval_minutes, 60)
        if effective_interval != interval_minutes:
            logger.info(
                "Hooks detected — using %dm backup interval (was %dm)",
                effective_interval, interval_minutes,
            )
            interval_minutes = effective_interval

    logger.info(
        "Daemon starting: machine=%s interval=%dm",
        machine_name, interval_minutes,
    )

    shutdown_requested = False

    def _handle_signal(signum: int, _frame: Any) -> None:
        nonlocal shutdown_requested
        sig_name = signal.Signals(signum).name
        logger.info("Received %s, shutting down gracefully...", sig_name)
        shutdown_requested = True

    signal.signal(signal.SIGINT, _handle_signal)
    signal.signal(signal.SIGTERM, _handle_signal)

    consecutive_failures = 0
    max_backoff = 3600  # 1 hour max

    from .limits_watch import LimitsWatcher

    watcher = LimitsWatcher()

    while not shutdown_requested:
        try:
            # Reload config each cycle (picks up changes)
            config = load_config()
            logger.info("Starting sync cycle...")

            results = _run_sync_cycle(config, interval_minutes)

            total = sum(results.values())
            logger.info(
                "Sync complete: %d records (%s)",
                total,
                ", ".join(f"{k}={v}" for k, v in results.items()),
            )
            consecutive_failures = 0

        except Exception as e:
            consecutive_failures += 1
            backoff = min(
                interval_minutes * 60 * (2 ** (consecutive_failures - 1)),
                max_backoff,
            )
            logger.error(
                "Sync failed (attempt %d): %s. Retrying in %ds",
                consecutive_failures, e, backoff,
            )
            _wait(backoff, lambda: shutdown_requested, interval_minutes, verbose, watcher)
            continue

        # Sleep until next cycle
        sleep_seconds = interval_minutes * 60
        logger.debug("Next sync in %dm", interval_minutes)
        _wait(sleep_seconds, lambda: shutdown_requested, interval_minutes, verbose, watcher)

    logger.info("Daemon stopped.")


UPDATE_CHECK_EVERY_S = 60


def _wait(seconds: float, should_stop: Any, interval_minutes: int, verbose: bool, watcher: Any = None) -> None:
    """Sleep until the next sync. Once a minute: look for update requests, and let
    the limits watcher check whether the plan limits moved (see limits_watch.py)."""
    from .updater import check_and_update, restart_daemon

    end = time.monotonic() + seconds
    while not should_stop():
        try:
            cfg = load_config()
        except (OSError, ValueError) as e:  # missing or unreadable for a moment
            logger.warning("Could not read config, retrying in a minute: %s", e)
            cfg = None
        if cfg is not None:
            if check_and_update(cfg):
                logger.info("Restarting on the new version...")
                restart_daemon(interval_minutes, verbose)
                return
            if watcher is not None:
                watcher.tick(cfg)
        left = end - time.monotonic()
        if left <= 0:
            return
        _sleep_interruptible(min(UPDATE_CHECK_EVERY_S, left), should_stop)


def _sleep_interruptible(seconds: float, should_stop: Any) -> None:
    """Sleep in 1-second increments to allow graceful shutdown."""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if should_stop():
            break
        time.sleep(min(1.0, end - time.monotonic()))


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser()
    parser.add_argument("interval", type=int, nargs="?", default=15)
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()
    run_daemon(interval_minutes=args.interval, verbose=args.verbose)
