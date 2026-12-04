"""Updating the agent when asked from Telegram or the dashboard.

A request is a row in agent_updates (migration 009) for this machine with the
version to install. The daemon looks for one every minute. It only ever runs
pip to install that exact version of cc-telemetry from PyPI, and only if it
is newer than the running one: the row carries a version number, never a
command. Then it writes back the result, replies on Telegram when the request
came from there, and the daemon restarts itself on the new code.

Turn it off with "features": {"remote_update": false} in the agent config.
"""

from __future__ import annotations

import json
import logging
import re
import site
import subprocess
import sys
import urllib.request
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from . import __version__
from .tools import hidden_window

log = logging.getLogger("claude-telemetry-daemon")

VERSION_RE = re.compile(r"^\d{1,4}\.\d{1,4}\.\d{1,4}$")
PACKAGE = "cc-telemetry"
PIP_TIMEOUT_S = 600


def parse_version(v: str) -> tuple[int, ...]:
    return tuple(int(x) for x in v.split("."))


def is_newer(target: str, current: str = __version__) -> bool:
    try:
        return parse_version(target) > parse_version(current)
    except ValueError:
        return False


def _now() -> str:
    return datetime.now(timezone.utc).isoformat()


def report_version(client: Any, machine_id: str) -> None:
    """Tell the dashboard which agent version runs here (needs migration 009)."""
    try:
        client.table("machines").update({"agent_version": __version__}).eq("id", machine_id).execute()
    except Exception as e:  # column missing before migration 009
        log.debug("Could not report the agent version: %s", e)


def pending_request(client: Any, machine_id: str) -> dict[str, Any] | None:
    try:
        rows = (
            client.table("agent_updates")
            .select("*")
            .eq("machine_id", machine_id)
            .eq("status", "pending")
            .order("requested_at")
            .limit(1)
            .execute()
            .data
        )
    except Exception as e:  # table missing before migration 009, or offline
        log.debug("Could not check for update requests: %s", e)
        return None
    return rows[0] if rows else None


def _finish(client: Any, row_id: int, status: str, message: str) -> None:
    client.table("agent_updates").update(
        {"status": status, "finished_at": _now(), "message": message[:500]}
    ).eq("id", row_id).execute()


def _claim(client: Any, row_id: int) -> bool:
    """pending -> running, only if nobody else did it first."""
    res = (
        client.table("agent_updates")
        .update({"status": "running", "started_at": _now()})
        .eq("id", row_id)
        .eq("status", "pending")
        .execute()
    )
    return bool(res.data)


def _python() -> str:
    """A console-less python for pip (pythonw.exe works too, but python.exe gives exit codes reliably)."""
    exe = Path(sys.executable)
    if exe.name.lower() == "pythonw.exe" and (exe.parent / "python.exe").exists():
        return str(exe.parent / "python.exe")
    return str(exe)


def _user_install() -> bool:
    """Installed with --user? Then upgrade the same way."""
    try:
        here = Path(__file__).resolve()
        return Path(site.getusersitepackages()).resolve() in here.parents
    except Exception:
        return False


def pip_command(version: str) -> list[str]:
    if not VERSION_RE.match(version):
        raise ValueError(f"not a version: {version!r}")
    cmd = [_python(), "-m", "pip", "install", "--upgrade", "--disable-pip-version-check",
           "--no-input", f"{PACKAGE}=={version}"]
    if _user_install():
        cmd.append("--user")
    return cmd


def installed_version() -> str | None:
    """The version a new Python process would load (after pip has run)."""
    try:
        out = subprocess.run(
            [_python(), "-c", "import claude_telemetry; print(claude_telemetry.__version__)"],
            capture_output=True, text=True, timeout=60, **hidden_window(),
        )
        return out.stdout.strip() or None
    except (OSError, subprocess.TimeoutExpired):
        return None


def _tail(text: str, lines: int = 4) -> str:
    return "\n".join([x for x in (text or "").strip().splitlines() if x.strip()][-lines:])


def _telegram_config(client: Any, user_id: str | None) -> dict[str, Any] | None:
    if not user_id:
        return None
    try:
        rows = client.table("user_preferences").select("telegram").eq("user_id", user_id).limit(1).execute().data
    except Exception:
        return None
    cfg = rows[0].get("telegram") if rows else None
    return cfg if isinstance(cfg, dict) and cfg.get("bot_token") and cfg.get("chat_id") is not None else None


def _escape(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def notify_telegram(client: Any, row: dict[str, Any], machine_name: str, ok: bool, message: str) -> None:
    """Reply under the message whose button asked for this update."""
    if row.get("telegram_chat_id") is None:
        return
    cfg = _telegram_config(client, row.get("requested_by"))
    if not cfg or int(cfg["chat_id"]) != int(row["telegram_chat_id"]):
        return
    head = f"✅ <b>{_escape(machine_name)}</b>: " if ok else f"❌ <b>{_escape(machine_name)}</b>: "
    body: dict[str, Any] = {
        "chat_id": cfg["chat_id"],
        "text": head + _escape(message),
        "parse_mode": "HTML",
        "disable_web_page_preview": True,
    }
    if row.get("telegram_message_id"):
        body["reply_parameters"] = {"message_id": int(row["telegram_message_id"]), "allow_sending_without_reply": True}
    try:
        req = urllib.request.Request(
            f"https://api.telegram.org/bot{cfg['bot_token']}/sendMessage",
            data=json.dumps(body).encode("utf-8"), method="POST",
            headers={"Content-Type": "application/json"},
        )
        urllib.request.urlopen(req, timeout=20).close()
    except Exception as e:  # never log the URL: it holds the bot token
        log.warning("Could not reply on Telegram (%s)", type(e).__name__)


def handle_request(client: Any, row: dict[str, Any], machine_name: str) -> bool:
    """Apply one update request. True when a new version was installed (restart)."""
    target = str(row.get("target_version") or "")
    if not VERSION_RE.match(target):
        _finish(client, row["id"], "failed", f"Ignored: {target!r} is not a version number.")
        return False
    if not is_newer(target):
        msg = f"already on {__version__}, nothing to do."
        _finish(client, row["id"], "done", msg)
        notify_telegram(client, row, machine_name, True, msg)
        return False
    if not _claim(client, row["id"]):
        return False

    log.info("Updating cc-telemetry %s -> %s (requested from %s)", __version__, target, row.get("requested_via"))
    try:
        out = subprocess.run(pip_command(target), capture_output=True, text=True, timeout=PIP_TIMEOUT_S, **hidden_window())
        ok = out.returncode == 0
        detail = _tail(out.stderr or out.stdout)
    except (OSError, subprocess.TimeoutExpired) as e:
        ok, detail = False, type(e).__name__

    now = installed_version() if ok else None
    if ok and now == target:
        msg = f"updated from {__version__} to {target}. The agent restarted on the new version."
        _finish(client, row["id"], "done", msg)
        notify_telegram(client, row, machine_name, True, msg)
        log.info("Update to %s installed", target)
        return True

    msg = f"update to {target} failed. {detail or 'pip did not install it.'}".strip()
    if ok and now != target:
        msg = f"update to {target} failed: pip finished, but version {now or 'unknown'} is installed."
    _finish(client, row["id"], "failed", msg)
    notify_telegram(client, row, machine_name, False, msg + " Run `pip install --upgrade cc-telemetry` on that PC.")
    log.warning("Update to %s failed: %s", target, msg)
    return False


def check_and_update(config: dict[str, Any]) -> bool:
    """Look for an update request for this machine and apply it. True means: restart now."""
    if not config.get("features", {}).get("remote_update", True):
        return False
    try:
        from supabase import create_client
        client = create_client(config["supabase_url"], config["supabase_service_key"])
    except Exception as e:
        log.debug("Update check skipped: %s", type(e).__name__)
        return False
    row = pending_request(client, config["machine_id"])
    if row is None:
        return False
    try:
        return handle_request(client, row, config.get("machine_name") or "this PC")
    except Exception as e:
        log.warning("Update request %s failed: %s", row.get("id"), type(e).__name__)
        try:
            _finish(client, row["id"], "failed", f"The agent hit an error ({type(e).__name__}).")
        except Exception:
            pass
        return False


def restart_daemon(interval_minutes: int, verbose: bool = False) -> None:
    """Start the daemon again on the newly installed code."""
    args = [sys.executable, "-m", "claude_telemetry.daemon", str(interval_minutes)] + (["--verbose"] if verbose else [])
    if sys.platform == "win32":
        flags = 0x00000008 | 0x00000200 | subprocess.CREATE_NO_WINDOW  # DETACHED | NEW_GROUP | NO_WINDOW
        subprocess.Popen(args, creationflags=flags, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         stdin=subprocess.DEVNULL, close_fds=True)
        sys.exit(0)
    import os
    os.execv(sys.executable, args)  # same process id: systemd/launchd keep tracking it
