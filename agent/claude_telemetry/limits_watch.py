"""Keep the dashboard's plan limits fresh between syncs.

Limits change on Anthropic's side: using the Claude app, claude.ai or Cowork,
or a free limit reset. Nothing on this computer changes when they do, and
Anthropic doesn't tell third-party tools, so there is nothing to wait on. The
daemon asks instead, cheaply:

- every NORMAL_S, every FAST_S for a while after something changed, and every
  IDLE_S once nothing has moved for an hour (unless a limit is at HOT_PERCENT+);
- backing off up to MAX_BACKOFF_S when Anthropic answers 429;
- reusing a reading another process (a hook, `sync`) took a moment ago.

A new rate_limits row is written only when what the dashboard shows changed.
Otherwise the row already holding these values gets details.checked_at, so the
dashboard can say how recent the reading is without a row every few minutes.
"""

from __future__ import annotations

import logging
import time
from datetime import datetime, timezone
from typing import Any, Callable

from . import plan_usage

# A child of the daemon logger, so its lines land in logs/daemon.log.
log = logging.getLogger("claude-telemetry-daemon.limits")

FAST_S = 120
NORMAL_S = 300
IDLE_S = 900
MAX_BACKOFF_S = 3600
RECENT_CHANGE_S = 900
IDLE_AFTER_S = 3600
HOT_PERCENT = 80.0


def enabled(config: dict[str, Any]) -> bool:
    f = config.get("features", {}) or {}
    return (
        f.get("plan_usage", True) is not False
        and f.get("limits_watch", True) is not False
        and bool(config.get("machine_id") and config.get("supabase_url") and config.get("supabase_service_key"))
    )


def _top_percent(reading: dict[str, Any]) -> float:
    values = [reading.get("window_5h_percent"), reading.get("window_1w_percent")]
    values += [x.get("percent") for x in (reading.get("details") or {}).get("limits") or [] if isinstance(x, dict)]
    return max([float(v) for v in values if isinstance(v, (int, float))] or [0.0])


class LimitsWatcher:
    def __init__(self, clock: Callable[[], float] = time.time, client_factory: Callable[[dict[str, Any]], Any] | None = None) -> None:
        self.clock = clock
        self.next_at = 0.0
        self.backoff = 0.0
        self.last_change = clock() - RECENT_CHANGE_S
        self._client: Any = None
        self._client_factory = client_factory

    def _db(self, config: dict[str, Any]) -> Any:
        if self._client is None:
            if self._client_factory is not None:
                self._client = self._client_factory(config)
            else:
                from supabase import create_client

                self._client = create_client(config["supabase_url"], config["supabase_service_key"])
        return self._client

    def interval(self, reading: dict[str, Any], now: float) -> float:
        if now - self.last_change < RECENT_CHANGE_S:
            return FAST_S
        if now - self.last_change > IDLE_AFTER_S and _top_percent(reading) < HOT_PERCENT:
            return IDLE_S
        return NORMAL_S

    def tick(self, config: dict[str, Any]) -> str:
        """Check once if it's time. Returns what happened (for logs and tests). Never raises."""
        now = self.clock()
        if now < self.next_at:
            return "waiting"
        if not enabled(config):
            self.next_at = now + IDLE_S
            return "off"
        try:
            return self._check(config, now)
        except Exception as e:  # never break the daemon over this
            log.warning("Limits watch: %s", type(e).__name__)
            self.next_at = now + NORMAL_S
            return "error"

    def _check(self, config: dict[str, Any], now: float) -> str:
        prev = plan_usage.last_reading()
        reading = plan_usage.read_plan_usage(max_age_s=FAST_S)
        if reading is None:
            if plan_usage.last_status == 429:
                self.backoff = min(max(self.backoff * 2, NORMAL_S), MAX_BACKOFF_S)
                self.next_at = now + self.backoff
                log.info("Limits watch: Anthropic asks to slow down, next check in %dm", self.backoff // 60)
                return "throttled"
            self.next_at = now + IDLE_S  # no login, offline...
            return "unavailable"
        self.backoff = 0.0

        if prev and reading == prev.get("result"):
            # Another process read them a moment ago and stored them itself.
            self.next_at = prev["at"] + self.interval(reading, now)
            return "shared"

        sig = plan_usage.reading_signature(reading)
        machine_id = config["machine_id"]
        marked = False
        if prev and prev.get("signature") == sig and prev.get("stored_timestamp"):
            stored = prev["stored_timestamp"]
            checked = datetime.fromtimestamp(now, timezone.utc).replace(microsecond=0).isoformat()
            details = {**(reading.get("details") or {}), "checked_at": checked}
            res = self._db(config).table("rate_limits").update({"details": details}).eq("machine_id", machine_id).eq("timestamp", stored).execute()
            # No such row (read by `status`, a sync that failed, retention...): store the reading instead.
            marked = bool(getattr(res, "data", None))
            if marked:
                plan_usage.remember(reading, stored_timestamp=stored, at=now)
                result = "unchanged"
        if not marked:
            from .models import RateLimit
            from .sync import sync_rate_limits

            r = sync_rate_limits([RateLimit(**reading)], machine_id, self._db(config), log=False)
            if r.errors:
                log.warning("Limits watch: could not store the new reading")
                self.next_at = now + NORMAL_S
                return "error"
            self.last_change = now
            log.info("Limits watch: limits changed (5h %s%%, week %s%%)", reading.get("window_5h_percent"), reading.get("window_1w_percent"))
            result = "written"
        self.next_at = now + self.interval(reading, now)
        return result
