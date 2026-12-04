"""Claude Code hook configuration helpers (pure functions, easy to test).

Since v0.4.0 the hook is a direct Python command instead of a .ps1/.sh wrapper
script. A wrapper depends on the shell Claude Code uses to run hooks (Git Bash,
cmd, PowerShell, the VS Code extension's environment...), and a ``.ps1`` path is
not executable from bash or cmd. ``<python> -m claude_telemetry.hook_sync --detach``
runs the same way everywhere: it starts the real sync as a detached background
process and returns at once, so Claude Code is never kept waiting.
"""

from __future__ import annotations

import copy
import platform
from pathlib import Path
from typing import Any

HOOK_EVENTS = ("SessionEnd", "Stop")
HOOK_MODULE = "claude_telemetry.hook_sync"

# Substrings that identify a hook installed by this tool (current or legacy).
_OUR_MARKERS = (
    "claude_telemetry.hook_sync",
    "claude_tracker.hook_sync",
    "hook-session-sync",
)


def _windows_short_path(path: str) -> str:
    """Return the 8.3 short form of a Windows path (no spaces), or the path unchanged."""
    try:
        import ctypes
        from ctypes import wintypes

        fn = ctypes.windll.kernel32.GetShortPathNameW  # type: ignore[attr-defined]
        fn.argtypes = [wintypes.LPCWSTR, wintypes.LPWSTR, wintypes.DWORD]
        fn.restype = wintypes.DWORD
        size = fn(path, None, 0)
        if size == 0:
            return path
        buf = ctypes.create_unicode_buffer(size)
        if fn(path, buf, size) == 0:
            return path
        return buf.value
    except Exception:
        return path


def build_module_command(python_path: str, module: str, args: str = "", system: str | None = None) -> str:
    """Build `python -m module args` so it works in bash, cmd and PowerShell alike.

    Forward slashes work in every Windows shell; an unquoted path avoids the
    PowerShell rule that a quoted string cannot be followed by arguments. If the
    path still has spaces (no 8.3 name available) it is quoted, which works in
    bash and cmd — the shells Claude Code uses for hooks.
    """
    system = system or platform.system()
    exe = python_path
    if system == "Windows":
        if " " in exe:
            exe = _windows_short_path(exe)
        exe = exe.replace("\\", "/")
    if " " in exe:
        exe = f'"{exe}"'
    return f"{exe} -m {module}{(' ' + args) if args else ''}"


def build_hook_command(python_path: str, system: str | None = None) -> str:
    return build_module_command(python_path, HOOK_MODULE, "--detach", system)


STATUSLINE_MODULE = "claude_telemetry.statusline"
_OUR_STATUSLINE_MARKERS = (STATUSLINE_MODULE, "statusline.ps1", "statusline.sh")


def is_our_statusline(command: str) -> bool:
    """Our status line: the Python module, or the pre-0.4.0 .ps1/.sh scripts we wrote."""
    return any(m in command for m in _OUR_STATUSLINE_MARKERS)


def is_our_hook(command: str) -> bool:
    return any(m in command for m in _OUR_MARKERS)


def is_legacy_hook(command: str) -> bool:
    """A pre-0.4.0 hook: a .ps1/.sh wrapper script instead of the direct command."""
    return is_our_hook(command) and "--detach" not in command


def merge_hooks(settings: dict[str, Any], command: str) -> dict[str, Any]:
    """Return a copy of ``settings`` with our hook installed on SessionEnd and Stop.

    Hooks from other tools are kept. Any previous copy of ours (current or legacy)
    is removed first, so running setup twice never duplicates the entry.
    """
    result = copy.deepcopy(settings)
    hooks = result.setdefault("hooks", {})
    if not isinstance(hooks, dict):
        raise ValueError("settings.json: 'hooks' is not an object")

    for event in HOOK_EVENTS:
        entries = hooks.get(event) or []
        if not isinstance(entries, list):
            raise ValueError(f"settings.json: hooks.{event} is not a list")
        kept: list[Any] = []
        for entry in entries:
            if not isinstance(entry, dict):
                kept.append(entry)
                continue
            inner = entry.get("hooks")
            if isinstance(inner, list):
                others = [
                    h for h in inner
                    if not (isinstance(h, dict) and is_our_hook(str(h.get("command", ""))))
                ]
                if others:
                    kept.append({**entry, "hooks": others})
            elif not is_our_hook(str(entry.get("command", ""))):
                kept.append(entry)
        kept.append({"hooks": [{"type": "command", "command": command}]})
        hooks[event] = kept
    return result


def hook_state(settings: dict[str, Any]) -> dict[str, str | None]:
    """For each event, return 'current', 'legacy' or None (not installed)."""
    state: dict[str, str | None] = {e: None for e in HOOK_EVENTS}
    hooks = settings.get("hooks")
    if not isinstance(hooks, dict):
        return state
    for event in HOOK_EVENTS:
        for entry in hooks.get(event) or []:
            if not isinstance(entry, dict):
                continue
            inner = entry.get("hooks")
            for h in inner if isinstance(inner, list) else [entry]:
                if not isinstance(h, dict):
                    continue
                cmd = str(h.get("command", ""))
                if is_our_hook(cmd):
                    found = "legacy" if is_legacy_hook(cmd) else "current"
                    if state[event] != "current":
                        state[event] = found
    return state


def legacy_scripts(claude_dir: Path) -> list[Path]:
    return [p for p in (claude_dir / "hook-session-sync.ps1", claude_dir / "hook-session-sync.sh") if p.exists()]
