"""Claude Code status line: records rate limits and shows a short summary.

Claude Code runs the statusLine command with a JSON object on stdin that
includes `rate_limits` (5-hour and 7-day usage). We append it to
~/.claude/statusline.jsonl, which the agent reads on every sync, and print a
one-line summary for the status bar. No external tool is needed.

    python -m claude_telemetry.statusline
"""

from __future__ import annotations

import json
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

STATUSLINE_MODULE = "claude_telemetry.statusline"
_MAX_BYTES = 2_000_000  # keep the log small: trimmed to the newest half when larger


def log_path(claude_dir: Path | None = None) -> Path:
    return (claude_dir or Path.home() / ".claude") / "statusline.jsonl"


def _pct(rl: dict[str, Any], key: str) -> float | None:
    v = (rl.get(key) or {}).get("used_percentage")
    return float(v) if isinstance(v, (int, float)) else None


def summary(data: dict[str, Any]) -> str:
    parts = []
    model = (data.get("model") or {}).get("display_name")
    if model:
        parts.append(str(model))
    rl = data.get("rate_limits") or {}
    five, week = _pct(rl, "five_hour"), _pct(rl, "seven_day")
    if five is not None:
        parts.append(f"5h {five:.0f}%")
    if week is not None:
        parts.append(f"week {week:.0f}%")
    cost = (data.get("cost") or {}).get("total_cost_usd")
    if isinstance(cost, (int, float)):
        parts.append(f"${cost:.2f}")
    return " · ".join(parts)


def _trim(path: Path) -> None:
    try:
        if path.stat().st_size <= _MAX_BYTES:
            return
        lines = path.read_bytes().splitlines(keepends=True)
        path.write_bytes(b"".join(lines[len(lines) // 2 :]))
    except OSError:
        pass


def record(data: dict[str, Any], claude_dir: Path | None = None) -> None:
    path = log_path(claude_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    line = json.dumps({"ts": int(time.time()), "data": data}, separators=(",", ":"))
    with open(path, "a", encoding="utf-8") as f:
        f.write(line + "\n")
    _trim(path)


def _legacy_time(rl: dict[str, Any], mtime: float) -> float | None:
    """When a pre-0.4.0 line (no "ts") was written, at the latest.

    The file's mtime is not a date for the line: editing the file, or any newer
    line without limits, moves it. A window's resets_at is: the snapshot was taken
    before that window reset. Without one there is no safe date, so skip the line.
    """
    resets = []
    for key in ("five_hour", "seven_day"):
        win = rl.get(key)
        if isinstance(win, dict) and isinstance(win.get("resets_at"), (int, float)):
            resets.append(float(win["resets_at"]))
    if not resets:
        return None
    return min(min(resets), mtime)


def latest_rate_limits(claude_dir: Path | None = None, tail_bytes: int = 256_000) -> list[dict[str, Any]]:
    """Newest record with rate limits, as RateLimit-shaped dicts (empty if none).

    Understands both line formats: {"ts":..., "data": {...}} (current) and the
    raw Claude Code JSON written by the pre-0.4.0 PowerShell script.
    """
    path = log_path(claude_dir)
    try:
        size = path.stat().st_size
        mtime = path.stat().st_mtime
        with open(path, "rb") as f:
            if size > tail_bytes:
                f.seek(size - tail_bytes)
                f.readline()  # skip the partial first line
            chunk = f.read().decode("utf-8-sig", errors="replace")
    except OSError:
        return []

    for raw in reversed(chunk.splitlines()):
        raw = raw.strip().lstrip("﻿")
        if not raw:
            continue
        try:
            obj = json.loads(raw)
        except ValueError:
            continue
        data = obj.get("data") if isinstance(obj.get("data"), dict) else obj
        rl = data.get("rate_limits")
        if not isinstance(rl, dict):
            continue
        five, week = _pct(rl, "five_hour"), _pct(rl, "seven_day")
        if five is None and week is None:
            continue
        ts = obj.get("ts") if isinstance(obj.get("ts"), (int, float)) else _legacy_time(rl, mtime)
        if ts is None:
            continue
        cost = data.get("cost") or {}
        duration_ms = cost.get("total_duration_ms")
        return [{
            "timestamp": datetime.fromtimestamp(ts, tz=timezone.utc).isoformat(),
            "window_5h_percent": five,
            "window_1w_percent": week,
            "session_cost_usd": cost.get("total_cost_usd"),
            "session_duration_seconds": int(duration_ms / 1000) if isinstance(duration_ms, (int, float)) else None,
        }]
    return []


def main() -> int:
    try:
        data = json.loads(sys.stdin.buffer.read().decode("utf-8-sig") or "{}")
    except ValueError:
        return 0
    if not isinstance(data, dict):
        return 0
    try:
        record(data)
    except OSError:
        pass
    text = summary(data)
    if text:
        out = sys.stdout
        if out is not None:
            out.buffer.write(text.encode("utf-8")) if hasattr(out, "buffer") else out.write(text)
            out.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
