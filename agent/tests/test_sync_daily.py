"""v0.4.1 fixes: daily rows that share a project are summed, the cutoff is the local day,
stats-cache v4 keys, and config writes that never leave a half-written file."""

from __future__ import annotations

import json
from datetime import date, timedelta
from pathlib import Path
from typing import Any

import pytest

pytest.importorskip("supabase")

from claude_telemetry import config as config_mod  # noqa: E402
from claude_telemetry import sync as sync_mod  # noqa: E402
from claude_telemetry.extras import read_stats_cache  # noqa: E402
from claude_telemetry.models import DailyUsage  # noqa: E402


class _Table:
    def __init__(self, sink: list) -> None:
        self.sink = sink

    def upsert(self, rows: list[dict], on_conflict: str) -> "_Table":
        self.sink.extend(rows)
        return self

    def execute(self) -> None:
        return None


class _Client:
    def __init__(self) -> None:
        self.rows: list[dict] = []

    def table(self, name: str) -> _Table:
        return _Table(self.rows)


def _day(d: str, project: str, cost: float, tokens: int) -> DailyUsage:
    return DailyUsage(date=d, project=project, model="claude-opus-5", input_tokens=tokens,
                      output_tokens=0, cache_creation_tokens=0, cache_read_tokens=0,
                      total_tokens=tokens, cost_usd=cost)


def _sync(records: list[DailyUsage], last_sync: str | None, monkeypatch: pytest.MonkeyPatch) -> list[dict]:
    monkeypatch.setattr(sync_mod, "get_last_sync", lambda source: last_sync)
    monkeypatch.setattr(sync_mod, "update_last_sync", lambda *a: None)
    client = _Client()
    sync_mod.sync_daily_usage(records, "m1", client)
    return client.rows


def test_rows_for_one_project_are_summed(monkeypatch: pytest.MonkeyPatch) -> None:
    # Two paperclip-instances folders both become "Paperclip" on the same day.
    rows = _sync([_day("2026-12-01", "Paperclip", 2.0, 100), _day("2026-12-01", "Paperclip", 3.0, 50)],
                 None, monkeypatch)
    assert len(rows) == 1
    assert rows[0]["cost_usd"] == pytest.approx(5.0)
    assert rows[0]["total_tokens"] == 150


def test_cutoff_keeps_the_local_day_before_the_last_sync(monkeypatch: pytest.MonkeyPatch) -> None:
    last = "2026-12-08T00:30:00+00:00"
    local = sync_mod.since_from_last_sync(last)
    assert local is not None
    before = (date.fromisoformat(local) - timedelta(days=1)).isoformat()
    rows = _sync([_day(before, "a", 1.0, 1), _day(local, "a", 1.0, 1)], last, monkeypatch)
    assert [r["date"] for r in rows] == [local]


def test_stats_cache_v4_longest_session(tmp_path: Path) -> None:
    (tmp_path / "stats-cache.json").write_text(json.dumps({
        "version": 4, "totalSessions": 3,
        "longestSession": {"sessionId": "x", "messageCount": 461, "duration": 3313475746},
    }), encoding="utf-8")
    stats = read_stats_cache(tmp_path)
    assert stats is not None
    assert stats.longest_session_messages == 461
    assert stats.longest_session_duration_ms == 3313475746


def test_save_config_replaces_the_file_whole(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(config_mod, "CONFIG_DIR", tmp_path)
    monkeypatch.setattr(config_mod, "CONFIG_FILE", tmp_path / "config.json")
    cfg: dict[str, Any] = {"machine_id": "m1", "name": "pc-ção"}
    config_mod.save_config(cfg)
    config_mod.save_config({**cfg, "x": 1})
    assert config_mod.load_config() == {**cfg, "x": 1}
    assert [p.name for p in tmp_path.iterdir()] == ["config.json"]  # no temp file left
