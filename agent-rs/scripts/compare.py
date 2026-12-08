"""Compare the Rust collector's records with the Python agent's, on this machine.

    python agent-rs/scripts/compare.py [path/to/cc-telemetry-rs]

Runs the Python agent's collectors (which call ccusage) and `cc-telemetry-rs
collect`, back to back, and reports every record that differs. Token counts
must match exactly; costs to 1e-9 relative (float summation order).
Exit code 0 when everything matches.
"""

from __future__ import annotations

import dataclasses
import json
import math
import subprocess
import sys
from collections import Counter
from pathlib import Path

from claude_telemetry import collector

HERE = Path(__file__).resolve().parent.parent
EXE = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "target" / "release" / "cc-telemetry-rs.exe"

KEYS = {
    "daily": ("date", "project", "model"),
    "sessions": ("session_id",),
    "blocks": ("block_start",),
}


def python_records() -> dict[str, list[dict]]:
    return {
        "daily": [dataclasses.asdict(r) for r in collector.collect_daily_usage()],
        "sessions": [dataclasses.asdict(r) for r in collector.collect_session_usage()],
        "blocks": [dataclasses.asdict(r) for r in collector.collect_blocks_usage()],
    }


def rust_records() -> dict[str, list[dict]]:
    out = subprocess.run([str(EXE), "collect"], capture_output=True, check=True)
    return json.loads(out.stdout.decode("utf-8"))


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
        v.sort(key=lambda r: (float(r["cost_usd"] or 0), r["total_tokens"]))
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
            a, b = float(p["cost_usd"] or 0), float(r.get("cost_usd") or 0)
            if a or b:
                worst = max(worst, abs(a - b) / max(abs(a), abs(b)))
    print(f"{kind}: python={len(py)} rust={len(rs)} mismatches={bad} max_cost_rel_diff={worst:.1e}")
    return bad


def main() -> int:
    py = python_records()
    rs = rust_records()
    return 1 if sum(compare(k, py[k], rs.get(k, [])) for k in KEYS) else 0


if __name__ == "__main__":
    raise SystemExit(main())
