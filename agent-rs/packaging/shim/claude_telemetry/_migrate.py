"""One-time ``cc-telemetry migrate --quiet``, started in the background by
``_shim.py`` the first time an old Python command runs after the upgrade.

Usage: python -m claude_telemetry._migrate <path to cc-telemetry>

The shim takes the lock file before starting this, so only one runs at a
time; this removes it when done. Output goes to
``~/.claude-telemetry/logs/migrate.log``. On success the marker
``~/.claude-telemetry/pip-migrated`` is written and the shim never starts it
again; on failure it is retried after a few hours.
"""

import os
import subprocess
import sys
import time

from . import __version__
from ._shim import (
    MIGRATE_FAILED,
    MIGRATE_LOCK,
    MIGRATE_LOG,
    MIGRATED_MARKER,
    _CREATE_NO_WINDOW,
    _WINDOWS,
)


def _write(path, text):
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def _stamp():
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime())


def migrate(exe):
    try:
        if os.path.exists(MIGRATED_MARKER):
            return 0
        os.makedirs(os.path.dirname(MIGRATE_LOG), exist_ok=True)
        # The windowless build on Windows: nothing flashes on screen.
        if _WINDOWS:
            w = os.path.join(os.path.dirname(exe), "cc-telemetryw.exe")
            if os.path.isfile(w):
                exe = w
        with open(MIGRATE_LOG, "ab") as log:
            log.write(("%s cc-telemetry migrate --quiet (pip package %s)\n" % (_stamp(), __version__)).encode())
            log.flush()
            kwargs = {"stdin": subprocess.DEVNULL, "stdout": log, "stderr": log}
            if _WINDOWS:
                kwargs["creationflags"] = _CREATE_NO_WINDOW
            try:
                code = subprocess.call([exe, "migrate", "--quiet"], **kwargs)
            except OSError as e:
                log.write(("could not start %s: %s\n" % (exe, e)).encode())
                code = -1
            log.write(("%s exit code %d\n" % (_stamp(), code)).encode())
        if code == 0:
            _write(MIGRATED_MARKER, "%s %s\n" % (__version__, _stamp()))
            try:
                os.remove(MIGRATE_FAILED)
            except OSError:
                pass
        else:
            _write(MIGRATE_FAILED, "%s exit code %d\n" % (_stamp(), code))
        return code
    finally:
        try:
            os.remove(MIGRATE_LOCK)
        except OSError:
            pass


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.stderr.write(__doc__)
        sys.exit(2)
    sys.exit(0 if migrate(sys.argv[1]) == 0 else 1)
