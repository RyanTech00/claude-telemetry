"""Shared test setup: never install or run real Node tools from tests."""

import pytest


@pytest.fixture(autouse=True)
def _fake_ccusage(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        "claude_telemetry.collector.ccusage_command",
        lambda *args: ["ccusage", "claude", *args],
    )


@pytest.fixture(autouse=True)
def _no_plan_usage(monkeypatch: pytest.MonkeyPatch, request: pytest.FixtureRequest) -> None:
    """Never call Anthropic with the developer's real Claude login from tests."""
    if request.node.get_closest_marker("real_plan_usage"):
        return
    monkeypatch.setattr("claude_telemetry.plan_usage.read_plan_usage", lambda *a, **k: None)


@pytest.fixture(autouse=True)
def _private_plan_usage_files(monkeypatch: pytest.MonkeyPatch, tmp_path) -> None:  # noqa: ANN001
    """The shared last reading and its lock live in the test's own folder."""
    monkeypatch.setattr("claude_telemetry.plan_usage._READ_LOCK", tmp_path / ".plan_usage_read.lock")
    monkeypatch.setattr("claude_telemetry.plan_usage._LAST_READING", tmp_path / "plan_usage_last.json")
