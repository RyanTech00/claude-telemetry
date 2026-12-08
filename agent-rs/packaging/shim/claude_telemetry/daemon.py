"""``python -m claude_telemetry.daemon [N] [--verbose]`` -> ``cc-telemetry daemon --interval N [--verbose]``.

The command the Python agent registered in Task Scheduler, launchd and
systemd, and the one its updater restarted after an upgrade. On Windows it
runs the windowless ``cc-telemetryw.exe``.
"""

import sys

from ._shim import main as _main


def translate(argv):
    """Old daemon arguments (positional interval in minutes, --verbose) to new ones."""
    interval = None
    rest = []
    for a in argv:
        if interval is None and a.isdigit():
            interval = a
        else:
            rest.append(a)
    out = ["daemon"]
    if interval is not None:
        out += ["--interval", interval]
    return out + rest


def main(argv=None):
    _main(translate(sys.argv[1:] if argv is None else list(argv)), windowless=True)


if __name__ == "__main__":
    main()
