"""공매도 잔고 대용 2차 — 대차 흐름 + 공매도 체결로 공매도 몫을 걸러 실제 rel_change 를 예측 (네트워크 없음).

기준은 ``docs/research/2026-10-06-short-balance-proxy/README.md`` §8 이 측정 전에 고정했다. 데이터는 1차 수집물
(``kis_proxy_rows.csv.gz``)을 그대로 쓰고, 판정·점수 함수는 1차 비교 스크립트의 것을 재사용한다.
"""
from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Sequence
from pathlib import Path

import numpy as np
import pandas as pd
from scripts.research.short_balance_proxy_compare import (
    _P,
    HOLDOUT_FROM,
    add_rel_change,
    load_ledger,
    score,
    tune,
    verdict,
)

FEATURES = ("f_loan_rel5", "f_short5", "f_new5", "f_redeem5", "f_shortnew5", "f_short_share5")
WIN = _P.lookback_days


def kis_features(rows: pd.DataFrame) -> pd.DataFrame:
    """KIS 영업일 위에서 5일 창 특성을 만든다(원장 결측일이 창을 줄이지 않게)."""
    loan = rows[rows["source"] == "loan"][["symbol", "date", "balance_qty", "new_qty", "redeem_qty"]]
    short = rows[rows["source"] == "short_sale"][["symbol", "date", "short_qty", "volume"]]
    k = loan.merge(short, on=["symbol", "date"], how="left").sort_values(["symbol", "date"])
    k["shortnew"] = np.minimum(k["new_qty"], k["short_qty"])
    g = k.groupby("symbol")

    def roll(col: str) -> pd.Series:
        return g[col].transform(lambda s: s.rolling(WIN, min_periods=WIN).sum())

    prior = g["balance_qty"].shift(WIN)
    ok = prior > 0
    k["f_loan_rel5"] = ((k["balance_qty"] - prior) / prior).where(ok)
    for name, col in (("f_short5", "short_qty"), ("f_new5", "new_qty"), ("f_redeem5", "redeem_qty"),
                      ("f_shortnew5", "shortnew")):
        k[name] = (roll(col) / prior).where(ok)
    vol5 = roll("volume")
    k["f_short_share5"] = (roll("short_qty") / vol5).where(vol5 > 0)
    return k[["symbol", "date", *FEATURES]]


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", default="data/research/short-balance-proxy-2026-10-06")
    args = parser.parse_args(argv)
    base = Path(args.dir)

    cov = json.loads((base / "coverage.json").read_text(encoding="utf-8"))
    rows = pd.read_csv(base / "kis_proxy_rows.csv.gz", dtype={"symbol": str, "date": str})
    ledger = load_ledger({c["symbol"] for c in cov["coverage"]})
    calendar = sorted(ledger["date"].unique())
    full = add_rel_change(ledger, ["actual"], calendar)
    df = full.merge(kis_features(rows), on=["symbol", "date"], how="left")
    usable = df.dropna(subset=["rel_actual", *FEATURES])
    usable = usable[np.isfinite(usable[list(FEATURES)]).all(axis=1)]

    fit = usable[usable["date"] < HOLDOUT_FROM]
    X = np.column_stack([np.ones(len(fit)), fit[list(FEATURES)].to_numpy()])
    y = fit["rel_actual"].clip(-1.0, 3.0).to_numpy()
    coef, *_ = np.linalg.lstsq(X, y, rcond=None)
    r2_fit = 1 - ((y - X @ coef) ** 2).sum() / ((y - y.mean()) ** 2).sum()

    Xa = np.column_stack([np.ones(len(df)), df[list(FEATURES)].to_numpy()])
    df["rel_filtered"] = Xa @ coef  # 특성 결측 칸은 NaN 이 그대로 남는다
    tune_df = df[df["date"] < HOLDOUT_FROM]
    hold_df = df[df["date"] >= HOLDOUT_FROM]
    s_t, c_t = tune(tune_df, "filtered")
    hold_raw = score(hold_df, "filtered", _P.surge_threshold, _P.cover_drop_threshold)
    hold_tuned = score(hold_df, "filtered", s_t, c_t)
    hy = hold_df.dropna(subset=["rel_actual", "rel_filtered"])
    yh = hy["rel_actual"].clip(-1.0, 3.0)
    r2_hold = 1 - ((yh - hy["rel_filtered"]) ** 2).sum() / ((yh - yh.mean()) ** 2).sum()

    result = {
        "cells_fit": len(fit),
        "coef": dict(zip(["intercept", *FEATURES], map(float, coef), strict=True)),
        "r2_fit": float(r2_fit), "r2_holdout": float(r2_hold),
        "tuned_thresholds": {"surge": s_t, "cover": c_t},
        "tune_raw_0.30": score(tune_df, "filtered", _P.surge_threshold, _P.cover_drop_threshold),
        "holdout_raw_0.30": hold_raw, "holdout_tuned": hold_tuned,
        "verdict_raw": verdict(hold_raw), "verdict_tuned": verdict(hold_tuned),
    }
    (base / "result_filter.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
