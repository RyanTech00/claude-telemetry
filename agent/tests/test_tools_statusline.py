"""Bundled tools (pinned ccusage) and the status line recorder."""

import io
import json
from pathlib import Path

import pytest

from claude_telemetry import statusline, tools


@pytest.fixture
def tools_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    d = tmp_path / "tools"
    monkeypatch.setattr(tools, "TOOLS_DIR", d)
    monkeypatch.setattr(tools, "_LOCK", d / ".install.lock")
    return d


def _fake_package(tools_dir: Path, name: str, version: str, bin_field: object) -> None:
    pkg = tools_dir / "node_modules" / name
    pkg.mkdir(parents=True)
    (pkg / "package.json").write_text(json.dumps({"name": name, "version": version, "bin": bin_field}))


class TestTools:
    def test_installed_version(self, tools_dir: Path) -> None:
        assert tools.installed_version("ccusage") is None
        _fake_package(tools_dir, "ccusage", "1.2.3", "dist/cli.js")
        assert tools.installed_version("ccusage") == "1.2.3"

    def test_ensure_tools_skips_when_pinned_version_present(self, tools_dir: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        _fake_package(tools_dir, "ccusage", tools.CCUSAGE_VERSION, "dist/cli.js")
        monkeypatch.setattr(tools.subprocess, "run", lambda *a, **k: pytest.fail("must not run npm"))
        assert tools.ensure_tools() == {"ccusage": tools.CCUSAGE_VERSION}

    def test_ensure_tools_installs_pinned_version(self, tools_dir: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        calls: list[list[str]] = []
        monkeypatch.setattr(tools, "node_executable", lambda: "node")
        monkeypatch.setattr(tools, "_npm_command", lambda node: [node, "npm-cli.js"])

        def fake_run(cmd, **kwargs):  # noqa: ANN001
            calls.append(cmd)
            _fake_package(tools_dir, "ccusage", tools.CCUSAGE_VERSION, "dist/cli.js")

            class R:
                returncode = 0
                stderr = ""
            return R()

        monkeypatch.setattr(tools.subprocess, "run", fake_run)
        tools.ensure_tools()
        assert len(calls) == 1
        assert f"ccusage@{tools.CCUSAGE_VERSION}" in calls[0]
        assert "--prefix" in calls[0] and str(tools_dir) in calls[0]
        assert not (tools_dir / ".install.lock").exists()

    def test_ensure_tools_reports_npm_failure(self, tools_dir: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(tools, "node_executable", lambda: "node")
        monkeypatch.setattr(tools, "_npm_command", lambda node: [node, "npm-cli.js"])

        class R:
            returncode = 1
            stderr = "network down"
        monkeypatch.setattr(tools.subprocess, "run", lambda *a, **k: R())
        with pytest.raises(tools.ToolsError, match="network down"):
            tools.ensure_tools()
        assert not (tools_dir / ".install.lock").exists()

    def test_ccusage_command_uses_node_and_bin(self, tools_dir: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        _fake_package(tools_dir, "ccusage", tools.CCUSAGE_VERSION, {"ccusage": "dist/cli.js"})
        monkeypatch.setattr(tools, "node_executable", lambda: "/opt/node")
        cmd = tools.ccusage_command("daily", "--json")
        assert cmd[0] == "/opt/node"
        assert cmd[1].endswith(str(Path("ccusage") / "dist" / "cli.js"))
        assert cmd[2:] == ["claude", "daily", "--json"]


class TestStatusline:
    SAMPLE = {
        "model": {"display_name": "Opus 5.5"},
        "rate_limits": {"five_hour": {"used_percentage": 12.4}, "seven_day": {"used_percentage": 51}},
        "cost": {"total_cost_usd": 0.4567},
    }

    def test_summary(self) -> None:
        assert statusline.summary(self.SAMPLE) == "Opus 5.5 · 5h 12% · week 51% · $0.46"
        assert statusline.summary({}) == ""

    def test_record_then_read(self, tmp_path: Path) -> None:
        statusline.record(self.SAMPLE, tmp_path)
        rows = statusline.latest_rate_limits(tmp_path)
        assert rows[0]["window_5h_percent"] == 12.4
        assert rows[0]["window_1w_percent"] == 51

    def test_main_prints_summary_and_records(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(statusline.Path, "home", lambda: tmp_path)
        (tmp_path / ".claude").mkdir()
        stdin = io.TextIOWrapper(io.BytesIO(json.dumps(self.SAMPLE).encode()), encoding="utf-8")
        out = io.TextIOWrapper(io.BytesIO(), encoding="utf-8")
        monkeypatch.setattr("sys.stdin", stdin)
        monkeypatch.setattr("sys.stdout", out)
        assert statusline.main() == 0
        out.flush()
        assert out.buffer.getvalue().decode("utf-8") == "Opus 5.5 · 5h 12% · week 51% · $0.46"
        assert (tmp_path / ".claude" / "statusline.jsonl").exists()

    def test_main_ignores_bad_input(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr("sys.stdin", io.TextIOWrapper(io.BytesIO(b"not json"), encoding="utf-8"))
        assert statusline.main() == 0

    def test_log_is_trimmed(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(statusline, "_MAX_BYTES", 2000)
        for _ in range(60):
            statusline.record(self.SAMPLE, tmp_path)
        assert statusline.log_path(tmp_path).stat().st_size <= 2000 + 200
        assert statusline.latest_rate_limits(tmp_path)
