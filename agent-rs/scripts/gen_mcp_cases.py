"""Run the Python MCP tools (FastMCP, same validation path) on fake data and
write the expected texts for the Rust parity test.

usage: python gen_cases.py <py-package-dir> <data.json> <cases.json>
"""
import asyncio
import datetime as _dt
import json
import re
import sys

pkg_dir, data_file, out_file = sys.argv[1:4]
sys.path.insert(0, pkg_dir)
import claude_telemetry.mcp_server as ms  # noqa: E402

DATA = json.load(open(data_file, encoding="utf-8"))
TODAY = _dt.date.fromisoformat(DATA["today"])


class FixedDate(_dt.date):
    @classmethod
    def today(cls):
        return cls(TODAY.year, TODAY.month, TODAY.day)


ms.date = FixedDate


class Result:
    def __init__(self, data):
        self.data = data


class Rpc:
    def __init__(self, ds, fn, params):
        self.ds, self.fn, self.params = ds, fn, params

    def execute(self):
        for e in self.ds["rpc"]:
            if e["fn"] == self.fn and ("args" not in e or e["args"] == self.params):
                return Result(json.loads(json.dumps(e["rows"])))
        return Result([])


class Query:
    def __init__(self, ds, table):
        self.ds, self.table, self.filters, self.n = ds, table, [], None

    def select(self, *_a):
        return self

    def eq(self, col, val):
        self.filters.append((col, val))
        return self

    def order(self, *_a, **_k):
        return self

    def limit(self, n):
        self.n = n
        return self

    def execute(self):
        rows = []
        for e in self.ds["tables"]:
            if e["table"] == self.table:
                rows = json.loads(json.dumps(e["rows"]))
                break
        rows = [r for r in rows if all(r.get(c) == v for c, v in self.filters)]
        if self.n is not None:
            rows = rows[: self.n]
        return Result(rows)


class Client:
    def __init__(self, ds):
        self.ds = ds

    def rpc(self, fn, params):
        return Rpc(self.ds, fn, params)

    def table(self, t):
        return Query(self.ds, t)


CASES = [
    ("main", "get_daily_usage", {}),
    ("main", "get_daily_usage", {"days": 3, "machine_id": "m1"}),
    ("main", "get_daily_usage", {"days": "3", "machine_id": "m1"}),
    ("main", "get_daily_usage", {"days": 3.0, "machine_id": "m1", "extra": 1}),
    ("main", "get_daily_usage", {"days": 3, "machine_id": ""}),
    ("main", "get_daily_usage", {"days": 2.5}),
    ("main", "get_daily_usage", {"days": "abc"}),
    ("main", "get_daily_usage", {"days": " 7 "}),
    ("main", "get_daily_usage", {"days": "null"}),
    ("main", "get_daily_usage", {"days": "[1]"}),
    ("main", "get_daily_usage", {"days": None}),
    ("main", "get_daily_usage", {"machine_id": 5}),
    ("main", "get_daily_usage", {"days": True}),
    ("main", "get_daily_usage", {"days": 10000000000}),
    ("main", "get_daily_usage", {"days": 2.5, "machine_id": ["x"]}),
    ("main", "get_weekly_usage", {}),
    ("main", "get_weekly_usage", {"weeks": 2}),
    ("main", "get_weekly_usage", {"weeks": -1}),
    ("main", "get_weekly_usage", {"weeks": 0}),
    ("main", "get_active_blocks", {}),
    ("main", "get_rate_limits", {}),
    ("main", "get_rate_limits", {"machine_id": "m2-dddd-eeee-ffff"}),
    ("main", "get_machines", {}),
    ("main", "get_projects", {}),
    ("main", "get_projects", {"limit": 2}),
    ("main", "get_projects", {"limit": -1}),
    ("main", "get_projects", {"days": 7, "limit": 0}),
    ("main", "get_plan_savings", {}),
    ("main", "get_plan_savings", {"days": 7}),
    ("main", "get_plan_savings", {"days": 0}),
    ("main", "compare_periods", {}),
    ("main", "compare_periods", {"period_a": "this_week", "period_b": "last_week"}),
    ("main", "compare_periods", {"period_a": "last_month", "period_b": "this_month"}),
    ("main", "compare_periods", {"period_a": "today", "period_b": "yesterday"}),
    ("main", "compare_periods", {"period_a": "bogus"}),
    ("main", "compare_periods", {"period_b": "nope"}),
    ("main", "compare_periods", {"period_a": 3}),
    ("main", "get_trends", {}),
    ("main", "get_trends", {"days": 7}),
    ("main", "detect_anomalies", {}),
    ("main", "detect_anomalies", {"threshold_std": 1}),
    ("main", "detect_anomalies", {"threshold_std": "0.5"}),
    ("main", "detect_anomalies", {"threshold_std": "x"}),
    ("main", "detect_anomalies", {"threshold_std": 2.75, "days": 30}),
    ("main", "compare_projects", {}),
    ("main", "compare_projects", {"project_a": "my-project"}),
    ("main", "compare_projects", {"project_a": "my-project", "project_b": "other-project"}),
    ("main", "compare_projects", {"project_a": "other-project", "project_b": "my-project", "days": 7}),
    ("main", "compare_projects", {"project_a": "x", "project_b": "other-project"}),
    ("main", "compare_projects", {"project_a": "my-project", "project_b": "y"}),
    ("main", "compare_projects", {"project_a": "x", "project_b": "y"}),
    ("main", "compare_projects", {"project_a": "tiny", "project_b": "a-very-long-project-name-that-exceeds-thirty"}),
    ("main", "get_cost_forecast", {}),
    ("main", "get_cost_forecast", {"days_ahead": 0}),
    ("main", "get_cost_forecast", {"days_ahead": 3}),
    ("main", "get_cost_forecast", {"days_ahead": -2}),
    ("main", "nope", {}),
    ("empty", "get_daily_usage", {}),
    ("empty", "get_weekly_usage", {}),
    ("empty", "get_active_blocks", {}),
    ("empty", "get_rate_limits", {}),
    ("empty", "get_machines", {}),
    ("empty", "get_projects", {}),
    ("empty", "get_plan_savings", {}),
    ("empty", "compare_periods", {}),
    ("empty", "get_trends", {}),
    ("empty", "detect_anomalies", {}),
    ("empty", "compare_projects", {"project_a": "a", "project_b": "b"}),
    ("empty", "get_cost_forecast", {}),
    ("edge", "get_daily_usage", {}),
    ("edge", "get_weekly_usage", {}),
    ("edge", "get_weekly_usage", {"weeks": 2}),
    ("edge", "get_active_blocks", {}),
    ("edge", "get_rate_limits", {}),
    ("edge", "get_machines", {}),
    ("edge", "get_projects", {}),
    ("edge", "get_plan_savings", {}),
    ("edge", "get_plan_savings", {"days": 45}),
    ("edge", "compare_periods", {}),
    ("edge", "get_trends", {}),
    ("edge", "detect_anomalies", {}),
    ("edge", "compare_projects", {"project_a": "projeto-ação", "project_b": "zero"}),
    ("edge", "compare_projects", {"project_a": "zero", "project_b": "zero"}),
    ("edge", "get_cost_forecast", {"days_ahead": 2}),
    ("spiky", "get_trends", {}),
    ("spiky", "detect_anomalies", {"threshold_std": 1.4}),
    ("spiky", "detect_anomalies", {"threshold_std": 0}),
    ("spiky", "get_cost_forecast", {"days_ahead": 8}),
    ("spiky", "get_machines", {}),
    ("spiky", "get_active_blocks", {}),
    ("spiky", "get_plan_savings", {}),
]

PYDANTIC_URL = re.compile(r"\n    For further information visit \S+")

out = []
for ds_name, tool, args in CASES:
    ms._get_client = lambda ds=DATA["datasets"][ds_name]: Client(ds)
    try:
        r = asyncio.run(ms.mcp.call_tool(tool, args))
        content = r[0] if isinstance(r, tuple) else r
        text, is_error = content[0].text, False
    except Exception as e:  # what the low-level server turns into isError
        text, is_error = str(e), True
    out.append({
        "data": ds_name,
        "tool": tool,
        "arguments": args,
        "isError": is_error,
        "text": PYDANTIC_URL.sub("", text),
    })

with open(out_file, "w", encoding="utf-8", newline="\n") as f:
    json.dump(out, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(len(out), "cases")
