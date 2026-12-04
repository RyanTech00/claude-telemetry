"""Shared test setup: never install or run real Node tools from tests."""

import pytest


@pytest.fixture(autouse=True)
def _fake_ccusage(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        "claude_telemetry.collector.ccusage_command",
        lambda *args: ["ccusage", "claude", *args],
    )
