from unittest.mock import MagicMock, patch

from pathlib import Path

from claude_telemetry.cli import _build_hook_command, _run_npx


@patch("claude_telemetry.cli.subprocess.run")
@patch("claude_telemetry.cli.shutil.which")
def test_run_npx_uses_resolved_windows_command(
    mock_which: MagicMock,
    mock_run: MagicMock,
) -> None:
    mock_which.return_value = r"C:\Program Files\nodejs\npx.CMD"
    mock_run.return_value = MagicMock(returncode=0)

    _run_npx("ccusage@18.0.11", "--version")

    mock_run.assert_called_once_with(
        [r"C:\Program Files\nodejs\npx.CMD", "ccusage@18.0.11", "--version"],
        capture_output=True,
        text=True,
        timeout=30,
    )


def test_build_hook_command_uses_powershell_on_windows() -> None:
    script_path = Path(r"C:\Users\TestUser\.claude\hook-session-sync.ps1")

    command = _build_hook_command(script_path, "Windows")

    assert command == (
        'powershell.exe -NoProfile -ExecutionPolicy Bypass '
        '-File "C:\\Users\\TestUser\\.claude\\hook-session-sync.ps1"'
    )
