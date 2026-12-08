"""Small CLI helpers."""

from __future__ import annotations

import pytest

pytest.importorskip("click")

from claude_telemetry.cli import _short_model  # noqa: E402


@pytest.mark.parametrize(("model", "short"), [
    ("claude-opus-4-5-20251101", "opus-4-5"),
    ("claude-sonnet-4-8", "sonnet-4-8"),
    ("claude-3-5-haiku-20241022", "3-5-haiku"),
    ("<synthetic>", "<synthetic>"),
])
def test_short_model(model: str, short: str) -> None:
    assert _short_model(model) == short
