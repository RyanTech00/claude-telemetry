"""Plan limits kept fresh between syncs (limits_watch.py) and the shared reading in plan_usage.py."""

from __future__ import annotations

import json
import threading
import time
from datetime import datetime, timezone
from typing import Any

import pytest

from claude_telemetry import plan_usage
from claude_telemetry.limits_watch import FAST_S, IDLE_S, MAX_BACKOFF_S, NORMAL_S, LimitsWatcher

from .test_plan_usage import ACCESS, REFRESH, login, http  # noqa: F401  (fixtures)

T0 = 1_796_000_000.0
CONFIG = {"machine_id": "m1", "supabase_url": "https://x.supabase.co", "supabase_service_key": "svc", "features": {}}


def iso(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).replace(microsecond=0).isoformat()


def reading(t: float, five: float = 4.5, week: float = 0.2, ms: str = "010005", plan: str = "Max 5x") -> dict[str, Any]:
    return {
        "timestamp": iso(t), "window_5h_percent": five, "window_1w_percent": week,
        "session_cost_usd": None, "session_duration_seconds": None, "source": "claude",
        "five_hour_resets_at": f"2026-12-04T19:20:00.{ms}+00:00",
        "seven_day_resets_at": f"2026-12-05T18:00:00.{ms}+00:00",
        "details": {
            "limits": [
                {"kind": "session", "group": "session", "model": None, "percent": five, "surface": None,
                 "severity": "normal", "is_active": True, "resets_at": f"2026-12-04T19:20:00.{ms}+00:00"},
                {"kind": "weekly_all", "group": "weekly", "model": None, "percent": week, "surface": None,
                 "severity": "normal", "is_active": False, "resets_at": f"2026-12-05T18:00:00.{ms}+00:00"},
            ],
            "breakdown": {"rows": [{"key": "claude_code", "name": "Claude Code", "percent": 84.0, "percent_of_limit": 0.2}]},
            "extra_usage": {"enabled": False},
            "subscription": {"plan": plan, "status": "active", "billing_issue": False, "paused": False},
        },
    }


# ---------------------------------------------------------------- signature

class TestSignature:
    def test_same_values_same_signature(self) -> None:
        a, b = reading(T0, ms="010005"), reading(T0 + 300, ms="596510")
        b["details"]["checked_at"] = iso(T0 + 300)
        assert plan_usage.reading_signature(a) == plan_usage.reading_signature(b), "time taken, ms jitter and checked_at don't count"

    def test_reset_times_a_moment_apart_are_the_same_minute(self) -> None:
        a, b = reading(T0), reading(T0)
        b["seven_day_resets_at"] = "2026-12-05T17:59:59.596510+00:00"
        b["details"]["limits"][1]["resets_at"] = "2026-12-05T17:59:59.596510+00:00"
        assert plan_usage.reading_signature(a) == plan_usage.reading_signature(b)

    @pytest.mark.parametrize("change", [
        lambda r: r.update(window_1w_percent=90.8),
        lambda r: r["details"]["limits"][1].update(percent=90.8),
        lambda r: r["details"]["limits"][1].update(severity="critical"),
        lambda r: r.update(seven_day_resets_at="2026-12-12T18:00:00+00:00"),
        lambda r: r["details"]["breakdown"]["rows"][0].update(percent=70.0),
        lambda r: r["details"]["extra_usage"].update(enabled=True),
        lambda r: r["details"]["subscription"].update(status="past_due"),
    ])
    def test_what_the_dashboard_shows_counts(self, change) -> None:  # noqa: ANN001
        a, b = reading(T0), reading(T0)
        change(b)
        assert plan_usage.reading_signature(a) != plan_usage.reading_signature(b)


# ---------------------------------------------------------------- shared reading and its lock

@pytest.mark.real_plan_usage
class TestSharedReading:
    def test_a_fresh_reading_is_shared(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        a = plan_usage.read_plan_usage()
        b = plan_usage.read_plan_usage()
        assert a == b and http.urls().count(plan_usage.USAGE_URL) == 1, "the second caller reuses the first answer"
        plan_usage.read_plan_usage(max_age_s=0)
        assert http.urls().count(plan_usage.USAGE_URL) == 2

    def test_an_old_reading_is_not_shared(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        r = plan_usage.read_plan_usage()
        plan_usage.remember(r, at=time.time() - plan_usage.SHARE_S - 1)
        plan_usage.read_plan_usage()
        assert http.urls().count(plan_usage.USAGE_URL) == 2

    def test_same_values_keep_the_row_that_holds_them(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        first = plan_usage.read_plan_usage()
        plan_usage.remember(first, stored_timestamp="2026-12-04T10:00:00+00:00", at=time.time() - 600)
        plan_usage.read_plan_usage()
        assert plan_usage.last_reading()["stored_timestamp"] == "2026-12-04T10:00:00+00:00"

    def test_the_shared_file_never_holds_the_login(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        plan_usage.read_plan_usage()
        text = plan_usage._LAST_READING.read_text(encoding="utf-8")
        assert ACCESS not in text and REFRESH not in text and "accessToken" not in text

    def test_429_is_remembered_for_the_backoff(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        http.usage_status = 429
        assert plan_usage.read_plan_usage() is None and plan_usage.last_status == 429
        assert not plan_usage._READ_LOCK.exists(), "lock released"

    def test_one_at_a_time_and_the_waiting_one_reuses_the_answer(self, login, http) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        # Another process is asking right now (holds the lock), and answers in 0.6 s.
        assert plan_usage._acquire_lock(path=plan_usage._READ_LOCK)
        theirs = reading(time.time(), week=33.3)

        def other() -> None:
            time.sleep(0.6)
            plan_usage.remember(theirs)
            plan_usage._release_lock(plan_usage._READ_LOCK)

        threading.Thread(target=other).start()
        start = time.monotonic()
        mine = plan_usage.read_plan_usage()
        assert time.monotonic() - start >= 0.5, "waited for the other process"
        assert mine == theirs and http.calls == [], "and used its answer instead of asking again"

    def test_a_stale_lock_doesnt_block_forever(self, login, http, monkeypatch) -> None:  # noqa: ANN001,F811
        _, write = login
        write(expires_in_ms=3_600_000)
        lock = plan_usage._READ_LOCK
        lock.write_text("")
        old = time.time() - plan_usage.TIMEOUT * 3 - 5
        import os
        os.utime(lock, (old, old))
        assert plan_usage.read_plan_usage() is not None
        assert http.urls().count(plan_usage.USAGE_URL) == 1


# ---------------------------------------------------------------- the watcher

class Clock:
    def __init__(self) -> None:
        self.t = T0

    def __call__(self) -> float:
        return self.t


class FakeQuery:
    def __init__(self, db: "FakeDb", table: str) -> None:
        self.db, self.table, self.filters, self.op, self.payload = db, table, [], "select", None

    def upsert(self, rows: list[dict[str, Any]], on_conflict: str = "") -> "FakeQuery":
        self.op, self.payload = "upsert", rows
        return self

    def insert(self, row: Any) -> "FakeQuery":
        self.op, self.payload = "insert", row
        return self

    def update(self, payload: dict[str, Any]) -> "FakeQuery":
        self.op, self.payload = "update", payload
        return self

    def eq(self, col: str, val: Any) -> "FakeQuery":
        self.filters.append((col, val))
        return self

    def execute(self) -> Any:
        if self.db.fail:
            raise RuntimeError("database down")
        rows = self.db.tables.setdefault(self.table, [])
        if self.op == "upsert":
            for r in self.payload:
                rows[:] = [x for x in rows if not (x["machine_id"] == r["machine_id"] and x["timestamp"] == r["timestamp"])]
                rows.append(json.loads(json.dumps(r)))
        elif self.op == "insert":
            rows.append(self.payload)
        elif self.op == "update":
            hit = [x for x in rows if all(x.get(c) == v for c, v in self.filters)]
            for x in hit:
                x.update(json.loads(json.dumps(self.payload)))
            self.db.updates.append((self.table, list(self.filters)))
            return type("R", (), {"data": hit})()
        return type("R", (), {"data": []})()


class FakeDb:
    def __init__(self) -> None:
        self.tables: dict[str, list[dict[str, Any]]] = {}
        self.updates: list[Any] = []
        self.fail = False

    def table(self, name: str) -> FakeQuery:
        return FakeQuery(self, name)


class FakeClaude:
    """Stands in for read_plan_usage: shares fresh readings like the real one."""

    def __init__(self, clock: Clock) -> None:
        self.clock, self.calls, self.status = clock, 0, 200
        self.five, self.week = 4.5, 0.2

    def __call__(self, max_age_s: float = plan_usage.SHARE_S) -> dict[str, Any] | None:
        prev = plan_usage.last_reading()
        if prev and 0 <= self.clock() - prev["at"] < max_age_s:
            return prev["result"]
        self.calls += 1
        plan_usage.last_status = self.status
        if self.status != 200:
            return None
        r = reading(self.clock(), five=self.five, week=self.week)
        plan_usage.remember(r, at=self.clock())
        return r


@pytest.fixture
def world(monkeypatch: pytest.MonkeyPatch):
    clock, db = Clock(), FakeDb()
    claude = FakeClaude(clock)
    monkeypatch.setattr(plan_usage, "read_plan_usage", claude)
    monkeypatch.setattr("claude_telemetry.sync.update_last_sync", lambda *a, **k: None)
    watcher = LimitsWatcher(clock=clock, client_factory=lambda cfg: db)
    return clock, db, claude, watcher


def rows(db: FakeDb) -> list[dict[str, Any]]:
    return db.tables.get("rate_limits", [])


def later(clock: Clock, watcher: LimitsWatcher) -> None:
    clock.t = watcher.next_at


class TestWatcher:
    def test_first_reading_is_stored(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        assert w.tick(CONFIG) == "written"
        assert len(rows(db)) == 1 and rows(db)[0]["machine_id"] == "m1" and rows(db)[0]["window_1w_percent"] == 0.2
        assert "sync_log" not in db.tables, "no sync_log row for every check"

    def test_waits_for_its_time(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        w.tick(CONFIG)
        clock.t += 60
        assert w.tick(CONFIG) == "waiting" and claude.calls == 1

    def test_unchanged_marks_the_stored_row_as_checked(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        w.tick(CONFIG)
        first = rows(db)[0]["timestamp"]
        for _ in range(3):
            later(clock, w)
            assert w.tick(CONFIG) == "unchanged"
        assert len(rows(db)) == 1, "no new row while nothing changes"
        assert rows(db)[0]["details"]["checked_at"] == iso(clock.t)
        assert db.updates[-1] == ("rate_limits", [("machine_id", "m1"), ("timestamp", first)])

    def test_a_reading_nobody_stored_is_stored_not_marked(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        claude()  # e.g. `cc-telemetry status`: read Claude, stored nothing
        later(clock, w)
        clock.t += FAST_S
        assert w.tick(CONFIG) == "written" and len(rows(db)) == 1
        later(clock, w)
        assert w.tick(CONFIG) == "unchanged" and len(rows(db)) == 1

    def test_a_reset_is_stored_at_once(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        claude.week = 90.8
        w.tick(CONFIG)
        later(clock, w)
        claude.week = 0.2  # a free limit reset in the Claude app
        assert w.tick(CONFIG) == "written"
        assert [r["window_1w_percent"] for r in rows(db)] == [90.8, 0.2]
        assert w.next_at - clock.t == FAST_S, "looks again soon after a change"

    def test_pace_slows_when_nothing_moves(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        w.tick(CONFIG)
        intervals = []
        for _ in range(30):
            later(clock, w)
            start = clock.t
            w.tick(CONFIG)
            intervals.append(w.next_at - start)
        # Soon after the first reading, then the normal pace, then slower once nothing moved for an hour.
        assert intervals[0] == FAST_S and NORMAL_S in intervals and intervals[-1] == IDLE_S and max(intervals) == IDLE_S
        assert intervals == sorted(intervals), "never speeds up while nothing changes"

    def test_a_limit_near_full_keeps_the_normal_pace(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        claude.week = 91.0
        w.tick(CONFIG)
        for _ in range(30):
            later(clock, w)
            w.tick(CONFIG)
        assert w.next_at - clock.t == NORMAL_S

    def test_backs_off_when_anthropic_says_slow_down(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        claude.status = 429
        waits = []
        for _ in range(6):
            assert w.tick(CONFIG) == "throttled"
            waits.append(w.next_at - clock.t)
            later(clock, w)
        assert waits == [NORMAL_S, 600, 1200, 2400, MAX_BACKOFF_S, MAX_BACKOFF_S]
        claude.status = 200
        assert w.tick(CONFIG) == "written" and w.backoff == 0

    def test_no_login_checks_rarely(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        claude.status = 401
        assert w.tick(CONFIG) == "unavailable" and w.next_at - clock.t == IDLE_S and rows(db) == []

    def test_reuses_a_reading_another_process_just_took(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        w.tick(CONFIG)
        later(clock, w)
        # A hook synced 10 s ago: it read Claude and stored the row itself.
        clock.t -= 10
        claude()
        clock.t += 10
        calls = claude.calls
        assert w.tick(CONFIG) == "shared" and claude.calls == calls and len(db.updates) == 0

    @pytest.mark.parametrize("features", [{"limits_watch": False}, {"plan_usage": False}])
    def test_can_be_turned_off(self, world, features) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        assert w.tick({**CONFIG, "features": features}) == "off" and claude.calls == 0

    def test_database_trouble_never_breaks_the_daemon(self, world) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        db.fail = True
        assert w.tick(CONFIG) == "error"
        later(clock, w)
        db.fail = False
        assert w.tick(CONFIG) in ("written", "unchanged")

    def test_unexpected_errors_never_break_the_daemon(self, world, monkeypatch) -> None:  # noqa: ANN001
        clock, db, claude, w = world
        monkeypatch.setattr(plan_usage, "read_plan_usage", lambda **k: 1 / 0)
        assert w.tick(CONFIG) == "error" and w.next_at - clock.t == NORMAL_S


class TestDaemon:
    def test_the_daemon_lets_the_watcher_check_while_it_waits(self, monkeypatch) -> None:  # noqa: ANN001
        from claude_telemetry import daemon

        ticks: list[Any] = []
        monkeypatch.setattr("claude_telemetry.updater.check_and_update", lambda cfg: False)
        monkeypatch.setattr(daemon, "load_config", lambda: CONFIG)
        monkeypatch.setattr(daemon, "UPDATE_CHECK_EVERY_S", 0.05)
        watcher = type("W", (), {"tick": lambda self, cfg: ticks.append(cfg)})()
        daemon._wait(0.2, lambda: False, 60, False, watcher)
        assert len(ticks) >= 3 and ticks[0] is CONFIG
