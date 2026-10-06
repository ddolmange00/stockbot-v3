"""공매도 잔고 대용 3차 — 얼린 필터 모형의 급증 태그를 새 종목으로 검증 (네트워크 없음).

기준은 ``docs/research/2026-10-06-short-balance-proxy/README.md`` §9 가 측정 전에 고정했다: §8 계수와 급증 임계
(``result_filter.json``)를 다시 적합하지 않고, 파일럿에 없던 종목에서만 실제 ``surge_risk`` 와의 일치를 잰다.
"""
from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd
from scripts.research.short_balance_proxy_compare import (
    _P,
    HOLDOUT_FROM,
    _prf,
    add_rel_change,
    load_ledger,
)
from scripts.research.short_balance_proxy_filter import FEATURES, kis_features


def surge_report(df: pd.DataFrame, thr: float) -> dict[str, Any]:
    both = df.dropna(subset=["rel_actual", "rel_filtered"])
    actual = both["rel_actual"] >= _P.surge_threshold
    out = _prf(actual, both["rel_filtered"] >= thr)
    out["cells"] = len(both)
    out["base_rate"] = float(actual.mean()) if len(both) else None
    out["lift"] = (out["precision"] / out["base_rate"]) if out["precision"] and out["base_rate"] else None
    return out


def passes(r: dict[str, Any]) -> bool:
    return bool(r["recall"] and r["precision"] and r["lift"]
                and r["recall"] >= 0.3 and r["precision"] >= 0.3 and r["lift"] >= 2.0)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--model", default="data/research/short-balance-proxy-2026-10-06/result_filter.json")
    parser.add_argument("--dir", default="data/research/short-balance-proxy-2026-10-06/full")
    args = parser.parse_args(argv)
    base = Path(args.dir)
    model = json.loads(Path(args.model).read_text(encoding="utf-8"))
    coef = np.array([model["coef"]["intercept"], *(model["coef"][f] for f in FEATURES)])
    thr = float(model["tuned_thresholds"]["surge"])

    cov = json.loads((base / "coverage.json").read_text(encoding="utf-8"))
    market = {c["symbol"]: c["market"] for c in cov["coverage"]}
    rows = pd.read_csv(base / "kis_proxy_rows.csv.gz", dtype={"symbol": str, "date": str})
    ledger = load_ledger(set(market))
    calendar = sorted(ledger["date"].unique())
    full = add_rel_change(ledger, ["actual"], calendar)
    df = full.merge(kis_features(rows), on=["symbol", "date"], how="left")
    X = np.column_stack([np.ones(len(df)), df[list(FEATURES)].to_numpy()])
    df["rel_filtered"] = X @ coef
    df["market"] = df["symbol"].map(market)
    prior = df["actual"] / (1.0 + df["rel_actual"])
    df["prior_q"] = pd.qcut(prior.where(df["rel_actual"].notna()), 5, labels=False, duplicates="drop") + 1

    hold = df[df["date"] >= HOLDOUT_FROM]
    tune = df[df["date"] < HOLDOUT_FROM]
    result: dict[str, Any] = {
        "symbols": len(market),
        "kis_errors": [c["symbol"] for c in cov["coverage"] if c["loan"]["error"] or c["short_sale"]["error"]],
        "frozen_threshold": thr,
        "holdout": surge_report(hold, thr),
        "tune_period": surge_report(tune, thr),
        "holdout_by_market": {m: surge_report(g, thr) for m, g in hold.groupby("market")},
        "holdout_precision_by_prior_quintile": {
            str(int(q)): surge_report(g, thr) for q, g in hold.groupby("prior_q")
        },
    }
    result["verdict"] = "보조 태그 채택 제안" if passes(result["holdout"]) else "기각"
    (base / "result_surge.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
