"""Generate agent-rs/data/litellm-claude.json, the embedded Claude price rows.

    python agent-rs/scripts/gen_prices.py [path/to/model_prices_and_context_window.json]

Without an argument it downloads LiteLLM's price file at the commit ccusage
20.1.2 pins in its flake.lock (the snapshot ccusage embeds for offline use).
Kept: rows whose key starts with `claude-` or whose provider is `anthropic`,
with only the fields ccusage reads (`ccusage-pricing-snapshots/src/litellm_filter.rs`),
and only rows that have both an input and an output rate. The Rust agent
applies the same filter to a refreshed copy (src/pricing.rs).
"""

from __future__ import annotations

import json
import sys
import urllib.request
from pathlib import Path

LITELLM_REV = "6627d4f61848a467a11931acda439426273bffc4"
URL = (
    "https://raw.githubusercontent.com/BerriAI/litellm/"
    f"{LITELLM_REV}/model_prices_and_context_window.json"
)
OUT = Path(__file__).resolve().parent.parent / "data" / "litellm-claude.json"

FIELDS = (
    "input_cost_per_token",
    "output_cost_per_token",
    "cache_creation_input_token_cost",
    "cache_creation_input_token_cost_above_1hr",
    "cache_creation_input_token_cost_above_1hr_above_200k_tokens",
    "cache_read_input_token_cost",
    "input_cost_per_token_above_200k_tokens",
    "output_cost_per_token_above_200k_tokens",
    "cache_creation_input_token_cost_above_200k_tokens",
    "cache_read_input_token_cost_above_200k_tokens",
    "max_input_tokens",
    "litellm_provider",
)


def is_claude(key: str, row: dict) -> bool:
    return key.startswith("claude-") or row.get("litellm_provider") == "anthropic"


def filter_rows(raw: dict) -> dict:
    out = {}
    for key, row in raw.items():
        if not isinstance(row, dict) or not is_claude(key, row):
            continue
        kept = {f: row[f] for f in FIELDS if row.get(f) is not None}
        entry = row.get("provider_specific_entry")
        if isinstance(entry, dict):
            tiers = {t: entry[t] for t in ("fast", "flex") if entry.get(t) is not None}
            if tiers:
                kept["provider_specific_entry"] = tiers
        if "input_cost_per_token" in kept and "output_cost_per_token" in kept:
            out[key] = kept
    return dict(sorted(out.items()))


def main() -> int:
    if len(sys.argv) > 1:
        text = Path(sys.argv[1]).read_text(encoding="utf-8")  # a local copy of the pinned file
    else:
        with urllib.request.urlopen(URL, timeout=120) as r:
            text = r.read().decode("utf-8")
    rows = filter_rows(json.loads(text))
    body = ",\n".join(f"    {json.dumps(k)}: {json.dumps(v, separators=(',', ':'))}" for k, v in rows.items())
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(
        "{\n"
        f'  "source": {json.dumps(URL)},\n'
        '  "rows": {\n'
        f"{body}\n"
        "  }\n"
        "}\n",
        encoding="utf-8",
        newline="\n",
    )
    print(f"{len(rows)} rows -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
