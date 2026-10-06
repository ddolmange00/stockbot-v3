"""Regenerate ``short_surge_proxy_parity.json`` — the research predictions that
``stock_data::screen::inputs::short_surge_proxy`` must reproduce (`plan/DAT.md` DAT-27).

Run from the repository root with the project interpreter (needs the local research
data, which is outside git):

    PYTHONPATH=. .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_short_surge_proxy_parity.py

Every expected value comes from the research code itself, nothing is re-implemented here:

* features — ``scripts/research/short_balance_proxy_filter.py`` ``kis_features`` (5 KIS
  business days, divided by the lending balance 5 days back, ``min(new, short)``, the
  short share of volume);
* coefficients — ``data/research/short-balance-proxy-2026-10-06/result_filter.json``
  (the frozen model of ``docs/research/2026-10-06-short-balance-proxy/README.md`` §9-2);
* inputs — the pilot's KIS rows (``kis_proxy_rows.csv.gz``).

Each case holds one symbol's lending rows (with the short-sale row of the same date
merged in, ``null`` when KIS had none) up to the decision row, oldest first, and the
research prediction there (``null`` = the research could not compute it).
"""
from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
import pandas as pd

from scripts.research.short_balance_proxy_filter import FEATURES, kis_features

BASE = Path("data/research/short-balance-proxy-2026-10-06")
OUT = Path(__file__).with_name("short_surge_proxy_parity.json")
WINDOW_ROWS = 12  # rows handed to the kernel per case (≥ 6 needed)


def num(x: object) -> float | None:
    return None if x is None or (isinstance(x, float) and math.isnan(x)) else float(x)


def main() -> None:
    model = json.loads((BASE / "result_filter.json").read_text(encoding="utf-8"))
    coef = np.array([model["coef"]["intercept"], *(model["coef"][f] for f in FEATURES)])
    rows = pd.read_csv(BASE / "kis_proxy_rows.csv.gz", dtype={"symbol": str, "date": str})
    feats = kis_features(rows)
    feats["pred"] = np.column_stack([np.ones(len(feats)), feats[list(FEATURES)].to_numpy()]) @ coef
    loan = rows[rows["source"] == "loan"][["symbol", "date", "balance_qty", "new_qty", "redeem_qty"]]
    short = rows[rows["source"] == "short_sale"][["symbol", "date", "short_qty", "volume"]]
    merged = loan.merge(short, on=["symbol", "date"], how="left").sort_values(["symbol", "date"])

    rng = np.random.default_rng(20261006)
    finite = feats[np.isfinite(feats["pred"])]
    picks = [
        *finite[finite["pred"] >= 0.15].sample(8, random_state=1).itertuples(),
        *finite[finite["pred"] < 0.15].sample(8, random_state=2).itertuples(),
        *finite.nsmallest(2, "pred").itertuples(),
        *finite.nlargest(2, "pred").itertuples(),
    ]
    # Undecidable: a short-sale gap inside the window, and a symbol with no short rows at all.
    nan_rows = feats[~np.isfinite(feats["pred"]) & feats["f_loan_rel5"].notna()]
    picks += list(nan_rows.sample(4, random_state=3).itertuples())
    del rng

    cases = []
    for p in picks:
        hist = merged[(merged["symbol"] == p.symbol) & (merged["date"] <= p.date)].tail(WINDOW_ROWS)
        cases.append({
            "symbol": p.symbol,
            "decision": p.date,
            "days": [
                [r.date, num(r.balance_qty), num(r.new_qty), num(r.redeem_qty), num(r.short_qty), num(r.volume)]
                for r in hist.itertuples()
            ],
            "expected": num(p.pred),
        })
    OUT.write_text(json.dumps({
        "source": "docs/research/2026-10-06-short-balance-proxy §9-2 · scripts/research/short_balance_proxy_filter.py",
        "columns": ["date", "loan_balance", "loan_new", "loan_redeem", "short_qty", "volume"],
        "coefficients": model["coef"],
        "threshold": model["tuned_thresholds"]["surge"],
        "cases": cases,
    }, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"{len(cases)} cases → {OUT}")


if __name__ == "__main__":
    main()
