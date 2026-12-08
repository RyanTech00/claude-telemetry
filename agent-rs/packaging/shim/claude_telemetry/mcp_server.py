"""``python -m claude_telemetry.mcp_server`` -> ``cc-telemetry mcp``.

The MCP server registered in Claude Code: JSON-RPC over stdio, handed to the
native program untouched (exec on macOS/Linux, inherited handles on Windows).
"""

import sys

from ._shim import main as _main


def main(argv=None):
    _main(["mcp"] + (sys.argv[1:] if argv is None else list(argv)))


if __name__ == "__main__":
    main()
