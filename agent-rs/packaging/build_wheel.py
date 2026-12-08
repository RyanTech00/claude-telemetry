#!/usr/bin/env python3
"""Build the cc-telemetry wheel for one target from the native binaries.

    python packaging/build_wheel.py --target x86_64-pc-windows-msvc \
        --bin-dir target/x86_64-pc-windows-msvc/release --out dist

The wheel holds:

- the native program in ``cc_telemetry-<v>.data/scripts/`` (``cc-telemetry``,
  plus ``cc-telemetryw.exe`` on Windows), so pip puts it in the Python
  scripts folder, on PATH like any console script;
- ``claude_telemetry/``, the stdlib-only shim from ``packaging/shim/`` that
  keeps the old ``python -m claude_telemetry.<module>`` commands working;
- METADATA with no dependencies and ``Requires-Python: >=3.8``.

Standard library only. The output is reproducible: fixed timestamps, sorted
entries. ``--verify WHEEL`` re-reads a wheel and checks its RECORD.
"""

import argparse
import base64
import hashlib
import io
import os
import re
import stat
import sys
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE_DIR = os.path.dirname(HERE)
REPO_DIR = os.path.dirname(CRATE_DIR)
SHIM_DIR = os.path.join(HERE, "shim", "claude_telemetry")

DIST_NAME = "cc-telemetry"
DIST_FILE_NAME = "cc_telemetry"  # normalized for file names

# Rust target triple -> (wheel platform tag, OS classifier, binaries).
# Linux binaries are static musl builds: they run on glibc and musl systems
# alike, so the wheel carries both the manylinux and the musllinux tag.
TARGETS = {
    "x86_64-pc-windows-msvc": ("win_amd64", "Microsoft :: Windows", ["cc-telemetry.exe", "cc-telemetryw.exe"]),
    "aarch64-pc-windows-msvc": ("win_arm64", "Microsoft :: Windows", ["cc-telemetry.exe", "cc-telemetryw.exe"]),
    "x86_64-apple-darwin": ("macosx_10_12_x86_64", "MacOS", ["cc-telemetry"]),
    "aarch64-apple-darwin": ("macosx_11_0_arm64", "MacOS", ["cc-telemetry"]),
    "x86_64-unknown-linux-musl": (
        "manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_1_x86_64",
        "POSIX :: Linux",
        ["cc-telemetry"],
    ),
    "aarch64-unknown-linux-musl": (
        "manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64",
        "POSIX :: Linux",
        ["cc-telemetry"],
    ),
}

# 1980-01-01 is the earliest a zip can store; SOURCE_DATE_EPOCH overrides.
_DEFAULT_DATE = (1980, 1, 1, 0, 0, 0)

SUMMARY = "Claude Code usage tracker agent: native program, syncs usage to your Supabase dashboard"

DESCRIPTION = """\
# cc-telemetry

Tracks Claude Code usage (tokens, cost, sessions, 5-hour blocks, plan limits)
on every PC you use and syncs it to your own Supabase project, for the
claude-telemetry dashboard.

Since 0.5.0 the agent is one native program. This wheel contains it: no
dependencies, nothing else to download, and Python is only needed to run pip.

```
pip install cc-telemetry
cc-telemetry setup
```

Upgrading from 0.4.x: `pip install -U cc-telemetry`. The commands the Python
agent registered (scheduled task / launchd / systemd service, Claude Code
hooks, status line, MCP server) keep working and are moved to the native
program by `cc-telemetry migrate`, which runs once on its own.

Without Python, use the install scripts or the binaries from
[GitHub Releases](https://github.com/RyanTech00/claude-telemetry/releases).
"""

PROJECT_URLS = [
    ("Homepage", "https://github.com/RyanTech00/claude-telemetry"),
    ("Repository", "https://github.com/RyanTech00/claude-telemetry"),
    ("Issues", "https://github.com/RyanTech00/claude-telemetry/issues"),
    ("Changelog", "https://github.com/RyanTech00/claude-telemetry/releases"),
]


def crate_version():
    """``version`` from the [package] table of agent-rs/Cargo.toml."""
    with open(os.path.join(CRATE_DIR, "Cargo.toml"), encoding="utf-8") as f:
        text = f.read()
    m = re.search(r'^\[package\]\s*$(.*?)(?=^\[|\Z)', text, re.M | re.S)
    v = m and re.search(r'^version\s*=\s*"([^"]+)"', m.group(1), re.M)
    if not v:
        raise SystemExit("version not found in Cargo.toml")
    return v.group(1)


def _record_hash(data):
    digest = hashlib.sha256(data).digest()
    return "sha256=" + base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


def _zip_date():
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch:
        import time
        t = time.gmtime(max(int(epoch), 315532800))  # not before 1980
        return (t.tm_year, t.tm_mon, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec)
    return _DEFAULT_DATE


def expand_tags(platform_tag):
    return ["py3-none-" + p for p in platform_tag.split(".")]


def metadata_text(version, os_classifier):
    lines = [
        "Metadata-Version: 2.1",
        "Name: " + DIST_NAME,
        "Version: " + version,
        "Summary: " + SUMMARY,
        "License: MIT",
        "Keywords: claude,claude-code,usage,tracking,telemetry,mcp,tokens,cost",
    ]
    lines += ["Project-URL: %s, %s" % u for u in PROJECT_URLS]
    for c in [
        "Development Status :: 4 - Beta",
        "Environment :: Console",
        "Intended Audience :: Developers",
        "License :: OSI Approved :: MIT License",
        "Operating System :: " + os_classifier,
        "Programming Language :: Python :: 3",
        "Programming Language :: Rust",
        "Topic :: System :: Monitoring",
    ]:
        lines.append("Classifier: " + c)
    lines += [
        "Requires-Python: >=3.8",
        "License-File: LICENSE",
        "Description-Content-Type: text/markdown",
    ]
    return "\n".join(lines) + "\n\n" + DESCRIPTION


def wheel_text(platform_tag):
    lines = [
        "Wheel-Version: 1.0",
        "Generator: cc-telemetry build_wheel.py",
        "Root-Is-Purelib: false",
    ]
    lines += ["Tag: " + t for t in expand_tags(platform_tag)]
    return "\n".join(lines) + "\n"


def shim_files(version):
    """(archive path, bytes) of the shim package, with __version__ set."""
    out = []
    for name in sorted(os.listdir(SHIM_DIR)):
        if not name.endswith(".py"):
            continue
        with open(os.path.join(SHIM_DIR, name), "rb") as f:
            data = f.read()
        if name == "__init__.py":
            data, n = re.subn(rb'^__version__ = "[^"]*"', b'__version__ = "' + version.encode() + b'"', data, flags=re.M)
            if n != 1:
                raise SystemExit("__version__ line not found in shim/__init__.py")
        out.append(("claude_telemetry/" + name, data.replace(b"\r\n", b"\n")))
    return out


def build(target, bin_dir, out_dir, version=None):
    if target not in TARGETS:
        raise SystemExit("unknown target %r; known: %s" % (target, ", ".join(sorted(TARGETS))))
    version = version or crate_version()
    platform_tag, os_classifier, binaries = TARGETS[target]
    data_dir = "%s-%s.data" % (DIST_FILE_NAME, version)
    info_dir = "%s-%s.dist-info" % (DIST_FILE_NAME, version)

    entries = []  # (archive path, bytes, executable)
    for path, data in shim_files(version):
        entries.append((path, data, False))
    for name in binaries:
        src = os.path.join(bin_dir, name)
        if not os.path.isfile(src):
            raise SystemExit("missing binary: %s" % src)
        with open(src, "rb") as f:
            entries.append(("%s/scripts/%s" % (data_dir, name), f.read(), True))
    with open(os.path.join(REPO_DIR, "LICENSE"), "rb") as f:
        entries.append((info_dir + "/LICENSE", f.read(), False))
    entries.append((info_dir + "/METADATA", metadata_text(version, os_classifier).encode("utf-8"), False))
    entries.append((info_dir + "/WHEEL", wheel_text(platform_tag).encode("utf-8"), False))

    record = io.StringIO()
    for path, data, _ in entries:
        record.write("%s,%s,%d\n" % (path, _record_hash(data), len(data)))
    record.write("%s/RECORD,,\n" % info_dir)
    entries.append((info_dir + "/RECORD", record.getvalue().encode("utf-8"), False))

    os.makedirs(out_dir, exist_ok=True)
    wheel_name = "%s-%s-py3-none-%s.whl" % (DIST_FILE_NAME, version, platform_tag)
    wheel_path = os.path.join(out_dir, wheel_name)
    date = _zip_date()
    with zipfile.ZipFile(wheel_path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        # dist-info last, as the wheel spec recommends.
        for path, data, executable in entries:
            info = zipfile.ZipInfo(path, date_time=date)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3  # unix, so the mode below is honoured
            mode = 0o755 if executable else 0o644
            info.external_attr = (stat.S_IFREG | mode) << 16
            zf.writestr(info, data, compresslevel=9)
    verify(wheel_path)
    return wheel_path


def verify(wheel_path):
    """Check every file against RECORD, and that the wheel declares no dependencies."""
    with zipfile.ZipFile(wheel_path) as zf:
        names = zf.namelist()
        record_name = next(n for n in names if n.endswith(".dist-info/RECORD"))
        rows = {}
        for line in zf.read(record_name).decode("utf-8").splitlines():
            path, digest, size = line.rsplit(",", 2)
            rows[path] = (digest, size)
        if set(rows) != set(names):
            raise SystemExit("RECORD does not list exactly the wheel's files")
        for name in names:
            if name == record_name:
                continue
            data = zf.read(name)
            if rows[name] != (_record_hash(data), str(len(data))):
                raise SystemExit("RECORD mismatch for " + name)
        meta = zf.read(next(n for n in names if n.endswith(".dist-info/METADATA"))).decode("utf-8")
        if "Requires-Dist:" in meta:
            raise SystemExit("the wheel must not have dependencies")
    return True


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--target", help="Rust target triple, one of: " + ", ".join(sorted(TARGETS)))
    p.add_argument("--bin-dir", help="folder with the built binaries for that target")
    p.add_argument("--out", default="dist", help="output folder (default: dist)")
    p.add_argument("--version", help="package version (default: agent-rs/Cargo.toml)")
    p.add_argument("--verify", metavar="WHEEL", help="only check an existing wheel")
    p.add_argument("--print-version", action="store_true", help="print the version in agent-rs/Cargo.toml and exit")
    a = p.parse_args(argv)
    if a.print_version:
        print(crate_version())
        return 0
    if a.verify:
        verify(a.verify)
        print("ok " + a.verify)
        return 0
    if not a.target or not a.bin_dir:
        p.error("--target and --bin-dir are required")
    path = build(a.target, a.bin_dir, a.out, a.version)
    print("%s (%d bytes)" % (path, os.path.getsize(path)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
