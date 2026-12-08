"""Compare the Rust collector's records with the Python agent's, on this machine.

    python agent-rs/scripts/compare.py [path/to/cc-telemetry] [options]

    --only daily,sessions,blocks,effort   what to compare (default: all four)
    --claude-dir DIR    read DIR instead of ~/.claude (sets CLAUDE_CONFIG_DIR
                        for ccusage and the Rust collector)
    --offline           Rust prices with its embedded table (CC_TELEMETRY_OFFLINE=1);
                        by default it may refresh from LiteLLM, as ccusage does
    --since YYYY-MM-DD  effort: only from that day (as a sync after the first)
    --snapshot          compare on a frozen copy of the transcripts (hard links,
                        copies for files changed in the last hour), so sessions
                        running meanwhile cannot make the two sides differ

Runs the Python agent's collectors from this repository's `agent/` folder
(which call ccusage) and `cc-telemetry collect`, back to back, and reports
every record that differs. For effort it runs `collect_effort_usage` and the
`effort` example (`cargo build --release --example effort`). Token counts must
match exactly; costs to 1e-9 relative (float summation order).
Exit code 0 when everything matches.

Effort on Windows: Python cannot open transcript paths longer than 260
characters unless long paths are enabled, and skips them silently. The Rust
port reads them. The comparison gives Python the `\\\\?\\` form of the folder
so both read every file, and reports what the limit costs the Python agent.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import math
import os
import shutil
import subprocess
import tempfile
import time
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
REPO = HERE.parent
sys.path.insert(0, str(REPO / "agent"))  # the repository's Python agent, not an installed one

from claude_telemetry import collector, effort  # noqa: E402

EXE_NAME = "cc-telemetry.exe" if os.name == "nt" else "cc-telemetry"
EFFORT_NAME = "effort.exe" if os.name == "nt" else "effort"

KEYS = {
    "daily": ("date", "project", "model"),
    "sessions": ("session_id",),
    "blocks": ("block_start",),
    "effort": ("date", "project", "model", "effort"),
}


def python_records(kinds: list[str]) -> dict[str, list[dict]]:
    run = {
        "daily": collector.collect_daily_usage,
        "sessions": collector.collect_session_usage,
        "blocks": collector.collect_blocks_usage,
    }
    return {k: [dataclasses.asdict(r) for r in run[k]()] for k in kinds if k in run}


def rust_records(exe: Path, kinds: list[str], env: dict) -> dict[str, list[dict]]:
    out = {}
    for k in kinds:
        if k == "effort":
            continue
        res = subprocess.run([str(exe), "collect", "--only", k], capture_output=True, check=True, env=env)
        out.update(json.loads(res.stdout.decode("utf-8")))
    return out


def long_form(p: Path) -> Path:
    s = os.path.abspath(p)
    return Path(s if os.name != "nt" or s.startswith("\\\\?\\") else "\\\\?\\" + s)


def snapshot(claude_dir: Path) -> Path:
    """A frozen `projects/` tree in a temp folder; idle files hard-linked, active ones copied."""
    dest = Path(tempfile.mkdtemp(prefix="cc-compare-"))
    src = long_form(claude_dir) / "projects"
    recent = time.time() - 3600
    for dirpath, _dirs, files in os.walk(src):
        rel = Path(dirpath).relative_to(src)
        target = long_form(dest) / "projects" / rel
        target.mkdir(parents=True, exist_ok=True)
        for f in files:
            a, b = Path(dirpath) / f, target / f
            if a.stat().st_mtime < recent:
                try:
                    os.link(a, b)
                    continue
                except OSError:
                    pass
            shutil.copy2(a, b)
    return dest


def same(a: object, b: object) -> bool:
    if isinstance(a, float) or isinstance(b, float):
        a, b = float(a or 0), float(b or 0)
        return math.isclose(a, b, rel_tol=1e-9, abs_tol=1e-9)
    return a == b


def group(rows: list[dict], key: tuple[str, ...]) -> dict[tuple, list[dict]]:
    """Rows by key; rows sharing a key (two folders mapping to one project name) sorted by cost."""
    out: dict[tuple, list[dict]] = {}
    for r in rows:
        out.setdefault(tuple(r[f] for f in key), []).append(r)
    for v in out.values():
        v.sort(key=lambda r: (float(r.get("cost_usd") or 0), r["total_tokens"]))
    return out


def compare(kind: str, py: list[dict], rs: list[dict]) -> int:
    key = KEYS[kind]
    dup = [k for k, n in Counter(tuple(r[f] for f in key) for r in py).items() if n > 1]
    if dup:
        print(f"  note: Python has {len(dup)} duplicate {kind} keys (sync keeps the highest cost)")
    py_by = group(py, key)
    rs_by = group(rs, key)
    bad = 0
    worst = 0.0
    for k in sorted(py_by.keys() - rs_by.keys()):
        print(f"  missing in Rust: {k}")
        bad += 1
    for k in sorted(rs_by.keys() - py_by.keys()):
        print(f"  extra in Rust:   {k}")
        bad += 1
    for k in sorted(py_by.keys() & rs_by.keys()):
        if len(py_by[k]) != len(rs_by[k]):
            bad += 1
            print(f"  {k}: python has {len(py_by[k])} rows, Rust {len(rs_by[k])}")
            continue
        for p, r in zip(py_by[k], rs_by[k]):
            diffs = [f for f in p if not same(p[f], r.get(f))]
            if diffs:
                bad += 1
                print(f"  differs {k}: " + ", ".join(f"{f}: py={p[f]!r} rs={r.get(f)!r}" for f in diffs))
            if "cost_usd" in p:
                a, b = float(p["cost_usd"] or 0), float(r.get("cost_usd") or 0)
                if a or b:
                    worst = max(worst, abs(a - b) / max(abs(a), abs(b)))
    order = "same order" if [tuple(r[f] for f in key) for r in py] == [tuple(r[f] for f in key) for r in rs] else "other order"
    print(f"{kind}: python={len(py)} rust={len(rs)} mismatches={bad} max_cost_rel_diff={worst:.1e} ({order})")
    return bad


def compare_effort(exe: Path, claude_dir: Path, since: str | None, long_note: bool = True) -> int:
    args = [str(exe), str(claude_dir)] + (["--since", since] if since else [])
    rs = json.loads(subprocess.run(args, capture_output=True, check=True).stdout.decode("utf-8"))
    py = [dataclasses.asdict(r) for r in effort.collect_effort_usage(long_form(claude_dir), since)]
    bad = compare("effort", py, rs)

    # Same files in the same order (the last copy of a message id wins).
    root = long_form(claude_dir) / "projects"
    py_files = [str(p.relative_to(root)) for p in root.glob("**/*.jsonl")]
    rs_files = json.loads(subprocess.run([str(exe), str(claude_dir), "--files"], capture_output=True, check=True).stdout)
    if py_files != rs_files:
        bad += 1
        print(f"  file order differs: python {len(py_files)} files, Rust {len(rs_files)}")
    else:
        print(f"  file order: {len(py_files)} files, identical")

    if os.name == "nt" and long_note:
        plain = [dataclasses.asdict(r) for r in effort.collect_effort_usage(claude_dir, since)]
        long_files = [f for f in py_files if len(str(Path(os.path.abspath(claude_dir)) / "projects" / f)) >= 260]
        if plain != py:
            lost = sum(r["total_tokens"] for r in py) - sum(r["total_tokens"] for r in plain)
            print(
                f"  note: with the plain path the Python agent skips {len(long_files)} files over 260 "
                f"characters: {len(plain)} records instead of {len(py)}, {lost} tokens fewer"
            )
    return bad


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("exe", nargs="?", default=str(HERE / "target" / "release" / EXE_NAME))
    ap.add_argument("--only", default="daily,sessions,blocks,effort")
    ap.add_argument("--claude-dir")
    ap.add_argument("--offline", action="store_true")
    ap.add_argument("--since")
    ap.add_argument("--snapshot", action="store_true")
    a = ap.parse_args()
    exe = Path(a.exe)
    kinds = [k.strip() for k in a.only.split(",") if k.strip()]
    claude_dir = Path(a.claude_dir).resolve() if a.claude_dir else Path.home() / ".claude"
    frozen = snapshot(claude_dir) if a.snapshot else None
    if frozen:
        claude_dir = frozen
    if a.claude_dir or frozen:
        os.environ["CLAUDE_CONFIG_DIR"] = str(claude_dir)
    env = dict(os.environ)
    if a.offline:
        env["CC_TELEMETRY_OFFLINE"] = "1"

    bad = 0
    py = python_records(kinds)
    rs = rust_records(exe, kinds, env)
    for k in kinds:
        if k in py:
            bad += compare(k, py[k], rs.get(k, []))
    if "effort" in kinds:
        bad += compare_effort(exe.parent / "examples" / EFFORT_NAME, claude_dir, a.since, not frozen)
    if frozen:
        shutil.rmtree(long_form(frozen), ignore_errors=True)
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
