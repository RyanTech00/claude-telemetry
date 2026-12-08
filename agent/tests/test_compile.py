"""Every module compiles, including the ones no other test imports (mcp_server)."""

from __future__ import annotations

import py_compile
from pathlib import Path

import pytest

PACKAGE = Path(__file__).resolve().parent.parent / "claude_telemetry"


@pytest.mark.parametrize("path", sorted(PACKAGE.rglob("*.py")), ids=lambda p: p.name)
def test_module_compiles(path: Path) -> None:
    py_compile.compile(str(path), doraise=True)
