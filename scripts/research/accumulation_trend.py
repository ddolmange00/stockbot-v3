"""기관 매집 → 장기 초과수익 — 사전등록 docs/research/2026-10-06-accumulation-trend/PREREGISTRATION.md (ff9ae50d).

    .venv/Scripts/python.exe scripts/research/accumulation_trend.py train     # 학습 구간, 조건 8개
    .venv/Scripts/python.exe scripts/research/accumulation_trend.py holdout   # 학습 합격 조건만, 1회

입력(git 밖): ACC 패널 `data/research/acc_factor_search/panel_KR.parquet`, 수급 `data/research/mover-precursors-2026-10-06/flow_KR.parquet`,
특성 `.../features_KR.parquet`(ret60·log_tv20). 산출물 = data/research/accumulation-trend-2026-10-06/.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parent))
import acc_factor_search as afs

REPO = afs.REPO
MP = REPO / "data" / "research" / "mover-precursors-2026-10-06"
OUT = REPO / "data" / "research" / "accumulation-trend-2026-10-06"
HOLDOUT_FROM = pd.Timestamp("2024-10-01")
MAIN = 126
MIN_T = 2.5
MIN_YEARS_POS = 0.6


def log(msg: str) -> None:
    afs.log(msg)


def panel() -> pd.DataFrame:
    df = pd.read_parquet(afs.OUT / "panel_KR.parquet")
    df["date"] = pd.to_datetime(df["date"])
    df["T"] = df["date"].dt.strftime("%Y%m%d").astype(int)
    flow = pd.read_parquet(MP / "flow_KR.parquet", columns=["instrument", "T", "smart_net60", "inst_net60", "frgn_net60",
                                                           "pension_net20", "inst_buy_days20"])
    feats = pd.read_parquet(MP / "features_KR.parquet", columns=["instrument", "T", "ret60", "log_tv20"])
    df = df.merge(flow, left_on=["instrument_id", "T"], right_on=["instrument", "T"], how="left").drop(columns="instrument")
    df = df.merge(feats, left_on=["instrument_id", "T"], right_on=["instrument", "T"], how="left").drop(columns="instrument")
    log(f"패널 {len(df):,} 행 · 기준일 {df['date'].nunique()} · 수급 있는 행 {df['smart_net60'].notna().mean():.3f}")
    return df


def conditions(df: pd.DataFrame) -> dict[str, pd.Series]:
    g = df.groupby("date")

    def top(col: str, q: float) -> pd.Series:
        return g[col].rank(pct=True) >= 1 - q

    def bottom(col: str, q: float) -> pd.Series:
        return g[col].rank(pct=True) <= q

    return {
        "ACC1_smart60_top10": top("smart_net60", 0.10),
        "ACC2_inst60_top10": top("inst_net60", 0.10),
        "ACC3_frgn60_top10": top("frgn_net60", 0.10),
        "ACC4_pension20_top10": top("pension_net20", 0.10),
        "ACC5_inst_days20_ge60": df["inst_buy_days20"] >= 0.6,
        "ACC6_accum_flat": top("smart_net60", 0.20) & df["ret60"].between(-0.10, 0.10),
        "ACC7_accum_trend": top("smart_net60", 0.20) & (df["trend_tpl"] >= 1),
        "ACC8_smart60_bottom10": bottom("smart_net60", 0.10),
    }


def size_neutral(df: pd.DataFrame, sel: pd.Series, hz: int) -> float:
    col = f"r{hz}"
    q = df.groupby("date")["log_tv20"].rank(pct=True).mul(5).clip(upper=4.999).fillna(-1).astype(int)
    cell = df.groupby([df["date"], q])[col].transform("mean")
    m = sel.fillna(False).to_numpy() & (q >= 0).to_numpy()
    ex = (df[col] - cell)[m]
    by = ex.groupby(df.loc[m, "date"]).mean().dropna()
    return float(by.mean()) if len(by) else float("nan")


def evaluate(df: pd.DataFrame, names: list[str] | None = None) -> pd.DataFrame:
    conds = conditions(df)
    rows = []
    for name, sel in conds.items():
        if names is not None and name not in names:
            continue
        sel = sel.fillna(False)
        for hz in afs.HORIZONS:
            s = afs.cohort_stats(df, sel, hz)
            if not s:
                continue
            st = afs.cohort_stats(df, sel, hz, stress=True)
            rows.append({"cond": name, "hz": hz, **s, "excess_stress": st.get("excess"),
                         "size_neutral": size_neutral(df, sel, hz)})
    return pd.DataFrame(rows)


def show(res: pd.DataFrame) -> None:
    pd.set_option("display.width", 240)
    cols = ["cond", "hz", "cohorts", "names_avg", "a_ret", "base_ret", "excess", "nw_t", "years_pos", "size_neutral",
            "excess_stress", "worst_cohort"]
    print(res[cols].round(4).to_string(index=False))


def train() -> None:
    df = panel()
    tr = df[df["date"] < HOLDOUT_FROM].reset_index(drop=True)
    res = evaluate(tr)
    OUT.mkdir(parents=True, exist_ok=True)
    res.to_csv(OUT / "train_KR.csv", index=False)
    show(res)
    m = res[res["hz"] == MAIN]
    passed = m[(m["nw_t"] >= MIN_T) & (m["years_pos"] >= MIN_YEARS_POS) & (m["size_neutral"] > 0)]
    log(f"학습 합격({MAIN}세션 NW t ≥ {MIN_T} ∧ 연도 양 ≥ {MIN_YEARS_POS:.0%} ∧ 크기 중립 > 0): {list(passed['cond'])}")
    passed[["cond"]].to_csv(OUT / "train_pass_KR.csv", index=False)


def holdout() -> None:
    passed = list(pd.read_csv(OUT / "train_pass_KR.csv")["cond"]) if (OUT / "train_pass_KR.csv").exists() else []
    if not passed:
        log("학습 합격 조건이 없다 — 홀드아웃을 열지 않는다.")
        return
    df = panel()
    ho = df[df["date"] >= HOLDOUT_FROM].reset_index(drop=True)
    res = evaluate(ho, passed)
    res.to_csv(OUT / "holdout_KR.csv", index=False)
    show(res)
    m = res[res["hz"] == MAIN]
    ok = m[(m["excess"] > 0) & (m["size_neutral"] > 0)]
    log(f"홀드아웃 합격({MAIN}세션 초과 > 0 ∧ 크기 중립 > 0): {list(ok['cond'])}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("train", "holdout"))
    {"train": train, "holdout": holdout}[ap.parse_args().step]()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
