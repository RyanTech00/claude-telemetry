"""Tests for the collector module."""

import json
from pathlib import Path
from unittest.mock import patch, MagicMock

import pytest

from claude_telemetry.collector import (
    collect_daily_usage,
    collect_session_usage,
    collect_rate_limits,
    _detect_subagent,
    _session_id_to_project,
    CollectorError,
)

FIXTURES = Path(__file__).parent / "fixtures"


def _load_fixture(name: str) -> str:
    return (FIXTURES / name).read_text()


class TestCollectDailyUsage:
    @patch("claude_telemetry.collector._run_command")
    def test_parses_daily_instances(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("daily_instances.json")

        records = collect_daily_usage()

        # 2 models for day 1 of project 1, 1 model for day 2, 1 model for paperclip
        assert len(records) == 4

        # Check first record (sonnet on day 1)
        sonnet = [r for r in records if r.model == "claude-sonnet-4-6" and r.date == "2026-04-01"]
        assert len(sonnet) == 1
        assert sonnet[0].input_tokens == 1235
        assert sonnet[0].output_tokens == 23586
        assert sonnet[0].cost_usd == 5.7333

        # Check opus record
        opus = [r for r in records if r.model == "claude-opus-4-6" and r.date == "2026-04-01" and r.project != "Paperclip"]
        assert len(opus) == 1
        assert opus[0].cost_usd == 3.1182

    @patch("claude_telemetry.collector._run_command")
    def test_paperclip_grouped_as_project(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("daily_instances.json")

        records = collect_daily_usage()
        paperclip = [r for r in records if r.project == "Paperclip"]
        assert len(paperclip) == 1
        assert paperclip[0].cost_usd == 0.25

    @patch("claude_telemetry.collector._run_command")
    def test_passes_since_flag(self, mock_run: MagicMock) -> None:
        mock_run.return_value = '{"projects": {}}'

        collect_daily_usage(since="20260401")

        call_args = mock_run.call_args[0][0]
        assert "--since" in call_args
        assert "20260401" in call_args

    @patch("claude_telemetry.collector._run_command")
    def test_calculates_total_tokens(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("daily_instances.json")

        records = collect_daily_usage()
        for r in records:
            expected = r.input_tokens + r.output_tokens + r.cache_creation_tokens + r.cache_read_tokens
            assert r.total_tokens == expected

    @patch("claude_telemetry.collector._run_command")
    def test_raises_on_command_failure(self, mock_run: MagicMock) -> None:
        mock_run.side_effect = CollectorError("ccusage daily failed")

        with pytest.raises(CollectorError):
            collect_daily_usage()


class TestCollectSessionUsage:
    @patch("claude_telemetry.collector._run_command")
    def test_parses_sessions(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("session_output.json")

        records = collect_session_usage()

        assert len(records) == 2
        assert records[0].session_id == "C--Users-TestUser-Documents-my-project"
        assert records[0].total_tokens == 623000
        assert records[0].cost_usd == 4.5
        assert records[0].models == ["claude-opus-4-6", "claude-sonnet-4-6"]

    @patch("claude_telemetry.collector._run_command")
    def test_detects_subagent(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("session_output.json")

        records = collect_session_usage()

        regular = records[0]
        paperclip = records[1]
        assert regular.is_subagent is False
        assert paperclip.is_subagent is True
        assert paperclip.project == "Paperclip"

    @patch("claude_telemetry.collector._run_command")
    def test_project_from_project_path(self, mock_run: MagicMock) -> None:
        # ccusage >= 20: sessionId is the session UUID, the folder is in projectPath.
        mock_run.return_value = json.dumps({"sessions": [
            {"sessionId": "84e0b3c1-1111-2222-3333-885755716d4e",
             "projectPath": "C--Users-TestUser-Documents-my-project", "totalCost": 1.0},
            {"sessionId": "agent-x",
             "projectPath": "C--Users-TestUser--paperclip-instances-default-workspaces-abc\\sess-a",
             "totalCost": 1.0},
        ]})
        records = collect_session_usage()
        assert records[0].project == "my-project"
        assert records[0].is_subagent is False
        assert records[1].project == "Paperclip"
        assert records[1].is_subagent is True

    @patch("claude_telemetry.collector._run_command")
    def test_preserves_last_activity(self, mock_run: MagicMock) -> None:
        mock_run.return_value = _load_fixture("session_output.json")

        records = collect_session_usage()
        assert records[0].last_activity_at == "2026-04-01"


class TestCollectRateLimits:
    def test_returns_none_without_statusline_log(self, tmp_path: Path) -> None:
        assert collect_rate_limits(tmp_path) is None

    def test_reads_latest_record(self, tmp_path: Path) -> None:
        old = {"ts": 1775000000, "data": {"rate_limits": {"five_hour": {"used_percentage": 3}}}}
        new = {"ts": 1775600000, "data": {
            "rate_limits": {"five_hour": {"used_percentage": 15.5}, "seven_day": {"used_percentage": 8.2}},
            "cost": {"total_cost_usd": 1.5, "total_duration_ms": 3600000},
        }}
        lines = [json.dumps(old), json.dumps(new)]
        (tmp_path / "statusline.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")

        result = collect_rate_limits(tmp_path)
        assert result is not None and len(result) == 1
        assert result[0].window_5h_percent == 15.5
        assert result[0].window_1w_percent == 8.2
        assert result[0].session_cost_usd == 1.5
        assert result[0].session_duration_seconds == 3600
        assert result[0].timestamp.startswith("2026-04-07")

    def test_reads_legacy_raw_lines_and_skips_garbage(self, tmp_path: Path) -> None:
        raw = {"rate_limits": {
            "five_hour": {"used_percentage": 8, "resets_at": 1775664000},
            "seven_day": {"used_percentage": 49, "resets_at": 1775811600},
        }}
        lines = ["﻿" + json.dumps(raw), "not json", '{"no": "limits"}']
        (tmp_path / "statusline.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")
        result = collect_rate_limits(tmp_path)
        assert result is not None
        assert result[0].window_5h_percent == 8
        assert result[0].window_1w_percent == 49
        # Dated by when its window reset (2026-04-08 16:00 UTC), not by the file's mtime.
        assert result[0].timestamp.startswith("2026-04-08T16:00")

    def test_legacy_line_without_reset_time_is_ignored(self, tmp_path: Path) -> None:
        raw = {"rate_limits": {"five_hour": {"used_percentage": 8}, "seven_day": {"used_percentage": 49}}}
        (tmp_path / "statusline.jsonl").write_text(json.dumps(raw) + "\n", encoding="utf-8")
        assert collect_rate_limits(tmp_path) is None

    def test_ccusage_called_with_claude_subcommand(self) -> None:
        with patch("claude_telemetry.collector._run_command", return_value='{"projects": {}}') as run:
            collect_daily_usage(since="20260401")
        cmd = run.call_args[0][0]
        assert cmd[:3] == ["ccusage", "claude", "daily"]
        assert "--instances" in cmd


class TestHelpers:
    def test_detect_subagent_paperclip(self) -> None:
        assert _detect_subagent("C--Users-TestUser--paperclip-instances-default-workspaces-abc123") is True

    def test_detect_subagent_regular(self) -> None:
        assert _detect_subagent("C--Users-TestUser-Documents-my-project") is False

    def test_session_id_to_project_documents(self) -> None:
        result = _session_id_to_project("C--Users-TestUser-Documents-my-project")
        assert result == "my-project"

    def test_session_id_to_project_paperclip(self) -> None:
        result = _session_id_to_project("C--Users-TestUser--paperclip-instances-default-workspaces-abc123")
        assert result == "Paperclip"

    def test_session_id_to_project_projects_dir(self) -> None:
        result = _session_id_to_project("C--Users-TestUser-Projects-my-app")
        assert result == "my-app"


class TestNoConsoleWindow:
    def test_ccusage_runs_without_a_console_window(self) -> None:
        """The daemon and hook run under pythonw; node must not pop a terminal open."""
        import os
        import subprocess
        from claude_telemetry import collector

        result = MagicMock(returncode=0, stdout="{}", stderr="")
        with patch.object(collector.subprocess, "run", return_value=result) as run:
            collector._run_command(["ccusage", "claude", "daily"])
        kwargs = run.call_args.kwargs
        if os.name == "nt":
            assert kwargs["creationflags"] == subprocess.CREATE_NO_WINDOW
        else:
            assert "creationflags" not in kwargs
