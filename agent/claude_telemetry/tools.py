"""Bundled Node.js tools, so `pip install cc-telemetry` is all a user needs.

Node.js comes from the `nodejs-wheel-binaries` dependency (a Python wheel with
the official Node build). ccusage is installed with that Node into
~/.claude-telemetry/tools at a pinned, tested version, the first time it is
needed and again whenever a new cc-telemetry release changes the pin.

Pinning matters: `npx ccusage@latest` broke every sync when ccusage 20 changed
its CLI. Bump CCUSAGE_VERSION only after checking the JSON format still parses.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import time
from pathlib import Path

from .config import CONFIG_DIR

CCUSAGE_VERSION = "20.1.2"

TOOLS_DIR = CONFIG_DIR / "tools"
_LOCK = TOOLS_DIR / ".install.lock"
_LOCK_STALE_S = 600


def hidden_window() -> dict[str, int]:
    """subprocess kwargs that keep a console program from opening a window.

    The daemon and the hook run under pythonw.exe, which has no console. On
    Windows, a console program started from such a process (node.exe here)
    gets a new console window of its own: a terminal that flashes open and
    closed on every sync. CREATE_NO_WINDOW stops that.
    """
    if os.name == "nt":
        return {"creationflags": subprocess.CREATE_NO_WINDOW}
    return {}


class ToolsError(Exception):
    pass


def _bundled_node_root() -> Path | None:
    try:
        import nodejs_wheel  # type: ignore[import-not-found]
    except ImportError:
        return None
    return Path(nodejs_wheel.__file__).parent


def node_executable() -> str | None:
    """Bundled Node first (known version), then a system Node."""
    root = _bundled_node_root()
    if root:
        exe = root / ("node.exe" if os.name == "nt" else "bin/node")
        if exe.exists():
            return str(exe)
    return shutil.which("node")


def _npm_command(node: str) -> list[str]:
    root = _bundled_node_root()
    if root:
        cli = root / "lib" / "node_modules" / "npm" / "bin" / "npm-cli.js"
        if cli.exists():
            return [node, str(cli)]
    npm = shutil.which("npm")
    if npm:
        return [npm]
    raise ToolsError("npm not found. Reinstall cc-telemetry: pip install --force-reinstall cc-telemetry")


def installed_version(package: str) -> str | None:
    pkg = TOOLS_DIR / "node_modules" / package / "package.json"
    try:
        return json.loads(pkg.read_text(encoding="utf-8")).get("version")
    except (OSError, ValueError):
        return None


def _acquire_lock() -> bool:
    TOOLS_DIR.mkdir(parents=True, exist_ok=True)
    try:
        if _LOCK.exists() and time.time() - _LOCK.stat().st_mtime > _LOCK_STALE_S:
            _LOCK.unlink()
        fd = os.open(_LOCK, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        os.close(fd)
        return True
    except FileExistsError:
        return False


def ensure_tools(timeout: int = 300) -> dict[str, str]:
    """Install the pinned ccusage if missing or outdated. Returns {package: version}."""
    if installed_version("ccusage") == CCUSAGE_VERSION:
        return {"ccusage": CCUSAGE_VERSION}

    node = node_executable()
    if not node:
        raise ToolsError("Node.js not found. Reinstall cc-telemetry: pip install --force-reinstall cc-telemetry")

    # Another process (hook, daemon) may be installing right now: wait for it.
    deadline = time.time() + timeout
    while not _acquire_lock():
        if time.time() > deadline:
            raise ToolsError("Timed out waiting for another ccusage install to finish")
        time.sleep(1)
        if installed_version("ccusage") == CCUSAGE_VERSION:
            return {"ccusage": CCUSAGE_VERSION}
    try:
        manifest = TOOLS_DIR / "package.json"
        if not manifest.exists():
            manifest.write_text('{"name": "cc-telemetry-tools", "private": true}\n', encoding="utf-8")
        cmd = _npm_command(node) + [
            "install",
            "--prefix", str(TOOLS_DIR),
            "--no-audit", "--no-fund", "--loglevel=error",
            "--save-exact",
            f"ccusage@{CCUSAGE_VERSION}",
        ]
        env = {**os.environ}
        # npm scripts need `node` on PATH; put the bundled one first.
        env["PATH"] = str(Path(node).parent) + os.pathsep + env.get("PATH", "")
        result = subprocess.run(
            cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
            timeout=timeout, env=env, cwd=str(TOOLS_DIR), **hidden_window(),
        )
        if result.returncode != 0:
            raise ToolsError(f"Could not install ccusage {CCUSAGE_VERSION}: {result.stderr.strip()[:300]}")
    except subprocess.TimeoutExpired as e:
        raise ToolsError(f"Installing ccusage timed out after {timeout}s") from e
    finally:
        try:
            _LOCK.unlink()
        except OSError:
            pass

    if installed_version("ccusage") != CCUSAGE_VERSION:
        raise ToolsError("ccusage install finished but the package is missing")
    return {"ccusage": CCUSAGE_VERSION}


def tool_command(package: str) -> list[str]:
    """[node, path/to/cli.js] for an installed package (installs it if needed)."""
    ensure_tools()
    pkg_dir = TOOLS_DIR / "node_modules" / package
    meta = json.loads((pkg_dir / "package.json").read_text(encoding="utf-8"))
    bin_field = meta.get("bin")
    if isinstance(bin_field, dict):
        script = bin_field.get(package) or next(iter(bin_field.values()))
    elif isinstance(bin_field, str):
        script = bin_field
    else:
        raise ToolsError(f"{package} has no executable")
    node = node_executable()
    if not node:
        raise ToolsError("Node.js not found")
    return [node, str((pkg_dir / script).resolve())]


def ccusage_command(*args: str) -> list[str]:
    """Claude Code usage only (ccusage 20 also reads other agents by default)."""
    return tool_command("ccusage") + ["claude", *args]
