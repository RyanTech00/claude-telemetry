"""``python -m claude_telemetry.hook_sync [--detach]`` -> ``cc-telemetry hook-sync [--detach]``.

The Claude Code Stop/SessionEnd hook command the Python agent wrote.
"""

import sys

from ._shim import main as _main


def main(argv=None):
    _main(["hook-sync"] + (sys.argv[1:] if argv is None else list(argv)))


if __name__ == "__main__":
    main()
