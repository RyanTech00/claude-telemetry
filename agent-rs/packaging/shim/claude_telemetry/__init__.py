"""cc-telemetry on PyPI since 0.5.0: the native agent, plus this bridge.

The agent is now one native program (``cc-telemetry``, and ``cc-telemetryw``
on Windows) installed into the Python scripts folder by this wheel. This
package only keeps the commands the Python agent (0.4.x and older) wrote into
Task Scheduler / launchd / systemd, the Claude Code hooks, the status line and
the MCP config working: each ``python -m claude_telemetry.<module>`` runs the
matching command of the native program. See ``_shim.py``.

Standard library only, no dependencies, Python 3.8+.
"""

__version__ = "0.0.0.dev0"  # set by agent-rs/packaging/build_wheel.py
