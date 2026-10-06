"""MEA-17 기준선 — 지금 발견 장치가 급등 사건을 결정 시점에 얼마나 잡았나(재현율)와 잡았을 때 얼마나 맞았나(정밀도).

입력(둘 다 git 밖, `data/research/mover-labels-2026-10-06/`):
* labels_<M>.parquet — `mover_labels.py build` (라벨 정의 = `plan/MEA.md` MEA-17)
* scan_<M>.parquet / scan_<M>.members.parquet — 배포된 `stock-analysis scan-setups`(rule `scan-setups.2026-10-04.2`)를
  최근 약 3년 세션마다 돌린 결과. members = 그 세션에 판정한 유동 종목 전부(하한 10억) + `baseline` = 러너가 지금
  받는 두 검색식(`Momentum52wFacts::is_breakout` or `RectangleFacts::is_rectangle_breakout`).

모집단 = members(종목-세션). 그룹마다 재현율 = 그룹 안 사건 ÷ 전체 사건, 정밀도 = 그룹 안 사건 ÷ 그룹 크기,
배수 = 정밀도 ÷ 기저율. 조정·선택이 없는 기준선이라 홀드아웃을 나누지 않는다.

    .venv/Scripts/python.exe scripts/research/mover_recall.py --market KR
"""

from __future__ import annotations

import argparse
from pathlib import Path

import numpy as np
import pandas as pd

BASE = Path(__file__).resolve().parents[2] / "data" / "research" / "mover-labels-2026-10-06"
LABELS = {"KR": ["UL_D0", "UL_W1", "UP30_W1", "UP50_W1", "UP100_M1", "UP200_Q1"],
          "US": ["UP20_D0", "UP30_W1", "UP50_W1", "UP100_M1", "UP200_Q1"]}  # fmt: skip


def ymd(days: pd.Series) -> pd.Series:
    return (pd.Timestamp("1970-01-01") + pd.to_timedelta(days, unit="D")).dt.strftime("%Y%m%d").astype(int)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--market", choices=("KR", "US"), required=True)
    m = ap.parse_args().market
    labels = LABELS[m]
    mem = pd.read_parquet(BASE / f"scan_{m}.members.parquet", columns=["as_of", "instrument", "baseline"])
    mem["T"] = ymd(mem["as_of"])
    scan = pd.read_parquet(BASE / f"scan_{m}.parquet", columns=["as_of", "instrument", "setup", "bucket"])
    scan["T"] = ymd(scan["as_of"])
    lab = pd.read_parquet(BASE / f"labels_{m}.parquet", columns=["instrument", "T", *labels])
    df = mem.merge(lab, on=["instrument", "T"], how="left")
    key = ["instrument", "T"]
    groups: dict[str, pd.Series] = {"러너 현행 2검색식(baseline)": df["baseline"].astype(bool)}
    for bucket in ("READY", None):
        hits = scan if bucket is None else scan[scan["bucket"] == bucket]
        name = "확장 셋업 아무거나" + ("(READY)" if bucket else "(READY+WATCH)")
        groups[name] = df.set_index(key).index.isin(hits.set_index(key).index)
    for setup, hits in scan.groupby("setup"):
        groups[setup] = df.set_index(key).index.isin(hits.set_index(key).index)

    sessions = df["T"].nunique()
    print(f"{m}: 판정 세션 {sessions} ({df['T'].min()}~{df['T'].max()}), 종목-세션 {len(df):,}")
    rows = []
    for label in labels:
        y = df[label]
        known = y.notna()
        yk = y[known].astype(bool)
        events = int(yk.sum())
        base = events / known.sum()
        for g, mask in groups.items():
            mk = pd.Series(mask, index=df.index)[known]
            n = int(mk.sum())
            tp = int((mk & yk).sum())
            rows.append({
                "label": label, "group": g, "events": events, "base_rate": base, "group_n": n,
                "recall": tp / events if events else np.nan,
                "precision": tp / n if n else np.nan,
                "lift": (tp / n) / base if n and base else np.nan,
            })  # fmt: skip
    res = pd.DataFrame(rows)
    res.to_csv(BASE / f"recall_{m}.csv", index=False)
    pd.set_option("display.width", 200)
    for label in labels:
        t = res[res["label"] == label].sort_values("recall", ascending=False)
        head = t.iloc[0]
        print(f"\n## {label} — 사건 {head.events:,} · 기저율 {head.base_rate:.4%}")
        print(t[["group", "group_n", "recall", "precision", "lift"]].head(12).to_string(
            index=False, formatters={"recall": "{:.1%}".format, "precision": "{:.2%}".format, "lift": "{:.2f}".format}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
