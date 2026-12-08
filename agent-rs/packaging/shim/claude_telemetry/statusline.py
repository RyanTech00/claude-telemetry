"""``python -m claude_telemetry.statusline`` -> ``cc-telemetry statusline``.

Claude Code's status line command: JSON on stdin, the line on stdout, both
handed to the native program untouched.
"""

import sys

from ._shim import main as _main


def main(argv=None):
    _main(["statusline"] + (sys.argv[1:] if argv is None else list(argv)))


if __name__ == "__main__":
    main()
