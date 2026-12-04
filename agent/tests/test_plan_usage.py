"""Plan usage read from Claude's usage source, and the Claude login renewal."""

import json
import logging
import time
from pathlib import Path
from typing import Any

import pytest

from claude_telemetry import plan_usage
from claude_telemetry.collector import collect_rate_limits

pytestmark = pytest.mark.real_plan_usage

# Trimmed from a real response (2026-12-04); codename fields left out on purpose.
SAMPLE: dict[str, Any] = {
    "five_hour": {"utilization": 52.0, "utilization_precise": 51.6, "resets_at": "2026-12-04T03:50:00.536494+00:00"},
    "seven_day": {"utilization": 88.0, "utilization_precise": 87.6, "resets_at": "2026-12-05T18:00:00.536517+00:00"},
    "seven_day_opus": None,
    "tangelo": None,
    "extra_usage": {"is_enabled": False, "monthly_limit": None, "used_credits": None, "utilization": None, "currency": None},
    "limits": [
        {"kind": "session", "group": "session", "percent": 52, "severity": "normal",
         "resets_at": "2026-12-04T03:50:00.536494+00:00", "scope": None, "is_active": False, "percent_precise": 51.6},
        {"kind": "weekly_all", "group": "weekly", "percent": 88, "severity": "warning",
         "resets_at": "2026-12-05T18:00:00.536517+00:00", "scope": None, "is_active": True, "percent_precise": 87.6},
        {"kind": "weekly_scoped", "group": "weekly", "percent": 64, "severity": "normal",
         "resets_at": "2026-12-05T18:00:00.536672+00:00",
         "scope": {"model": {"id": None, "display_name": "Fable"}, "surface": None},
         "is_active": False, "percent_precise": 63.2},
    ],
    "seven_day_breakdown": {
        "as_of": "2026-12-04T02:41:19.564517+00:00",
        "window_started_at": "2026-11-28T18:00:00.536517+00:00",
        "rows": [
            {"key": "claude_code", "display_name": "Claude Code", "percent": 85, "percent_of_limit": 75},
            {"key": "chat", "display_name": "Chats", "percent": 0, "percent_of_limit": 0},
            {"key": "cowork", "display_name": "Cowork", "percent": 15, "percent_of_limit": 13},
        ],
    },
}

ACCESS = "sk-ant-oat01-ACCESS-SECRET"
REFRESH = "sk-ant-ort01-REFRESH-SECRET"


@pytest.fixture
def login(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    creds = tmp_path / ".claude" / ".credentials.json"
    creds.parent.mkdir()
    monkeypatch.setattr(plan_usage, "credentials_path", lambda: creds)
    monkeypatch.setattr(plan_usage, "_LOCK", tmp_path / ".oauth_refresh.lock")
    monkeypatch.setattr(plan_usage, "_read_keychain", lambda: None)

    def write(expires_in_ms: int, access: str = ACCESS) -> None:
        creds.write_text(json.dumps({
            "claudeAiOauth": {
                "accessToken": access, "refreshToken": REFRESH,
                "expiresAt": int(time.time() * 1000) + expires_in_ms,
                "scopes": ["user:inference", "user:profile"],
                "subscriptionType": "max", "rateLimitTier": "default_claude_max_5x",
            },
            "otherField": {"keep": True},
        }))
    return creds, write


class FakeHttp:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, str], Any]] = []
        self.usage_status = 200
        self.token_reply: tuple[int, Any] = (200, {"access_token": "NEW-ACCESS", "refresh_token": "NEW-REFRESH", "expires_in": 28800})

    def __call__(self, req) -> tuple[int, Any]:  # noqa: ANN001
        body = json.loads(req.data) if req.data else None
        self.calls.append((req.full_url, dict(req.header_items()), body))
        if req.full_url == plan_usage.TOKEN_URL:
            return self.token_reply
        assert req.full_url == plan_usage.USAGE_URL
        return (self.usage_status, SAMPLE if self.usage_status == 200 else {"error": "x"})


@pytest.fixture
def http(monkeypatch: pytest.MonkeyPatch) -> FakeHttp:
    fake = FakeHttp()
    monkeypatch.setattr(plan_usage, "_http_json", fake)
    return fake


class TestParse:
    def test_keeps_what_the_app_shows(self) -> None:
        r = plan_usage.parse_usage(SAMPLE)
        assert r["window_5h_percent"] == 51.6 and r["window_1w_percent"] == 87.6
        assert r["source"] == "claude"
        assert r["five_hour_resets_at"].startswith("2026-12-04T03:50:00")
        assert r["seven_day_resets_at"].startswith("2026-12-05T18:00:00")
        limits = r["details"]["limits"]
        assert [(x["kind"], x["percent"], x["model"]) for x in limits] == [
            ("session", 51.6, None), ("weekly_all", 87.6, None), ("weekly_scoped", 63.2, "Fable")]
        assert limits[1]["severity"] == "warning"
        assert [x["name"] for x in r["details"]["breakdown"]["rows"]] == ["Claude Code", "Chats", "Cowork"]
        assert r["details"]["extra_usage"]["enabled"] is False

    def test_drops_unknown_fields(self) -> None:
        assert "tangelo" not in json.dumps(plan_usage.parse_usage(SAMPLE))

    def test_garbage_is_none(self) -> None:
        assert plan_usage.parse_usage(None) is None
        assert plan_usage.parse_usage({"five_hour": None, "seven_day": None}) is None


class TestRead:
    def test_valid_login_reads_usage(self, login, http) -> None:  # noqa: ANN001
        creds, write = login
        write(expires_in_ms=3_600_000)
        r = plan_usage.read_plan_usage()
        assert r and r["window_1w_percent"] == 87.6
        url, headers, _ = http.calls[0]
        assert url == plan_usage.USAGE_URL
        assert headers["Authorization"] == f"Bearer {ACCESS}"
        assert all(c[0] != plan_usage.TOKEN_URL for c in http.calls), "no renewal while valid"

    def test_no_login_is_none_without_network(self, login, http) -> None:  # noqa: ANN001
        assert plan_usage.read_plan_usage() is None
        assert http.calls == []

    def test_about_to_expire_is_left_to_claude_code(self, login, http) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=-30_000)  # expired 30 s ago: inside the grace period
        plan_usage.read_plan_usage()
        assert all(c[0] != plan_usage.TOKEN_URL for c in http.calls)

    def test_expired_login_is_renewed_and_saved(self, login, http) -> None:  # noqa: ANN001
        creds, write = login
        write(expires_in_ms=-10 * 60_000)
        r = plan_usage.read_plan_usage()
        assert r is not None
        url, headers, body = http.calls[0]
        assert url == plan_usage.TOKEN_URL
        assert body == {"grant_type": "refresh_token", "refresh_token": REFRESH,
                        "client_id": plan_usage.CLIENT_ID, "scope": "user:inference user:profile"}
        assert http.calls[1][1]["Authorization"] == "Bearer NEW-ACCESS"
        saved = json.loads(creds.read_text())
        o = saved["claudeAiOauth"]
        assert o["accessToken"] == "NEW-ACCESS" and o["refreshToken"] == "NEW-REFRESH"
        assert o["expiresAt"] > time.time() * 1000 + 7 * 3600 * 1000
        assert o["subscriptionType"] == "max" and saved["otherField"] == {"keep": True}, "other fields untouched"
        assert not plan_usage._LOCK.exists()

    def test_failed_renewal_leaves_the_file_alone(self, login, http) -> None:  # noqa: ANN001
        creds, write = login
        write(expires_in_ms=-10 * 60_000)
        before = creds.read_text()
        http.token_reply = (400, {"error": "invalid_grant"})
        assert plan_usage.read_plan_usage() is None
        assert creds.read_text() == before
        assert not plan_usage._LOCK.exists()

    def test_renewal_skipped_while_another_process_renews(self, login, http) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=-10 * 60_000)
        plan_usage._LOCK.write_text("")
        assert plan_usage.read_plan_usage() is None
        assert all(c[0] != plan_usage.TOKEN_URL for c in http.calls)

    def test_tokens_never_logged(self, login, http, caplog: pytest.LogCaptureFixture) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=-10 * 60_000)
        http.token_reply = (400, {"error": "invalid_grant", "echo": REFRESH})
        caplog.set_level(logging.DEBUG)
        plan_usage.read_plan_usage()
        write(expires_in_ms=3_600_000)
        http.usage_status = 500
        plan_usage.read_plan_usage()
        assert caplog.records, "failures are logged"
        assert ACCESS not in caplog.text and REFRESH not in caplog.text and "SECRET" not in caplog.text

    def test_network_down_is_none(self, login, monkeypatch: pytest.MonkeyPatch) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=3_600_000)

        def boom(req):  # noqa: ANN001
            raise plan_usage.PlanUsageError("could not reach Anthropic (URLError)")
        monkeypatch.setattr(plan_usage, "_http_json", boom)
        assert plan_usage.read_plan_usage() is None


class TestCollector:
    def test_prefers_claude_then_status_line(self, login, http, tmp_path: Path) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=3_600_000)
        r = collect_rate_limits(tmp_path)
        assert r and r[0].source == "claude" and r[0].details["limits"][2]["model"] == "Fable"

    def test_can_be_turned_off(self, login, http, tmp_path: Path) -> None:  # noqa: ANN001
        _, write = login
        write(expires_in_ms=3_600_000)
        assert collect_rate_limits(tmp_path, plan_usage=False) is None
        assert http.calls == []
