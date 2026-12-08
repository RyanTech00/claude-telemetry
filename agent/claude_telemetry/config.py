"""Configuration management for Claude Usage Tracker."""

from __future__ import annotations

import json
import os
import platform
import time
import uuid
from pathlib import Path
from typing import Any


CONFIG_DIR = Path.home() / ".claude-telemetry"
CONFIG_FILE = CONFIG_DIR / "config.json"

DEFAULT_CONFIG: dict[str, Any] = {
    "machine_id": None,
    "machine_name": None,
    "supabase_url": None,
    "supabase_service_key": None,
    "api_key": None,
    "claude_data_dir": str(Path.home() / ".claude"),
    "sync_interval_minutes": 15,
    "last_sync": {
        "daily_usage": None,
        "sessions": None,
        "rate_limits": None,
        "stats_extra": None,
    },
    "features": {},
}


def detect_os() -> str:
    system = platform.system()
    if system == "Windows":
        return f"Windows {platform.version()}"
    elif system == "Darwin":
        return f"macOS {platform.mac_ver()[0]}"
    return f"Linux {platform.release()}"


def detect_claude_data_dir() -> Path:
    return Path.home() / ".claude"


def generate_machine_id() -> str:
    return str(uuid.uuid4())


def generate_api_key() -> str:
    return f"ct_{uuid.uuid4().hex}"


def load_config() -> dict[str, Any]:
    if not CONFIG_FILE.exists():
        raise FileNotFoundError(
            f"Config not found at {CONFIG_FILE}. Run 'cc-telemetry setup' first."
        )
    with open(CONFIG_FILE, encoding="utf-8") as f:
        return json.load(f)


def save_config(config: dict[str, Any]) -> None:
    CONFIG_DIR.mkdir(parents=True, exist_ok=True)
    # Write a temp file and swap it in: open(..., "w") truncates first, so the
    # daemon could read a half-written file while the hook was saving.
    tmp = CONFIG_FILE.with_name(f"{CONFIG_FILE.name}.{os.getpid()}.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(config, f, indent=2)
    for attempt in range(5):
        try:
            os.replace(tmp, CONFIG_FILE)
            return
        except PermissionError:  # Windows: another process has the file open
            if attempt == 4:
                tmp.unlink(missing_ok=True)
                raise
            time.sleep(0.05 * (attempt + 1))


def update_last_sync(source: str, timestamp: str) -> None:
    config = load_config()
    last = config.get("last_sync")
    if not isinstance(last, dict):
        last = config["last_sync"] = {}
    last[source] = timestamp
    save_config(config)


def get_last_sync(source: str) -> str | None:
    config = load_config()
    return config.get("last_sync", {}).get(source)
