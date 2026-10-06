"""공매도 잔고 대용 지표 vs 실제 잔고 비교 — 네트워크 없음.

판정 기준은 ``docs/research/2026-10-06-short-balance-proxy/README.md`` §3 이 데이터를 보기 전에 고정했다.
여기서는 그 기준을 그대로 계산한다: ``compute_short_signal``(5영업일 상대변화, ±0.30) 표지의
재현율·정밀도와 날짜별 rel_change Spearman 중앙값을 조정 구간/홀드아웃으로 나눠 낸다.

입력: 정답 원장(``data/state/krx_supply_short/short_balance``) + 수집기 출력(``kis_proxy_rows.csv.gz``,
``coverage.json``). 출력: ``result.json``(같은 폴더) + 표준출력 요약.
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import numpy as np
import pandas as pd

from stockbot.strategies.signals.flow_signals.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    compute_short_signal,
)

LEDGER_DIR = Path("data/state/krx_supply_short/short_balance")
HOLDOUT_FROM = "20260603"  # README §3 — 앞 9개월 조정 / 뒤 3개월 홀드아웃
ROLL_SHORT_DAYS = 20       # 후보 B: 최근 20영업일 공매도 체결량 합
MIN_XSECTION = 20          # 날짜별 Spearman 을 낼 최소 종목 수
_P = ShortInterestParams()


def load_ledger(symbols: set[str]) -> pd.DataFrame:
    recs: list[tuple[str, str, float, float]] = []
    for path in sorted(LEDGER_DIR.glob("KR_short_balance_*.json")):
        bars = json.loads(path.read_text(encoding="utf-8"))["bars"]
        for symbol in symbols & bars.keys():
            for row in bars[symbol]:
                recs.append((symbol, row["date"], float(row["short_ratio_pct"]), float(row["listed_shares"])))
    return pd.DataFrame(recs, columns=["symbol", "date", "actual", "listed"]).drop_duplicates(["symbol", "date"])


def build_panel(ledger: pd.DataFrame, rows: pd.DataFrame) -> pd.DataFrame:
    """정답 원장 날짜 위에 대용 A(대차잔고 비중)·B(20일 공매도 체결 합 비중)를 올린다."""
    rows = rows.assign(date=rows["date"].astype(str), symbol=rows["symbol"].astype(str).str.zfill(6))
    loan = rows[rows["source"] == "loan"][["symbol", "date", "balance_qty"]]
    short = rows[rows["source"] == "short_sale"][["symbol", "date", "short_qty"]].sort_values(["symbol", "date"])
    # B 는 KIS 영업일 전체 위에서 굴린 뒤 원장 날짜로 뽑는다(원장 결측일이 창을 줄이지 않게).
    short["short_roll"] = short.groupby("symbol")["short_qty"].transform(
        lambda s: s.rolling(ROLL_SHORT_DAYS, min_periods=ROLL_SHORT_DAYS).sum()
    )
    panel = ledger.merge(loan, on=["symbol", "date"], how="left").merge(
        short[["symbol", "date", "short_roll"]], on=["symbol", "date"], how="left"
    )
    panel["proxy_loan"] = panel["balance_qty"] / panel["listed"] * 100.0
    panel["proxy_short20"] = panel["short_roll"] / panel["listed"] * 100.0
    return panel.sort_values(["symbol", "date"]).reset_index(drop=True)


def add_rel_change(panel: pd.DataFrame, cols: Sequence[str], calendar: list[str]) -> pd.DataFrame:
    """원장 달력 위치 기준 5칸 전 대비 상대변화. ``compute_short_signal`` 과 같은 정의(prior<=0 → NaN)."""
    idx = pd.MultiIndex.from_product([sorted(panel["symbol"].unique()), calendar], names=["symbol", "date"])
    full = panel.set_index(["symbol", "date"]).reindex(idx)
    for col in cols:
        cur = full[col]
        prior = full.groupby(level="symbol")[col].shift(_P.lookback_days)
        rel = (cur - prior) / prior
        rel[~(prior > 0) | ~np.isfinite(cur) | ~np.isfinite(prior)] = np.nan
        full[f"rel_{col}"] = rel
    return full.reset_index()


def check_against_compute(full: pd.DataFrame, calendar: list[str], n: int = 300, seed: int = 7) -> int:
    """벡터 계산이 정본 함수와 같은지 무작위 칸으로 대조한다. 불일치 수를 돌려준다."""
    by = full.set_index(["symbol", "date"])
    cand = full.dropna(subset=["rel_actual"])
    mismatches = 0
    for _, r in cand.sample(min(n, len(cand)), random_state=seed).iterrows():
        i = calendar.index(r["date"])
        days = [ShortBalanceDay(date=d, short_ratio_pct=float(by.loc[(r["symbol"], d), "actual"]))
                for d in calendar[i - _P.lookback_days : i + 1]]
        sig = compute_short_signal(days, _P)
        if sig.rel_change is None or not math.isclose(sig.rel_change, r["rel_actual"], rel_tol=1e-9, abs_tol=1e-12):
            mismatches += 1
    return mismatches


def _prf(actual: pd.Series, proxy: pd.Series) -> dict[str, Any]:
    tp = int((actual & proxy).sum())
    fp = int((~actual & proxy).sum())
    fn = int((actual & ~proxy).sum())
    return {
        "actual_events": tp + fn, "proxy_events": tp + fp, "tp": tp,
        "recall": tp / (tp + fn) if tp + fn else None,
        "precision": tp / (tp + fp) if tp + fp else None,
    }


def _spearman(a: pd.Series, b: pd.Series) -> float | None:
    ok = a.notna() & b.notna()
    if ok.sum() < MIN_XSECTION:
        return None
    ra, rb = a[ok].rank(), b[ok].rank()
    if ra.std() == 0 or rb.std() == 0:
        return None
    return float(np.corrcoef(ra, rb)[0, 1])


def score(df: pd.DataFrame, col: str, surge_t: float, cover_t: float) -> dict[str, Any]:
    both = df.dropna(subset=["rel_actual", f"rel_{col}"])
    a, p = both["rel_actual"], both[f"rel_{col}"]
    per_date = [s for _, g in both.groupby("date") if (s := _spearman(g["rel_actual"], g[f"rel_{col}"])) is not None]
    return {
        "cells": len(both),
        "surge": _prf(a >= _P.surge_threshold, p >= surge_t),
        "cover": _prf(-a >= _P.cover_drop_threshold, -p >= cover_t),
        "spearman_median": float(np.median(per_date)) if per_date else None,
        "spearman_dates": len(per_date),
    }


def _f1(prf: dict[str, Any]) -> float:
    r, p = prf["recall"] or 0.0, prf["precision"] or 0.0
    return 2 * r * p / (r + p) if r + p else 0.0


def tune(df: pd.DataFrame, col: str) -> tuple[float, float]:
    """조정 구간에서만 대용 임계를 F1 최대로 고른다(README §3)."""
    grid = [round(x, 2) for x in np.arange(0.05, 1.51, 0.05)]
    both = df.dropna(subset=["rel_actual", f"rel_{col}"])
    a, p = both["rel_actual"], both[f"rel_{col}"]
    surge = max(grid, key=lambda t: _f1(_prf(a >= _P.surge_threshold, p >= t)))
    cover = max([t for t in grid if t < 1.0], key=lambda t: _f1(_prf(-a >= _P.cover_drop_threshold, -p >= t)))
    return surge, cover


def lag_check(full: pd.DataFrame, col: str) -> dict[str, float | None]:
    """일간 변화 상관(종목별 Spearman 중앙값)을 시차 -2..+2 로. +k = 대용을 k칸 늦춰 맞춤."""
    out: dict[str, float | None] = {}
    g = full.sort_values(["symbol", "date"]).groupby("symbol")
    da = g["actual"].diff()
    dp = g[col].diff()
    for k in range(-2, 3):
        shifted = dp.groupby(full["symbol"]).shift(k)
        vals = [s for sym, idx in full.groupby("symbol").groups.items()
                if (s := _spearman(da.loc[idx], shifted.loc[idx])) is not None]
        out[str(k)] = float(np.median(vals)) if vals else None
    return out


def verdict(h: dict[str, Any]) -> str:
    vals = [h["surge"]["recall"], h["surge"]["precision"], h["cover"]["recall"], h["cover"]["precision"],
            h["spearman_median"]]
    if any(v is None for v in vals):
        return "판정 불가(표본 부족)"
    if all(v >= 0.5 for v in vals):
        return "채택 제안"
    if all(v >= 0.3 for v in vals):
        return "보조 신호로만"
    return "기각"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", default="data/research/short-balance-proxy-2026-10-06")
    args = parser.parse_args(argv)
    base = Path(args.dir)

    cov = json.loads((base / "coverage.json").read_text(encoding="utf-8"))
    rows = pd.read_csv(base / "kis_proxy_rows.csv.gz", dtype={"symbol": str, "date": str})
    symbols = {c["symbol"] for c in cov["coverage"]}
    ledger = load_ledger(symbols)
    calendar = sorted(ledger["date"].unique())
    panel = build_panel(ledger, rows)
    cols = ["actual", "proxy_loan", "proxy_short20"]
    full = add_rel_change(panel, cols, calendar)
    mism = check_against_compute(full, calendar)

    first = {src: sorted(c[src]["first"] for c in cov["coverage"] if c[src]["first"]) for src in ("loan", "short_sale")}
    result: dict[str, Any] = {
        "symbols": len(symbols),
        "ledger_days": len(calendar), "ledger_range": [calendar[0], calendar[-1]],
        "kis_first_date_median": {k: (v[len(v) // 2] if v else None) for k, v in first.items()},
        "kis_errors": [c["symbol"] for c in cov["coverage"] if c["loan"]["error"] or c["short_sale"]["error"]],
        "compute_short_signal_mismatches": mism,
        "candidates": {},
    }
    tune_df = full[full["date"] < HOLDOUT_FROM]
    hold_df = full[full["date"] >= HOLDOUT_FROM]
    for col in ("proxy_loan", "proxy_short20"):
        s_t, c_t = tune(tune_df, col)
        hold_raw = score(hold_df, col, _P.surge_threshold, _P.cover_drop_threshold)
        hold_tuned = score(hold_df, col, s_t, c_t)
        result["candidates"][col] = {
            "lag_daily_change_spearman": lag_check(full, col),
            "tune_raw_0.30": score(tune_df, col, _P.surge_threshold, _P.cover_drop_threshold),
            "tuned_thresholds": {"surge": s_t, "cover": c_t},
            "holdout_raw_0.30": hold_raw,
            "holdout_tuned": hold_tuned,
            "verdict_raw": verdict(hold_raw),
            "verdict_tuned": verdict(hold_tuned),
        }
    (base / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
