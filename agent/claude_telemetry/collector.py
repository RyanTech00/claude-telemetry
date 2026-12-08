"""Collector module — runs the bundled ccusage and parses its JSON output."""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

from .models import DailyUsage, SessionUsage, RateLimit, BlockUsage
from .tools import ToolsError, ccusage_command, hidden_window


class CollectorError(Exception):
    pass


def _ccusage(*args: str) -> list[str]:
    try:
        return ccusage_command(*args)
    except ToolsError as e:
        raise CollectorError(str(e)) from e


def _run_command(cmd: list[str], timeout: int = 300) -> str:
    """Run a CLI command and return stdout (UTF-8: project names can be non-ASCII)."""
    try:
        result = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            **hidden_window(),
        )
    except (OSError, subprocess.TimeoutExpired) as e:
        raise CollectorError(f"Command failed: {' '.join(cmd)}\n{e}") from e
    if result.returncode != 0:
        raise CollectorError(f"Command failed: {' '.join(cmd)}\n{result.stderr}")
    return result.stdout


def _detect_subagent(session_id: str) -> bool:
    """Detect if session is a Paperclip subagent by path pattern."""
    return "paperclip-instances-default-" in session_id


def _session_id_to_project(session_id: str) -> str:
    """Extract a readable project name from the session ID path encoding."""
    # ccusage encodes paths as C--Users-TestUser-Documents-project-name

    # Handle Paperclip workspaces/projects
    if "paperclip-instances" in session_id:
        return "Paperclip"

    # Try to extract the last meaningful segment
    # e.g. "c--Users-TestUser-Documents-my-app" -> "my-app"
    # Find the last path-like segment (after common prefixes)
    id_lower = session_id.lower()
    for prefix in ["documents-", "projects-", "repos-", "dev-", "code-"]:
        idx = id_lower.find(prefix)
        if idx != -1:
            return session_id[idx + len(prefix):]

    # Fallback: use last segment after the user directory
    # c--Users-TestUser-my-project -> my-project
    segments = session_id.split("-")
    if len(segments) > 3:
        # Skip drive letter and user path segments
        return "-".join(segments[3:])

    return session_id


def collect_daily_usage(since: str | None = None) -> list[DailyUsage]:
    """
    Call `ccusage claude daily --json --instances` and flatten
    the per-project, per-model breakdowns into DailyUsage records.
    """
    args = ["daily", "--json", "--instances", "--no-color"]
    if since:
        args.extend(["--since", since])
    cmd = _ccusage(*args)

    raw = _run_command(cmd)
    data = json.loads(raw)

    results: list[DailyUsage] = []
    projects = data.get("projects", {})

    for project_id, days in projects.items():
        project_name = _session_id_to_project(project_id)
        for day in days:
            for breakdown in day.get("modelBreakdowns", []):
                results.append(DailyUsage(
                    date=day["date"],
                    project=project_name,
                    model=breakdown["modelName"],
                    input_tokens=breakdown.get("inputTokens", 0),
                    output_tokens=breakdown.get("outputTokens", 0),
                    cache_creation_tokens=breakdown.get("cacheCreationTokens", 0),
                    cache_read_tokens=breakdown.get("cacheReadTokens", 0),
                    total_tokens=(
                        breakdown.get("inputTokens", 0)
                        + breakdown.get("outputTokens", 0)
                        + breakdown.get("cacheCreationTokens", 0)
                        + breakdown.get("cacheReadTokens", 0)
                    ),
                    cost_usd=breakdown.get("cost", 0.0),
                ))

    return results


def collect_session_usage() -> list[SessionUsage]:
    """Call `ccusage claude session --json` and parse into SessionUsage records."""
    cmd = _ccusage("session", "--json", "--no-color")
    raw = _run_command(cmd)
    data = json.loads(raw)

    results: list[SessionUsage] = []
    for s in data.get("sessions", []):
        session_id = s["sessionId"]
        # ccusage >= 20 reports the session UUID in sessionId; the project folder
        # (the first part of projectPath) is what names the project.
        path = s.get("projectPath")
        if not path or path == "Unknown Project":  # ccusage < 20: the folder is the sessionId
            path = session_id
        project_dir = re.split(r"[\\/]", path)[0] or session_id
        results.append(SessionUsage(
            session_id=session_id,
            project=_session_id_to_project(project_dir),
            project_path=s.get("projectPath"),
            models=s.get("modelsUsed", []),
            is_subagent=_detect_subagent(project_dir),
            input_tokens=s.get("inputTokens", 0),
            output_tokens=s.get("outputTokens", 0),
            cache_creation_tokens=s.get("cacheCreationTokens", 0),
            cache_read_tokens=s.get("cacheReadTokens", 0),
            total_tokens=s.get("totalTokens", 0),
            cost_usd=s.get("totalCost", 0.0),
            last_activity_at=s.get("lastActivity"),
        ))

    return results


def collect_rate_limits(
    claude_dir: str | Path | None = None,
    plan_usage: bool = True,
    **_ignored: object,
) -> list[RateLimit] | None:
    """Current plan limits. First from the same source as the Claude app (needs a
    Claude Code login, see plan_usage.py), else the last reading our status line
    wrote to ~/.claude/statusline.jsonl. None when there is no data."""
    from .statusline import latest_rate_limits

    if plan_usage:
        from .plan_usage import read_plan_usage

        current = read_plan_usage()
        if current:
            return [RateLimit(**current)]
    rows = latest_rate_limits(Path(claude_dir) if claude_dir else None)
    if not rows:
        return None
    return [RateLimit(**r) for r in rows]


def collect_blocks_usage() -> list[BlockUsage]:
    """Call `ccusage claude blocks --json --recent` and parse into BlockUsage records."""
    try:
        raw = _run_command(_ccusage("blocks", "--json", "--recent", "--no-color"))
    except CollectorError:
        return []

    try:
        data = json.loads(raw)
    except json.JSONDecodeError:
        return []

    results: list[BlockUsage] = []
    for b in data.get("blocks", []):
        tc = b.get("tokenCounts", {})
        start = b.get("startTime", "")
        end = b.get("endTime", "")

        # Calculate duration in minutes
        duration = 0
        if start and end:
            try:
                from dateutil.parser import isoparse
                dt_start = isoparse(start)
                actual_end = b.get("actualEndTime") or end
                dt_end = isoparse(actual_end)
                duration = max(0, int((dt_end - dt_start).total_seconds() / 60))
            except Exception:
                pass

        results.append(BlockUsage(
            block_start=start,
            block_end=end,
            is_active=b.get("isActive", False),
            is_gap=b.get("isGap", False),
            input_tokens=tc.get("inputTokens", 0),
            output_tokens=tc.get("outputTokens", 0),
            cache_creation_tokens=tc.get("cacheCreationInputTokens", 0),
            cache_read_tokens=tc.get("cacheReadInputTokens", 0),
            total_tokens=b.get("totalTokens", 0),
            cost_usd=b.get("costUSD", 0.0),
            models=b.get("models", []),
            duration_minutes=duration,
            entries=b.get("entries", 0),
        ))

    return results
