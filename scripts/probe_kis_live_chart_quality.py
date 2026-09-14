#!/usr/bin/env python3
"""KIS 무료 실시간 차트 스냅샷 품질 측정(read-only, 외부 호출·주문 0)."""
from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime
from itertools import pairwise
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.shared.paths import live_chart_bars_path  # noqa: E402


def measure_series(series: dict[str, Any]) -> dict[str, Any]:
    bars = [row for row in series.get("bars", []) if isinstance(row, dict)]
    parsed: list[datetime] = []
    for row in bars:
        try:
            parsed.append(datetime.fromisoformat(str(row.get("time"))))
        except ValueError:
            continue
    duplicate = len(parsed) - len(set(parsed))
    unique = sorted(set(parsed))
    missing = sum(max(0, int((right - left).total_seconds() // 60) - 1)
                  for left, right in pairwise(unique))
    return {
        "market": series.get("market"), "symbol": series.get("symbol"), "bars": len(bars),
        "duplicate_bars": duplicate, "missing_minutes": missing,
        "partial_bars": sum(1 for row in bars if row.get("complete") is False),
        "freshness": series.get("freshness"), "age_sec": float(series.get("age_sec") or 0),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--state-dir", default=None)
    parser.add_argument("--market")
    parser.add_argument("--symbol")
    args = parser.parse_args()
    path = live_chart_bars_path(args.state_dir)
    if not path.exists():
        print(json.dumps({"available": False, "error": "LIVE_STATE_MISSING"}))
        return 2
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        print(json.dumps({"available": False, "error": "LIVE_STATE_UNREADABLE"}))
        return 2
    rows = [row for row in payload.get("series", []) if isinstance(row, dict)]
    if args.market:
        rows = [row for row in rows if row.get("market") == args.market.upper()]
    if args.symbol:
        rows = [row for row in rows if row.get("symbol") == args.symbol.upper()]
    print(json.dumps({"available": bool(rows), "series": [measure_series(row) for row in rows]},
                     ensure_ascii=False, indent=2))
    return 0 if rows else 1


if __name__ == "__main__":
    raise SystemExit(main())
