"""Regenerate ``order_book_parity.json`` — the order-book imbalance (OBI) verdicts that
``stock_data::order_book`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_order_book_parity.py

Every value comes from calling the real Python function
``stockbot/strategies/signals/flow_signals/order_book_imbalance.py`` ``compute_obi`` (and the
``ObiParams`` validation); nothing is re-implemented here. Floats are recorded as ``repr`` text
so the Rust side compares bit for bit. The books are integer share counts (what KIS publishes
in ``bidp_rsqn{i}``/``askp_rsqn{i}`` and ``H0STASP0``), plus the malformed sizes the Python
refuses. Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.strategies.signals.flow_signals.order_book_imbalance import (  # noqa: E402
    ObiParams,
    OrderBookSnapshot,
    compute_obi,
)

OUT = HERE / "order_book_parity.json"

BOOKS = [
    ([100, 90, 80, 70, 60], [10, 9, 8, 7, 6]),
    ([10, 9, 8, 7, 6], [100, 90, 80, 70, 60]),
    ([100] * 5, [100] * 5),
    ([1, 2, 3, 4, 5, 9999], [5, 4, 3, 2, 1, 9999]),
    ([10, 0, 0], [0, 0, 0]),
    ([0] * 10, [0] * 10),
    ([1, 2, 3, 4], [1, 2, 3, 4, 5]),
    ([65, 0, 0, 0, 35], [0, 0, 0, 0, 35]),
    ([13, 0, 0, 0, 0], [7, 0, 0, 0, 0]),
    ([1300, 0, 0, 0, 0], [700, 0, 0, 0, 0]),
    ([1, 1, 1, 1, 1], [3, 3, 3, 3, 3]),
    ([123456789, 2, 3, 4, 5, 6, 7, 8, 9, 10], [987654, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
    ([5, -1, 5, 5, 5], [5, 5, 5, 5, 5]),
    ([5, math.nan, 5, 5, 5], [5, 5, 5, 5, 5]),
    ([5, 5, 5, 5, math.inf], [5, 5, 5, 5, 5]),
    ([5, 5, 5, 5, 5], [5, 5, 5, 5, 5.5]),
    ([3, 4, 1, 1, 1, 5, 9, 2, 6, 5], [3, 5, 8, 9, 7, 9, 3, 2, 3, 8]),
    ([], []),
]
PARAMS = [(5, 0.3), (1, 0.3), (3, 0.3), (10, 0.3), (5, 0.4), (5, 0.29999999999999999), (5, 0.9)]


def r(value):
    if isinstance(value, float) and not math.isfinite(value):
        return {"$float": repr(value)}
    return value


def main() -> int:
    cases = []
    for bids, asks in BOOKS:
        for levels, thr in PARAMS:
            sig = compute_obi(OrderBookSnapshot(bid_sizes=bids, ask_sizes=asks),
                              ObiParams(levels=levels, obi_threshold=thr))
            cases.append({
                "bids": [r(v) for v in bids], "asks": [r(v) for v in asks],
                "levels": levels, "threshold": repr(thr),
                "signal": None if sig is None else {
                    "obi": repr(sig.obi), "bid_depth": repr(sig.bid_depth),
                    "ask_depth": repr(sig.ask_depth), "levels_used": sig.levels_used,
                    "is_bid_heavy": sig.is_bid_heavy, "is_ask_heavy": sig.is_ask_heavy,
                },
            })
    errors = []
    for name, kwargs in (("levels_zero", dict(levels=0)), ("levels_eleven", dict(levels=11)),
                         ("threshold_zero", dict(obi_threshold=0.0)),
                         ("threshold_one", dict(obi_threshold=1.0)),
                         ("threshold_nan", dict(obi_threshold=math.nan))):
        try:
            ObiParams(**kwargs)
        except ValueError as exc:
            errors.append({"name": name, "error": str(exc)})
        else:
            raise SystemExit(f"{name} did not fail")
    defaults = ObiParams()
    doc = {
        "source": "stockbot/strategies/signals/flow_signals/order_book_imbalance.py compute_obi "
                  "— real calls, CPython " + sys.version.split()[0],
        "defaults": {"levels": defaults.levels, "threshold": repr(defaults.obi_threshold)},
        "cases": cases,
        "param_errors": errors,
    }
    OUT.write_text(json.dumps(doc, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(cases)} cases)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
