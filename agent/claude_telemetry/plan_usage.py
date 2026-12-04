"""Plan usage limits, read from the same source as the Claude app's usage screen.

The Claude app shows "Plan usage limits": the 5-hour session, the weekly limit
for all models, weekly limits for single models (e.g. Fable), and where the
week's usage went (Claude Code, chats, Cowork...). Claude Code reads the same
numbers from Anthropic with the user's Claude login, and so do we:

    GET https://api.anthropic.com/api/oauth/usage

using the OAuth login that Claude Code keeps in ~/.claude/.credentials.json
(on macOS, read-only from the Keychain). This is not a documented public API:
everything here fails soft, and the status line log stays as the fallback.

Every few hours we also read the plan and the subscription's state (active,
payment problem, paused) from the profile and account URLs; only those fields
are kept, never names, emails or ids.

The token only ever goes to Anthropic (the usage, profile and account URLs and
Claude Code's own token URL). It is never logged, printed or uploaded.

Claude Code's access token lasts a few hours. When Claude Code runs, it renews
it a few minutes *before* expiry. So we only renew a token that has already
expired (Claude Code is not running then, and will simply pick up the new one
from the file). Renewal follows Claude Code exactly: same token URL and client
id, the file is re-read under a lock right before writing, only the token
fields change, and the write is atomic.

Several processes read the limits (the daemon's watcher, hooks, `sync`). They
take turns under a lock, and a reading less than SHARE_S old is shared instead
of asking Anthropic again. The last reading is kept in plan_usage_last.json
(limits and plan only, never the token) so the watcher can tell whether
anything changed.
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import platform
import re
import subprocess
import time
import urllib.error
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

from .config import CONFIG_DIR

log = logging.getLogger("claude-telemetry")

USAGE_URL = "https://api.anthropic.com/api/oauth/usage"
TOKEN_URL = "https://platform.claude.com/v1/oauth/token"
# Claude Code's public OAuth client id (the one its login was issued to).
CLIENT_ID = "9d1c250a-e61b-44d9-88ed-5944d1962f5e"
# The plan and the subscription's state (what the app shows under Settings > Billing).
PROFILE_URL = "https://api.anthropic.com/api/oauth/profile"
ACCOUNT_URL = "https://api.anthropic.com/api/oauth/account"
# The subscription rarely changes: ask at most this often.
SUBSCRIPTION_EVERY_S = 6 * 3600
USER_AGENT = "cc-telemetry"
TIMEOUT = 20
# Renew only once the token has been expired this long (see module docstring).
EXPIRY_GRACE_MS = 60_000

_LOCK = CONFIG_DIR / ".oauth_refresh.lock"
_SUBSCRIPTION_CACHE = CONFIG_DIR / "subscription.json"
_READ_LOCK = CONFIG_DIR / ".plan_usage_read.lock"
_LAST_READING = CONFIG_DIR / "plan_usage_last.json"
SHARE_S = 30  # a reading this fresh is shared with the next caller

# HTTP status of the last usage request (None: not asked, or no answer). The
# watcher backs off when Anthropic answers 429.
last_status: int | None = None


class PlanUsageError(Exception):
    """A readable reason, never containing a token."""


def credentials_path() -> Path:
    return Path.home() / ".claude" / ".credentials.json"


def _read_keychain() -> dict[str, Any] | None:
    if platform.system() != "Darwin":
        return None
    try:
        out = subprocess.run(
            ["security", "find-generic-password", "-s", "Claude Code-credentials", "-w"],
            capture_output=True, text=True, timeout=10,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if out.returncode != 0:
        return None
    try:
        return json.loads(out.stdout)
    except ValueError:
        return None


def load_login() -> tuple[dict[str, Any] | None, str]:
    """Return (claudeAiOauth dict or None, where it came from: "file"/"keychain"/"")."""
    path = credentials_path()
    if path.exists():
        try:
            oauth = json.loads(path.read_text(encoding="utf-8")).get("claudeAiOauth")
        except (OSError, ValueError):
            oauth = None
        if isinstance(oauth, dict) and oauth.get("accessToken"):
            return oauth, "file"
    data = _read_keychain()
    oauth = data.get("claudeAiOauth") if isinstance(data, dict) else None
    if isinstance(oauth, dict) and oauth.get("accessToken"):
        return oauth, "keychain"
    return None, ""


def _expired(oauth: dict[str, Any], now_ms: float | None = None) -> bool:
    exp = oauth.get("expiresAt")
    if not isinstance(exp, (int, float)) or exp <= 0:
        return False  # unknown expiry: just try it
    now_ms = time.time() * 1000 if now_ms is None else now_ms
    return now_ms > exp + EXPIRY_GRACE_MS


def _http_json(req: urllib.request.Request) -> tuple[int, Any]:
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT) as r:
            return r.status, json.loads(r.read().decode("utf-8") or "null")
    except urllib.error.HTTPError as e:
        try:
            body = json.loads(e.read().decode("utf-8") or "null")
        except ValueError:
            body = None
        return e.code, body
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise PlanUsageError(f"could not reach Anthropic ({type(e).__name__})") from None


def _get(url: str, access_token: str) -> tuple[int, Any]:
    req = urllib.request.Request(url, headers={
        "Authorization": f"Bearer {access_token}",
        "anthropic-beta": "oauth-2025-04-20",
        "Accept": "application/json",
        "User-Agent": USER_AGENT,
    })
    return _http_json(req)


def fetch_usage(access_token: str) -> tuple[int, Any]:
    return _get(USAGE_URL, access_token)


def _acquire_lock(stale_s: int = 120, path: Path | None = None) -> bool:
    lock = path or _LOCK
    lock.parent.mkdir(parents=True, exist_ok=True)
    try:
        if lock.exists() and time.time() - lock.stat().st_mtime > stale_s:
            lock.unlink()
    except OSError:
        pass
    try:
        fd = os.open(str(lock), os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        os.close(fd)
        return True
    except FileExistsError:
        return False


def _release_lock(path: Path) -> None:
    try:
        path.unlink()
    except OSError:
        pass


def refresh_login() -> dict[str, Any] | None:
    """Renew an expired login in ~/.claude/.credentials.json. None if not possible."""
    path = credentials_path()
    if not path.exists() or not _acquire_lock():
        return None
    try:
        # Re-read under the lock: Claude Code or another process may have renewed it.
        full = json.loads(path.read_text(encoding="utf-8"))
        oauth = full.get("claudeAiOauth")
        if not isinstance(oauth, dict) or not oauth.get("refreshToken"):
            return None
        if not _expired(oauth):
            return oauth
        body: dict[str, Any] = {
            "grant_type": "refresh_token",
            "refresh_token": oauth["refreshToken"],
            "client_id": CLIENT_ID,
        }
        if isinstance(oauth.get("scopes"), list) and oauth["scopes"]:
            body["scope"] = " ".join(oauth["scopes"])
        req = urllib.request.Request(
            TOKEN_URL, data=json.dumps(body).encode("utf-8"), method="POST",
            headers={"Content-Type": "application/json", "User-Agent": USER_AGENT},
        )
        status, data = _http_json(req)
        if status != 200 or not isinstance(data, dict) or not data.get("access_token"):
            log.warning("Plan usage: renewing the Claude login failed (HTTP %s). Run `claude` and /login.", status)
            return None

        # Re-read once more and change only the token fields.
        full = json.loads(path.read_text(encoding="utf-8"))
        cur = full.get("claudeAiOauth") if isinstance(full.get("claudeAiOauth"), dict) else {}
        cur = {
            **cur,
            "accessToken": data["access_token"],
            "refreshToken": data.get("refresh_token") or oauth["refreshToken"],
            "expiresAt": int(time.time() * 1000 + float(data.get("expires_in") or 3600) * 1000),
        }
        if isinstance(data.get("scope"), str) and data["scope"].strip():
            cur["scopes"] = data["scope"].split()
        full["claudeAiOauth"] = cur
        tmp = path.with_name(path.name + ".cc-telemetry.tmp")
        tmp.write_text(json.dumps(full), encoding="utf-8")
        os.replace(tmp, path)
        return cur
    except (OSError, ValueError, PlanUsageError) as e:
        log.warning("Plan usage: could not renew the Claude login (%s)", type(e).__name__)
        return None
    finally:
        try:
            _LOCK.unlink()
        except OSError:
            pass


def _iso(v: Any) -> str | None:
    if not isinstance(v, str) or not v:
        return None
    try:
        return datetime.fromisoformat(v.replace("Z", "+00:00")).astimezone(timezone.utc).isoformat()
    except ValueError:
        return None


def _num(v: Any) -> float | None:
    return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def _window(data: dict[str, Any], key: str) -> tuple[float | None, str | None]:
    w = data.get(key)
    if not isinstance(w, dict):
        return None, None
    pct = _num(w.get("utilization_precise"))
    if pct is None:
        pct = _num(w.get("utilization"))
    return pct, _iso(w.get("resets_at"))


def _limits(data: dict[str, Any]) -> list[dict[str, Any]]:
    out = []
    for item in data.get("limits") or []:
        if not isinstance(item, dict):
            continue
        scope = item.get("scope") if isinstance(item.get("scope"), dict) else {}
        model = scope.get("model") if isinstance(scope.get("model"), dict) else {}
        surface = scope.get("surface") if isinstance(scope.get("surface"), dict) else {}
        pct = _num(item.get("percent_precise"))
        out.append({
            "kind": str(item.get("kind") or ""),
            "group": str(item.get("group") or ""),
            "percent": pct if pct is not None else _num(item.get("percent")),
            "severity": item.get("severity") if isinstance(item.get("severity"), str) else None,
            "resets_at": _iso(item.get("resets_at")),
            "model": model.get("display_name") if isinstance(model.get("display_name"), str) else None,
            "surface": surface.get("display_name") if isinstance(surface.get("display_name"), str) else None,
            "is_active": bool(item.get("is_active")),
        })
    return out


def _breakdown(data: dict[str, Any]) -> dict[str, Any] | None:
    b = data.get("seven_day_breakdown")
    if not isinstance(b, dict):
        return None
    rows = []
    for r in b.get("rows") or []:
        if isinstance(r, dict) and isinstance(r.get("display_name"), str):
            rows.append({
                "key": str(r.get("key") or ""),
                "name": r["display_name"],
                "percent": _num(r.get("percent")),
                "percent_of_limit": _num(r.get("percent_of_limit")),
            })
    return {"window_started_at": _iso(b.get("window_started_at")), "rows": rows}


def _extra(data: dict[str, Any]) -> dict[str, Any] | None:
    e = data.get("extra_usage")
    if not isinstance(e, dict):
        return None
    return {
        "enabled": bool(e.get("is_enabled")),
        "utilization": _num(e.get("utilization")),
        "used_credits": _num(e.get("used_credits")),
        "monthly_limit": _num(e.get("monthly_limit")),
        "currency": e.get("currency") if isinstance(e.get("currency"), str) else None,
    }


def parse_usage(data: Any, now: datetime | None = None) -> dict[str, Any] | None:
    """Turn the usage response into a RateLimit-shaped dict, keeping only known fields."""
    if not isinstance(data, dict):
        return None
    five, five_reset = _window(data, "five_hour")
    week, week_reset = _window(data, "seven_day")
    if five is None and week is None:
        return None
    now = now or datetime.now(timezone.utc)
    return {
        "timestamp": now.replace(microsecond=0).isoformat(),
        "window_5h_percent": five,
        "window_1w_percent": week,
        "session_cost_usd": None,
        "session_duration_seconds": None,
        "source": "claude",
        "five_hour_resets_at": five_reset,
        "seven_day_resets_at": week_reset,
        "details": {
            "limits": _limits(data),
            "breakdown": _breakdown(data),
            "extra_usage": _extra(data),
        },
    }


_PLAN_NAMES = {
    "claude_pro": "Pro", "claude_max": "Max", "claude_team": "Team", "claude_enterprise": "Enterprise",
}


def _plan_label(org_type: Any, tier: Any) -> str | None:
    m = re.search(r"max_(\d+)x", tier) if isinstance(tier, str) else None
    if m:
        return f"Max {m.group(1)}x"
    return _PLAN_NAMES.get(org_type) if isinstance(org_type, str) else None


def _str(v: Any) -> str | None:
    return v if isinstance(v, str) and v else None


def parse_subscription(profile: Any, account: Any = None, now: datetime | None = None) -> dict[str, Any] | None:
    """The plan and its state. Keeps no names, emails or ids.

    Claude doesn't say when the next payment is, or whether the plan was set to
    stop at the end of the period: the dashboard estimates the renewal from the
    day the subscription started (monthly billing renews on that day).
    """
    org = profile.get("organization") if isinstance(profile, dict) else None
    if not isinstance(org, dict):
        return None
    billing_issue = paused = None
    if isinstance(account, dict):
        for m in account.get("memberships") or []:
            o = m.get("organization") if isinstance(m, dict) else None
            if isinstance(o, dict) and org.get("uuid") and o.get("uuid") == org.get("uuid"):
                billing_issue = bool(o.get("billing_issue"))
                paused = bool(o.get("subscription_pause"))
    now = now or datetime.now(timezone.utc)
    return {
        "plan": _plan_label(org.get("organization_type"), org.get("rate_limit_tier")),
        "organization_type": _str(org.get("organization_type")),
        "rate_limit_tier": _str(org.get("rate_limit_tier")),
        "billing_type": _str(org.get("billing_type")),
        "status": _str(org.get("subscription_status")),
        "started_at": _iso(org.get("subscription_created_at")),
        "billing_issue": billing_issue,
        "paused": paused,
        "checked_at": now.replace(microsecond=0).isoformat(),
    }


def _read_subscription_cache() -> dict[str, Any] | None:
    try:
        data = json.loads(_SUBSCRIPTION_CACHE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def read_subscription(access_token: str, now: datetime | None = None) -> dict[str, Any] | None:
    """The plan and its state, asked at most every SUBSCRIPTION_EVERY_S. Never raises."""
    now = now or datetime.now(timezone.utc)
    cached = _read_subscription_cache()
    try:
        checked = datetime.fromisoformat(str((cached or {}).get("checked_at")))
        if (now - checked).total_seconds() < SUBSCRIPTION_EVERY_S:
            return cached
    except (TypeError, ValueError):
        pass
    try:
        status, profile = _get(PROFILE_URL, access_token)
        if status != 200:
            log.info("Plan usage: profile answered HTTP %s", status)
            return cached
        try:
            a_status, account = _get(ACCOUNT_URL, access_token)
        except PlanUsageError:
            a_status, account = 0, None
        sub = parse_subscription(profile, account if a_status == 200 else None, now)
        if sub is None:
            return cached
        _SUBSCRIPTION_CACHE.parent.mkdir(parents=True, exist_ok=True)
        tmp = _SUBSCRIPTION_CACHE.with_name(_SUBSCRIPTION_CACHE.name + ".tmp")
        tmp.write_text(json.dumps(sub), encoding="utf-8")
        os.replace(tmp, _SUBSCRIPTION_CACHE)
        return sub
    except PlanUsageError as e:
        log.info("Plan usage: %s", e)
        return cached
    except Exception as e:  # never break a sync over this
        log.warning("Plan usage: subscription check failed (%s)", type(e).__name__)
        return cached


def _minute(v: Any) -> str | None:
    """An ISO time to the nearest minute: reset times come back a few ms apart."""
    if not isinstance(v, str):
        return None
    try:
        t = datetime.fromisoformat(v.replace("Z", "+00:00"))
    except ValueError:
        return v
    t = t.replace(second=0, microsecond=0) + (timedelta(minutes=1) if t.second >= 30 else timedelta())
    return t.isoformat()


def reading_signature(reading: dict[str, Any]) -> str:
    """What the dashboard shows of a reading, as a short hash: equal means nothing changed."""
    def pct(v: Any) -> float | None:
        n = _num(v)
        return None if n is None else round(n, 1)

    d = reading.get("details") or {}
    sub = d.get("subscription") or {}
    key = {
        "5h": pct(reading.get("window_5h_percent")),
        "1w": pct(reading.get("window_1w_percent")),
        "5h_reset": _minute(reading.get("five_hour_resets_at")),
        "1w_reset": _minute(reading.get("seven_day_resets_at")),
        "limits": sorted(
            [[str(x.get("kind")), str(x.get("model")), str(x.get("surface")), pct(x.get("percent")),
              _minute(x.get("resets_at")), x.get("is_active"), x.get("severity")]
             for x in d.get("limits") or [] if isinstance(x, dict)],
            key=json.dumps,
        ),
        "breakdown": [[r.get("key"), pct(r.get("percent")), pct(r.get("percent_of_limit"))]
                      for r in ((d.get("breakdown") or {}).get("rows") or []) if isinstance(r, dict)],
        "extra": (d.get("extra_usage") or {}).get("enabled"),
        "plan": [sub.get("plan"), sub.get("status"), sub.get("billing_issue"), sub.get("paused")],
    }
    return hashlib.sha256(json.dumps(key, sort_keys=True).encode("utf-8")).hexdigest()[:16]


def last_reading() -> dict[str, Any] | None:
    """The last reading any process took: {at, result, signature, stored_timestamp}."""
    try:
        r = json.loads(_LAST_READING.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(r, dict) or not isinstance(r.get("result"), dict) or not isinstance(r.get("at"), (int, float)):
        return None
    return r


def remember(result: dict[str, Any], stored_timestamp: str | None = None, at: float | None = None) -> None:
    """Keep a reading for the next caller. stored_timestamp: the rate_limits row holding these values."""
    try:
        _LAST_READING.parent.mkdir(parents=True, exist_ok=True)
        tmp = _LAST_READING.with_name(_LAST_READING.name + ".tmp")
        tmp.write_text(json.dumps({
            "at": time.time() if at is None else at,
            "result": result,
            "signature": reading_signature(result),
            "stored_timestamp": stored_timestamp or result.get("timestamp"),
        }), encoding="utf-8")
        os.replace(tmp, _LAST_READING)
    except OSError:
        pass


def read_plan_usage(max_age_s: float = SHARE_S) -> dict[str, Any] | None:
    """Current plan usage, or None (no login, offline, API changed...). Never raises.

    One process asks at a time; a reading younger than max_age_s is reused."""
    global last_status
    deadline = time.time() + TIMEOUT + 10
    locked = _acquire_lock(stale_s=TIMEOUT * 3, path=_READ_LOCK)
    while not locked and time.time() < deadline:
        time.sleep(0.5)  # another process is asking right now: wait for its answer
        locked = _acquire_lock(stale_s=TIMEOUT * 3, path=_READ_LOCK)
    try:
        prev = last_reading()
        if prev and 0 <= time.time() - prev["at"] < max_age_s:
            return prev["result"]
        last_status = None
        result = _read_now()
        if result is not None:
            # Same values as before: the row that already holds them stays the one to mark as checked.
            same = prev and prev.get("signature") == reading_signature(result) and prev.get("stored_timestamp")
            remember(result, stored_timestamp=prev["stored_timestamp"] if same else None)
        return result
    finally:
        if locked:
            _release_lock(_READ_LOCK)


def _read_now() -> dict[str, Any] | None:
    global last_status
    try:
        oauth, where = load_login()
        if oauth is None:
            return None
        if _expired(oauth):
            if where != "file":
                return None  # Keychain logins are read-only for us
            oauth = refresh_login()
            if oauth is None:
                return None
        token = oauth["accessToken"]
        status, data = fetch_usage(token)
        last_status = status
        if status == 401 and where == "file":
            # Expiry time may be off; renew only if it really has expired.
            renewed = refresh_login()
            if renewed and renewed.get("accessToken") != token:
                token = renewed["accessToken"]
                status, data = fetch_usage(token)
                last_status = status
        if status != 200:
            log.info("Plan usage: Anthropic answered HTTP %s", status)
            return None
        result = parse_usage(data)
        if result is not None:
            sub = read_subscription(token)
            if sub is not None:
                result["details"]["subscription"] = sub
        return result
    except PlanUsageError as e:
        log.info("Plan usage: %s", e)
        return None
    except Exception as e:  # never break a sync over this
        log.warning("Plan usage: unexpected %s", type(e).__name__)
        return None
