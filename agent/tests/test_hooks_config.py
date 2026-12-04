"""Tests for hook configuration (v0.4.0): merge without clobbering, legacy detection."""

from claude_telemetry.hooks_config import (
    build_hook_command,
    hook_state,
    is_legacy_hook,
    merge_hooks,
)

CMD = "/usr/bin/python3 -m claude_telemetry.hook_sync --detach"


def _commands(settings, event):
    out = []
    for entry in settings["hooks"][event]:
        for h in entry.get("hooks", [entry]):
            out.append(h["command"])
    return out


class TestBuildHookCommand:
    def test_posix_plain(self):
        assert build_hook_command("/usr/bin/python3", "Linux") == CMD

    def test_posix_path_with_spaces_is_quoted(self):
        cmd = build_hook_command("/opt/my python/bin/python3", "Darwin")
        assert cmd == '"/opt/my python/bin/python3" -m claude_telemetry.hook_sync --detach'

    def test_windows_uses_forward_slashes(self):
        cmd = build_hook_command(r"C:\Python313\pythonw.exe", "Windows")
        assert cmd == "C:/Python313/pythonw.exe -m claude_telemetry.hook_sync --detach"
        assert "\\" not in cmd


class TestMergeHooks:
    def test_empty_settings(self):
        out = merge_hooks({}, CMD)
        assert _commands(out, "SessionEnd") == [CMD]
        assert _commands(out, "Stop") == [CMD]

    def test_keeps_other_tools_hooks_and_settings(self):
        settings = {
            "model": "opus",
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "audit"}]}],
            },
        }
        out = merge_hooks(settings, CMD)
        assert out["model"] == "opus"
        assert out["hooks"]["PreToolUse"] == settings["hooks"]["PreToolUse"]
        assert _commands(out, "Stop") == ["notify-send done", CMD]
        # input untouched
        assert _commands(settings, "Stop") == ["notify-send done"]

    def test_replaces_legacy_script_and_is_idempotent(self):
        legacy = r"C:\Users\me\.claude\hook-session-sync.ps1"
        settings = {"hooks": {e: [{"hooks": [{"type": "command", "command": legacy}]}] for e in ("SessionEnd", "Stop")}}
        once = merge_hooks(settings, CMD)
        twice = merge_hooks(once, CMD)
        assert _commands(twice, "SessionEnd") == [CMD]
        assert _commands(twice, "Stop") == [CMD]

    def test_mixed_entry_keeps_foreign_hook(self):
        settings = {"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "~/.claude/hook-session-sync.sh"},
            {"type": "command", "command": "say done"},
        ]}]}}
        out = merge_hooks(settings, CMD)
        assert _commands(out, "Stop") == ["say done", CMD]


class TestHookState:
    def test_states(self):
        assert hook_state({}) == {"SessionEnd": None, "Stop": None}
        legacy = {"hooks": {"Stop": [{"hooks": [{"command": "/home/a/.claude/hook-session-sync.sh"}]}]}}
        assert hook_state(legacy) == {"SessionEnd": None, "Stop": "legacy"}
        assert hook_state(merge_hooks(legacy, CMD)) == {"SessionEnd": "current", "Stop": "current"}

    def test_is_legacy(self):
        assert is_legacy_hook("hook-session-sync.ps1")
        assert not is_legacy_hook(CMD)
        assert not is_legacy_hook("something-else")


class TestStatuslineCommand:
    def test_build_module_command(self) -> None:
        from claude_telemetry.hooks_config import build_module_command
        cmd = build_module_command(r"C:\Python313\python.exe", "claude_telemetry.statusline", system="Windows")
        assert cmd == "C:/Python313/python.exe -m claude_telemetry.statusline"

    def test_is_our_statusline(self) -> None:
        from claude_telemetry.hooks_config import is_our_statusline
        assert is_our_statusline("C:/py/python.exe -m claude_telemetry.statusline")
        assert is_our_statusline(r"C:\Users\me\.claude\statusline.ps1")
        assert not is_our_statusline("npx ccusage statusline")
