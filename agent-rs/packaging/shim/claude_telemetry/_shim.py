"""Run the native cc-telemetry program in place of the old Python modules.

What the Python agent wrote on a machine, and what it runs now:

    python -m claude_telemetry.daemon [N] [--verbose]  -> cc-telemetry daemon --interval N [--verbose]
    python -m claude_telemetry.hook_sync [--detach]    -> cc-telemetry hook-sync [--detach]
    python -m claude_telemetry.statusline              -> cc-telemetry statusline
    python -m claude_telemetry.mcp_server              -> cc-telemetry mcp
    python -m claude_telemetry[.cli] ARGS              -> cc-telemetry ARGS

stdin, stdout and stderr are handed to the program untouched (the status line
and the MCP server speak over them). On macOS and Linux the Python process is
replaced by the program (``exec``), so launchd and systemd keep tracking the
same process id. Windows has no real ``exec``: the program runs as a child
with the same standard handles, and its exit code is passed on.

The first time any of these runs, ``cc-telemetry migrate --quiet`` is started
once in the background, so the old Python references get rewritten to the
native program and Python drops out of the picture. A marker file in
``~/.claude-telemetry/`` records that it succeeded.

The child gets ``CC_TELEMETRY_PIP_PYTHON=<this python>`` so that its updater
knows this copy came from pip and updates it with pip.
"""

import os
import subprocess
import sys
import sysconfig
import time

from . import __version__

PIP_PYTHON_ENV = "CC_TELEMETRY_PIP_PYTHON"
# Set for the child to the program we start: if that "cc-telemetry" turns out
# to run this shim again (a stale Python launcher from 0.4.x), stop instead of
# looping.
_GUARD_ENV = "CC_TELEMETRY_PIP_SHIM"
# Set to 1 to never start the one-time migration (tests, packagers).
NO_MIGRATE_ENV = "CC_TELEMETRY_NO_MIGRATE"

APP_DIR = os.path.join(os.path.expanduser("~"), ".claude-telemetry")
MIGRATED_MARKER = os.path.join(APP_DIR, "pip-migrated")
MIGRATE_FAILED = os.path.join(APP_DIR, "pip-migrate-failed")
MIGRATE_LOCK = os.path.join(APP_DIR, "pip-migrate.lock")
MIGRATE_LOG = os.path.join(APP_DIR, "logs", "migrate.log")
RETRY_FAILED_AFTER_S = 6 * 3600
LOCK_STALE_AFTER_S = 600

_WINDOWS = os.name == "nt"
_CREATE_NO_WINDOW = 0x08000000
_DETACHED_PROCESS = 0x00000008
_CREATE_NEW_PROCESS_GROUP = 0x00000200


# --- finding the program ----------------------------------------------------

def _exe_names(windowless):
    if _WINDOWS:
        return ["cc-telemetryw.exe", "cc-telemetry.exe"] if windowless else ["cc-telemetry.exe"]
    return ["cc-telemetry"]


def _norm(path):
    return os.path.normcase(os.path.realpath(path))


def _scripts_dirs():
    """Candidate script folders, the one pip used for this package first."""
    dirs = []
    here = _norm(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    schemes = []
    try:
        schemes = list(sysconfig.get_scheme_names())
    except Exception:
        pass
    # The scheme whose purelib/platlib is where this package lives: its
    # scripts folder is where pip put the program (venv, system or --user).
    for scheme in schemes:
        try:
            libs = {sysconfig.get_path("purelib", scheme), sysconfig.get_path("platlib", scheme)}
            if any(lib and _norm(lib) == here for lib in libs):
                dirs.append(sysconfig.get_path("scripts", scheme))
        except Exception:
            continue
    try:
        dirs.append(sysconfig.get_path("scripts"))
    except Exception:
        pass
    try:
        if hasattr(sysconfig, "get_preferred_scheme"):
            user_scheme = sysconfig.get_preferred_scheme("user")
        elif _WINDOWS:
            user_scheme = "nt_user"
        elif sys.platform == "darwin" and getattr(sys, "_framework", None):
            user_scheme = "osx_framework_user"
        else:
            user_scheme = "posix_user"
        dirs.append(sysconfig.get_path("scripts", user_scheme))
    except Exception:
        pass
    exe_dir = os.path.dirname(os.path.abspath(sys.executable or ""))
    if exe_dir:
        dirs.append(exe_dir)
        if _WINDOWS:
            dirs.append(os.path.join(exe_dir, "Scripts"))
    out, seen = [], set()
    for d in dirs:
        if d and _norm(d) not in seen:
            seen.add(_norm(d))
            out.append(d)
    return out


def _from_record(names):
    """The program as listed in this distribution's RECORD (slower, exact)."""
    try:
        from importlib import metadata
    except ImportError:  # pragma: no cover - Python < 3.8
        return None
    try:
        files = metadata.files("cc-telemetry") or []
    except Exception:
        return None
    for name in names:
        for f in files:
            if f.name.lower() == name.lower():
                path = str(f.locate())
                if os.path.isfile(path):
                    return path
    return None


def find_binary(windowless=False):
    """Path of the native program, or None."""
    names = _exe_names(windowless)
    dirs = _scripts_dirs()
    for name in names:
        for d in dirs:
            path = os.path.join(d, name)
            if os.path.isfile(path):
                return path
    path = _from_record(names)
    if path:
        return path
    for name in names:  # the install script's folder, as a last resort
        path = os.path.join(APP_DIR, "bin", name)
        if os.path.isfile(path):
            return path
    return None


# --- one-time migration -----------------------------------------------------

def _age(path):
    try:
        return time.time() - os.path.getmtime(path)
    except OSError:
        return None


def migration_due():
    if os.environ.get(NO_MIGRATE_ENV) == "1":
        return False
    if os.path.exists(MIGRATED_MARKER):
        return False
    failed_age = _age(MIGRATE_FAILED)
    if failed_age is not None and failed_age < RETRY_FAILED_AFTER_S:
        return False
    lock_age = _age(MIGRATE_LOCK)
    if lock_age is not None and lock_age < LOCK_STALE_AFTER_S:
        return False
    return True


def take_migrate_lock():
    """Create the lock file atomically; False if another run holds it.

    Taken here, before the helper starts, so that the status line, the hook
    and the daemon starting at the same moment after the upgrade start one
    migration between them, not three. The helper removes it when done.
    """
    try:
        os.makedirs(APP_DIR, exist_ok=True)
    except OSError:
        return False
    for _ in range(2):
        try:
            fd = os.open(MIGRATE_LOCK, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            age = _age(MIGRATE_LOCK)
            if age is None or age < LOCK_STALE_AFTER_S:
                return False
            try:
                os.remove(MIGRATE_LOCK)  # left by a run that died
            except OSError:
                return False
            continue
        except OSError:
            return False
        os.write(fd, str(os.getpid()).encode())
        os.close(fd)
        return True
    return False


def _start_migration(exe, env):
    """Run ``python -m claude_telemetry._migrate <exe>`` detached, so the
    command that triggered it is not delayed and its stdout stays clean."""
    if not take_migrate_lock():
        return
    args = [sys.executable, "-m", "claude_telemetry._migrate", exe]
    kwargs = {
        "stdin": subprocess.DEVNULL,
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "close_fds": True,
        "env": env,
        "cwd": os.path.expanduser("~"),
    }
    if _WINDOWS:
        kwargs["creationflags"] = _DETACHED_PROCESS | _CREATE_NEW_PROCESS_GROUP | _CREATE_NO_WINDOW
    else:
        kwargs["start_new_session"] = True
    try:
        subprocess.Popen(args, **kwargs)
    except OSError:
        try:
            os.remove(MIGRATE_LOCK)
        except OSError:
            pass


# --- running it -------------------------------------------------------------

def _has_console():
    if not _WINDOWS:
        return True
    try:
        import ctypes
        return bool(ctypes.windll.kernel32.GetConsoleWindow())
    except Exception:
        return True


def _std_handle(stream):
    """The stream's file descriptor for the child, or DEVNULL (pythonw has none)."""
    try:
        if stream is not None:
            fd = stream.fileno()
            if fd >= 0:
                return fd
    except (AttributeError, OSError, ValueError):
        pass
    return subprocess.DEVNULL


def _error(message):
    try:
        if sys.stderr is not None:
            sys.stderr.write("cc-telemetry: " + message + "\n")
            sys.stderr.flush()
    except Exception:
        pass


def run(args, windowless=False):
    """Run ``cc-telemetry <args>``; returns its exit code (Windows) or does not
    return (macOS/Linux: exec)."""
    exe = find_binary(windowless)
    if exe is None:
        _error(
            "the native program was not found next to this Python (%s). "
            "Reinstall: python -m pip install --force-reinstall cc-telemetry" % (sys.executable,)
        )
        return 1
    if os.environ.get(_GUARD_ENV) == _norm(exe):
        _error(
            "%s is a launcher of the old Python agent, not the native program. "
            "Reinstall: python -m pip install --force-reinstall cc-telemetry" % (exe,)
        )
        return 1

    env = dict(os.environ)
    env[PIP_PYTHON_ENV] = sys.executable
    env[_GUARD_ENV] = _norm(exe)
    if migration_due() and not (args and args[0] == "migrate"):
        _start_migration(exe, env)

    argv = [exe] + list(args)
    if not _WINDOWS:
        for stream in (sys.stdout, sys.stderr):
            try:
                if stream is not None:
                    stream.flush()
            except Exception:
                pass
        try:
            os.execve(exe, argv, env)
        except OSError as e:
            _error("could not start %s: %s" % (exe, e))
            return 1

    kwargs = {
        "env": env,
        "stdin": _std_handle(sys.stdin),
        "stdout": _std_handle(sys.stdout),
        "stderr": _std_handle(sys.stderr),
    }
    if not _has_console():
        kwargs["creationflags"] = _CREATE_NO_WINDOW
    try:
        for stream in (sys.stdout, sys.stderr):
            if stream is not None:
                stream.flush()
    except Exception:
        pass
    try:
        proc = subprocess.Popen(argv, **kwargs)
    except OSError as e:
        _error("could not start %s: %s" % (exe, e))
        return 1
    while True:
        try:
            return proc.wait()
        except KeyboardInterrupt:
            # The child got the same Ctrl+C; let it decide when to stop.
            continue


def main(args, windowless=False):
    sys.exit(run(args, windowless=windowless))


__all__ = ["__version__", "find_binary", "run", "main"]
