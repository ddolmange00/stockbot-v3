"""투자자별 수급 특성 18개 — 사전등록 §11. 백필(`kr_flow_backfill.py`) part 들을 읽어 결정 세션 T 의 특성을 만든다.

    .venv/Scripts/python.exe scripts/research/mover_flow_features.py build   # flow_KR.parquet + features_KR_flow + pool_KR_flow

* 행 = (종목, 거래일 d). d ≤ T 만 쓴다(T 의 확정치는 T 장 마감 뒤 게시 → T+1 시가 진입 전에 안다).
* 분모 = 투자자별 매수 수량 합(개인 + 외국인 + 기관 계 + 기타법인 `*_shnu_vol`, 원 단위). `acml_vol` 은 기업행위 조정 값이라
  감자·분할 종목에서 순매수 수량(원 단위)과 단위가 어긋난다(2026-10-06 실측: 행의 3.7 % 에서 |순매수 ÷ acml_vol| > 1).
  매수 합은 매도 합과 거의 같다(중앙 1.000). 거래 없는 행(매수 합 0·결측, 상폐 뒤 0 행)은 버린다. 창은 거래가 있었던 세션 기준 행 수다.
* 같은 (종목, 날짜)가 두 작업자에서 겹치면 하나만 쓴다(같은 원천·같은 값).
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mover_features as mf

SRC = mf.REPO / "data" / "research" / "kr-flow-history"
OUT = mf.OUT
NET = {  # 특성 접두 → 원 필드(순매수 수량)
    "inst": "orgn_ntby_qty", "frgn": "frgn_ntby_qty", "pension": "fund_ntby_qty", "ivtr": "ivtr_ntby_qty",
    "pe": "pe_fund_ntby_vol", "scrt": "scrt_ntby_qty", "corp": "etc_corp_ntby_vol", "prsn": "prsn_ntby_qty",
}
BUY_TOTAL = ("prsn_shnu_vol", "frgn_shnu_vol", "orgn_shnu_vol", "etc_corp_shnu_vol")
WINDOWS = {"inst": (5, 20, 60), "frgn": (5, 20, 60), "pension": (20,), "ivtr": (20,), "pe": (20,), "scrt": (20,),
           "corp": (20,), "prsn": (5, 20)}
FLOW_FEATURES = ("inst_net5", "inst_net20", "inst_net60", "frgn_net5", "frgn_net20", "frgn_net60", "smart_net20",
                 "smart_net60", "pension_net20", "ivtr_net20", "pe_net20", "scrt_net20", "corp_net20", "prsn_net5",
                 "prsn_net20", "inst_streak", "frgn_streak", "inst_buy_days20")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def load() -> pd.DataFrame:
    cols = ["instrument", "stck_bsop_date", *BUY_TOTAL, *NET.values()]
    parts = sorted(SRC.glob("shard*-part*.parquet"))
    df = pd.concat([pd.read_parquet(f, columns=cols) for f in parts], ignore_index=True)
    df = df.drop_duplicates(["instrument", "stck_bsop_date"])
    df["vol_raw"] = df[list(BUY_TOTAL)].sum(axis=1, min_count=len(BUY_TOTAL))
    df = df[df["vol_raw"] > 0].drop(columns=list(BUY_TOTAL)).rename(columns={"stck_bsop_date": "T"})
    log(f"part {len(parts)} · 종목 {df['instrument'].nunique():,} · 행 {len(df):,}")
    return df.sort_values(["instrument", "T"]).reset_index(drop=True)


def streak(pos: pd.Series, groups: pd.Series) -> np.ndarray:
    """그룹(종목) 안에서 T 까지 연속 True 길이, 최대 20."""
    b = pos.to_numpy()
    out = np.zeros(len(b), dtype=np.float32)
    g = groups.to_numpy()
    run = 0
    for i in range(len(b)):
        if i and g[i] != g[i - 1]:
            run = 0
        run = run + 1 if b[i] else 0
        out[i] = min(run, 20)
    return out


def flow_features(df: pd.DataFrame) -> pd.DataFrame:
    g = df.groupby("instrument", sort=False)
    out = pd.DataFrame({"instrument": df["instrument"], "T": df["T"].astype(np.int64)})
    vol = {n: g["vol_raw"].transform(lambda s, n=n: s.rolling(n, min_periods=n).sum()) for n in (5, 20, 60)}
    sums: dict[tuple[str, int], pd.Series] = {}
    for key, field in NET.items():
        for n in WINDOWS[key] + ((60,) if key in ("inst", "frgn") else ()):
            if (key, n) not in sums:
                sums[(key, n)] = g[field].transform(lambda s, n=n: s.rolling(n, min_periods=n).sum())
    for key in NET:
        for n in WINDOWS[key]:
            out[f"{key}_net{n}"] = (sums[(key, n)] / vol[n]).astype(np.float32)
    for n in (20, 60):
        out[f"smart_net{n}"] = ((sums[("inst", n)] + sums[("frgn", n)]) / vol[n]).astype(np.float32)
    out["inst_streak"] = streak(df["orgn_ntby_qty"] > 0, df["instrument"])
    out["frgn_streak"] = streak(df["frgn_ntby_qty"] > 0, df["instrument"])
    out["inst_buy_days20"] = g["orgn_ntby_qty"].transform(
        lambda s: (s > 0).astype(float).rolling(20, min_periods=20).mean()).astype(np.float32)
    return out[["instrument", "T", *FLOW_FEATURES]]


def build() -> None:
    flow = flow_features(load())
    flow.to_parquet(OUT / "flow_KR.parquet", index=False, compression="zstd")
    log(f"flow_KR {len(flow):,} 행 → 결측 비율 {flow[list(FLOW_FEATURES)].isna().mean().round(3).to_dict()}")
    for src, dst in (("features_KR.parquet", "features_KR_flow.parquet"), ("pool_KR.parquet", "pool_KR_flow.parquet")):
        base = pd.read_parquet(OUT / src)
        merged = base.merge(flow, on=["instrument", "T"], how="left")
        merged.to_parquet(OUT / dst, index=False, compression="zstd")
        log(f"{dst}: {len(merged):,} 행 · 수급 있는 행 {merged['inst_net20'].notna().mean():.3f}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("build",))
    ap.parse_args()
    build()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
