"""``python -m claude_telemetry.cli ARGS`` -> ``cc-telemetry ARGS``."""

import sys

from ._shim import main as _main


def main(argv=None):
    _main(sys.argv[1:] if argv is None else list(argv))


if __name__ == "__main__":
    main()
