"""Agent updates requested from Telegram or the dashboard (agent_updates rows)."""

from __future__ import annotations

import json
import subprocess
from typing import Any

import pytest

from claude_telemetry import __version__, updater


class FakeQuery:
    def __init__(self, db: "FakeDb", table: str) -> None:
        self.db, self.table, self.filters, self.op, self.payload = db, table, [], "select", None

    def select(self, *_a: Any) -> "FakeQuery":
        return self

    def update(self, payload: dict[str, Any]) -> "FakeQuery":
        self.op, self.payload = "update", payload
        return self

    def eq(self, col: str, val: Any) -> "FakeQuery":
        self.filters.append((col, val))
        return self

    def order(self, *_a: Any) -> "FakeQuery":
        return self

    def limit(self, *_a: Any) -> "FakeQuery":
        return self

    def execute(self) -> Any:
        if self.table in self.db.missing:
            raise RuntimeError(f'relation "{self.table}" does not exist')
        rows = [r for r in self.db.tables.setdefault(self.table, []) if all(r.get(c) == v for c, v in self.filters)]
        if self.op == "update":
            for r in rows:
                r.update(self.payload)
            self.db.updates.append((self.table, dict(self.payload), list(self.filters)))
        return type("R", (), {"data": [dict(r) for r in rows]})()


class FakeDb:
    def __init__(self) -> None:
        self.tables: dict[str, list[dict[str, Any]]] = {}
        self.missing: set[str] = set()
        self.updates: list[tuple[str, dict[str, Any], list[Any]]] = []

    def table(self, name: str) -> FakeQuery:
        return FakeQuery(self, name)


NEXT = ".".join(str(int(x) + (1 if i == 2 else 0)) for i, x in enumerate(__version__.split(".")))


def request(**kw: Any) -> dict[str, Any]:
    row = {"id": 1, "machine_id": "m1", "target_version": NEXT, "status": "pending", "requested_via": "telegram",
           "requested_by": "u1", "telegram_chat_id": 42, "telegram_message_id": 7}
    row.update(kw)
    return row


@pytest.fixture
def db() -> FakeDb:
    d = FakeDb()
    d.tables["user_preferences"] = [{"user_id": "u1", "telegram": {"bot_token": "123:SECRET-BOT-TOKEN", "chat_id": 42}}]
    return d


@pytest.fixture
def sent(monkeypatch: pytest.MonkeyPatch) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []

    class Resp:
        def close(self) -> None: ...

    def fake_urlopen(req, timeout=0):  # noqa: ANN001
        out.append({"url": req.full_url, "body": json.loads(req.data)})
        return Resp()
    monkeypatch.setattr(updater.urllib.request, "urlopen", fake_urlopen)
    return out


@pytest.fixture
def pip(monkeypatch: pytest.MonkeyPatch) -> dict[str, Any]:
    state: dict[str, Any] = {"calls": [], "returncode": 0, "stderr": "", "installed": NEXT}

    def fake_run(cmd, **kw):  # noqa: ANN001
        state["calls"].append(cmd)
        if "-c" in cmd:
            return subprocess.CompletedProcess(cmd, 0, stdout=state["installed"] + "\n", stderr="")
        return subprocess.CompletedProcess(cmd, state["returncode"], stdout="", stderr=state["stderr"])
    monkeypatch.setattr(updater.subprocess, "run", fake_run)
    return state


class TestVersions:
    def test_newer(self) -> None:
        assert updater.is_newer("99.0.0") and not updater.is_newer(__version__) and not updater.is_newer("0.0.1")
        assert updater.is_newer("0.10.0", "0.9.9"), "numeric, not text, comparison"
        assert not updater.is_newer("x.y.z")

    @pytest.mark.parametrize("bad", ["0.4", "0.4.1; rm -rf /", "0.4.1 --index-url http://evil", "../x", "", "1.2.3.4"])
    def test_pip_command_takes_only_a_version(self, bad: str) -> None:
        with pytest.raises(ValueError):
            updater.pip_command(bad)

    def test_pip_command_is_exactly_this_package(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(updater, "_user_install", lambda: False)
        cmd = updater.pip_command("1.2.3")
        assert cmd[1:] == ["-m", "pip", "install", "--upgrade", "--disable-pip-version-check", "--no-input", "cc-telemetry==1.2.3"]
        monkeypatch.setattr(updater, "_user_install", lambda: True)
        assert updater.pip_command("1.2.3")[-1] == "--user", "a --user install is upgraded the same way"


class TestRequests:
    def test_installs_reports_and_replies(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request()]
        assert updater.handle_request(db, db.tables["agent_updates"][0], "desktop-main") is True
        row = db.tables["agent_updates"][0]
        assert row["status"] == "done" and row["finished_at"] and row["started_at"]
        assert NEXT in row["message"]
        assert pip["calls"][0][-1] in (f"cc-telemetry=={NEXT}", "--user")
        assert len(sent) == 1 and "desktop-main" in sent[0]["body"]["text"] and sent[0]["body"]["chat_id"] == 42
        assert sent[0]["body"]["reply_parameters"]["message_id"] == 7

    def test_pip_failure_is_reported(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request()]
        pip["returncode"], pip["stderr"] = 1, "ERROR: Could not find a version that satisfies the requirement"
        assert updater.handle_request(db, db.tables["agent_updates"][0], "laptop") is False
        row = db.tables["agent_updates"][0]
        assert row["status"] == "failed" and "Could not find a version" in row["message"]
        assert sent and sent[0]["body"]["text"].startswith("❌")

    def test_wrong_version_after_pip_is_a_failure(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request()]
        pip["installed"] = __version__
        assert updater.handle_request(db, db.tables["agent_updates"][0], "pc") is False
        assert db.tables["agent_updates"][0]["status"] == "failed"

    def test_not_newer_installs_nothing(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request(target_version=__version__)]
        assert updater.handle_request(db, db.tables["agent_updates"][0], "pc") is False
        assert pip["calls"] == [] and db.tables["agent_updates"][0]["status"] == "done"

    def test_garbage_version_installs_nothing(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request(target_version="9.9.9 && calc.exe")]
        assert updater.handle_request(db, db.tables["agent_updates"][0], "pc") is False
        assert pip["calls"] == [] and db.tables["agent_updates"][0]["status"] == "failed" and sent == []

    def test_already_claimed_elsewhere_is_left_alone(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request(status="running")]
        assert updater.handle_request(db, request(), "pc") is False
        assert pip["calls"] == []

    def test_dashboard_requests_dont_reply_on_telegram(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request(requested_via="dashboard", telegram_chat_id=None, telegram_message_id=None)]
        assert updater.handle_request(db, db.tables["agent_updates"][0], "pc") is True
        assert sent == []

    def test_reply_only_to_the_configured_chat(self, db: FakeDb, sent, pip) -> None:  # noqa: ANN001
        db.tables["agent_updates"] = [request(telegram_chat_id=999)]
        updater.handle_request(db, db.tables["agent_updates"][0], "pc")
        assert sent == []

    def test_bot_token_never_logged(self, db: FakeDb, pip, monkeypatch: pytest.MonkeyPatch, caplog: pytest.LogCaptureFixture) -> None:  # noqa: ANN001
        def boom(*_a, **_k):  # noqa: ANN002, ANN003
            raise OSError("connect to https://api.telegram.org/bot123:SECRET-BOT-TOKEN/sendMessage failed")
        monkeypatch.setattr(updater.urllib.request, "urlopen", boom)
        db.tables["agent_updates"] = [request()]
        caplog.set_level("DEBUG")
        updater.handle_request(db, db.tables["agent_updates"][0], "pc")
        assert "SECRET-BOT-TOKEN" not in caplog.text


class TestPolling:
    def test_only_this_machines_pending_requests(self, db: FakeDb) -> None:
        db.tables["agent_updates"] = [request(id=1, machine_id="other"), request(id=2, status="done"), request(id=3)]
        assert updater.pending_request(db, "m1")["id"] == 3

    def test_old_database_without_the_table(self, db: FakeDb) -> None:
        db.missing.add("agent_updates")
        assert updater.pending_request(db, "m1") is None

    def test_turned_off(self, monkeypatch: pytest.MonkeyPatch) -> None:
        def no_client(*_a: Any) -> None:
            raise AssertionError("must not connect")
        monkeypatch.setitem(__import__("sys").modules, "supabase", type("M", (), {"create_client": no_client}))
        assert updater.check_and_update({"features": {"remote_update": False}}) is False

    def test_report_version_tolerates_old_schema(self, db: FakeDb) -> None:
        db.missing.add("machines")
        updater.report_version(db, "m1")  # no exception
        db.missing.clear()
        db.tables["machines"] = [{"id": "m1"}]
        updater.report_version(db, "m1")
        assert db.tables["machines"][0]["agent_version"] == __version__
