"""Compare the Supabase requests of the Python agent and the Rust one.

Both agents run `sync` against a local fake PostgREST that records every
request, with the same throw-away config (temporary home, fake key), reading
this machine's real Claude Code logs. Nothing reaches the real Supabase.

    python agent-rs/scripts/sync_parity.py [--rust PATH] [--python PYTHON] [--keep]

Prints the requests that differ (method, table, query, body) after removing
the values that change from run to run (timestamps, durations, versions).
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qsl, urlsplit

HERE = Path(__file__).resolve().parent
CRATE = HERE.parent

VOLATILE = {"last_sync_at", "duration_ms", "agent_version", "checked_at", "os"}


class Recorder(BaseHTTPRequestHandler):
    log: list[dict] = []

    def _handle(self) -> None:
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n) if n else b""
        u = urlsplit(self.path)
        body = json.loads(raw) if raw else None
        Recorder.log.append({
            "method": self.command,
            "path": u.path,
            "query": sorted(parse_qsl(u.query, keep_blank_values=True)),
            "body": body,
        })
        out = b"[]"
        self.send_response(201 if self.command == "POST" else 200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    do_GET = do_POST = do_PATCH = do_DELETE = _handle

    def log_message(self, *args: object) -> None:
        pass


def scrub(v: object) -> object:
    if isinstance(v, dict):
        return {k: ("<v>" if k in VOLATILE else scrub(x)) for k, x in v.items()}
    if isinstance(v, list):
        return [scrub(x) for x in v]
    return v


LIVE_SINCE = None  # ISO time: rows touched after it are still changing


def live(row: object) -> bool:
    """Rows of the session that is writing logs while the test runs."""
    if not (isinstance(row, dict) and LIVE_SINCE):
        return False
    if row.get("is_active") is True or row.get("block_end", "") > LIVE_SINCE:
        return True
    if row.get("last_activity_at", "") > LIVE_SINCE:
        return True
    return row.get("date", "") >= LIVE_SINCE[:10] and "model" in row and "effort" not in row


def normalize(req: dict) -> dict:
    body = scrub(req["body"])
    if isinstance(body, list):  # row order is not part of the contract
        n = len(body)
        body = sorted((r for r in body if not live(r)), key=lambda r: json.dumps(r, sort_keys=True))
        if len(body) != n:
            body.append({"<live rows skipped>": True})
    # Python's client asks for the rows back; both use merge-duplicates.
    # Python's client writes booleans as "True"; PostgreSQL reads both.
    query = [(k, v.replace("eq.True", "eq.true")) for k, v in req["query"] if k != "columns"]
    return {"method": req["method"], "path": req["path"], "query": query, "body": body}


def run(label: str, cmd: list[str], env: dict[str, str]) -> list[dict]:
    Recorder.log = []
    r = subprocess.run(cmd, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        print(f"{label} exited {r.returncode}:\n{r.stdout[-2000:]}\n{r.stderr[-2000:]}")
    return [normalize(x) for x in Recorder.log]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--rust", default=str(CRATE / "target" / "release" / ("cc-telemetry.exe" if os.name == "nt" else "cc-telemetry")))
    ap.add_argument("--python", default=sys.executable)
    ap.add_argument("--python-src", default=str(CRATE.parent / "agent"), help="folder holding the claude_telemetry package to compare with")
    ap.add_argument("--keep", action="store_true", help="keep the temp home and print its path")
    ap.add_argument("--include-live", action="store_true", help="also compare rows that are still changing")
    ap.add_argument("--plan-usage", action="store_true", help="also read the plan limits (Anthropic, read-only)")
    a = ap.parse_args()

    global LIVE_SINCE
    if not a.include_live:
        from datetime import datetime, timedelta, timezone
        LIVE_SINCE = (datetime.now(timezone.utc) - timedelta(hours=1)).strftime("%Y-%m-%dT%H:%M:%S")
    server = ThreadingHTTPServer(("127.0.0.1", 0), Recorder)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}"

    real_claude = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    home = Path(tempfile.mkdtemp(prefix="cc-parity-"))
    cfg = {
        "machine_id": "00000000-0000-4000-8000-000000000001",
        "machine_name": "parity-test",
        "supabase_url": url,
        "supabase_service_key": "fake.fake.fake",
        "api_key": "ct_fake",
        "claude_data_dir": str(real_claude),
        "sync_interval_minutes": 15,
        "last_sync": {},
        "features": {"plan_usage": a.plan_usage, "price_refresh": False},
    }

    def fresh_env() -> dict[str, str]:
        d = home / ".claude-telemetry"
        shutil.rmtree(d, ignore_errors=True)
        d.mkdir(parents=True)
        (d / "config.json").write_text(json.dumps(cfg, indent=2))
        env = dict(os.environ)
        env.update(USERPROFILE=str(home), HOME=str(home), CLAUDE_CONFIG_DIR=str(real_claude), CC_TELEMETRY_OFFLINE="1")
        return env

    results = {}
    for label, cmd in (
        ("python", [a.python, "-m", "claude_telemetry.cli", "sync"]),
        ("rust", [a.rust, "sync"]),
    ):
        env = fresh_env()
        if label == "python":  # this repo's agent, not an installed copy
            env["PYTHONPATH"] = a.python_src
        results[label] = run(label, cmd, env)
        print(f"{label}: {len(results[label])} requests")

    server.shutdown()
    if not a.keep:
        shutil.rmtree(home, ignore_errors=True)
    else:
        print("temp home:", home)

    py, rs = results["python"], results["rust"]

    def keyed(reqs: list[dict]) -> dict[tuple, dict]:
        """Pair requests by (method, path, sync_log source, n-th time), so one
        missing source does not shift every later request."""
        seen: dict[tuple, int] = {}
        out = {}
        for x in reqs:
            b = x["body"]
            src = b.get("source", "") if isinstance(b, dict) else ""
            k = (x["method"], x["path"], src)
            seen[k] = seen.get(k, 0) + 1
            out[k + (seen[k],)] = x
        return out

    kp, kr = keyed(py), keyed(rs)
    keys = list(dict.fromkeys(list(kp) + list(kr)))
    bad = 0
    for key in keys:
        p, r = kp.get(key), kr.get(key)
        if p == r:
            continue
        bad += 1
        if bad > 12:
            continue

        def head(x: dict | None) -> str:
            if x is None:
                return "(none)"
            b = x["body"]
            n = len(b) if isinstance(b, list) else 1
            return f'{x["method"]} {x["path"]} {x["query"]} rows={n}'

        print(f"\n{key} differs\n  python: {head(p)}\n  rust:   {head(r)}")
        if p and r and isinstance(p["body"], list) and isinstance(r["body"], list):
            ps = {json.dumps(x, sort_keys=True) for x in p["body"]}
            rs_ = {json.dumps(x, sort_keys=True) for x in r["body"]}
            for x in sorted(ps - rs_)[:3]:
                print("   only python:", x[:400])
            for x in sorted(rs_ - ps)[:3]:
                print("   only rust:  ", x[:400])
        elif p and r:
            print("   python:", json.dumps(p, sort_keys=True)[:400])
            print("   rust:  ", json.dumps(r, sort_keys=True)[:400])
    print(f"\n{bad} of {len(keys)} requests differ")
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
