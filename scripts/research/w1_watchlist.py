"""W1 — 관찰 목록 조합 (사전등록 `docs/research/2026-10-12-w1-watchlist-combos/PREREGISTRATION.md` v1).

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\w1_watchlist.py past [--limit N]
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\w1_watchlist.py forward

* 신호·모집단·사건·결과·대조는 R1 그대로(`r1_surge.build` — 같은 함수): G4·G8·G10·G2·G1_A 를 W1~W5 로 묶는다.
* `past`: 2011~ 표본 안 표(판정 없음) — 하루 평균 켜진 종목 수 · 급등률 · 칸 기대 · 배율 · 결정월 클러스터 t · 재현율(기대값 대조 없음),
  거래대금 구간·시총 관문(500억, R2-b 와 같은 근사)층, 스팩·이름 없는 13개 제외 민감도.
* `forward`: 결정일 2026-10-13~ 의 결론 난 행만 — 6개월 보고, 12개월 1차·24개월 최종(배율 > 1 ∧ t ≥ 2.6 = PREDICTS_FWD,
  배율 < 1 ∧ t ≤ −2.6 = ANTI_FWD). 셋업 신호(G2·G1_A)는 E1′ 스캔 산출이 덮는 날까지만 판정 가능 — 산출 마지막 날을 같이 적는다.
* 산출 `data/research/w1-watchlist/`: `report_w1_past.json`, `report_w1_forward.json`.
"""
from __future__ import annotations

import argparse
import json
import math
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import r1_surge as r1  # noqa: E402
from scripts.research import r2_turnover as r2  # noqa: E402
from scripts.research import s1_selection as s1  # noqa: E402

OUT = REPO / "data/research/w1-watchlist"
COMBOS = ("W1", "W2", "W3", "W4", "W5")
T_BAR = 2.6  # 본페로니 0.05/5 양측
F_FROM = 20261013
GATE_CAP = 5.0e10  # 시총 관문 500억(근사)


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)


def combos(df: pd.DataFrame, judged_of: dict[str, np.ndarray]) -> dict[str, np.ndarray]:
    """W1~W5 열을 df 에 붙이고 조합 → 판정 가능 마스크(입력이 모두 판정 가능한 종목-날)를 낸다."""
    g4, g8, g10 = (df[s].to_numpy(dtype=bool) for s in ("G4", "G8", "G10"))
    w3 = df["G2"].to_numpy(dtype=bool) | df["G1_A"].to_numpy(dtype=bool)
    score = g4.astype(np.int8) + g8 + g10 + w3
    df["W1"] = g4 & g8
    df["W2"] = g10 & (g4 | g8)
    df["W3"] = w3
    df["W4"] = score >= 2
    df["W5"] = score >= 3
    j4, j8, j10, jscan = judged_of["G4"], judged_of["G8"], judged_of["G10"], judged_of["G2"]
    return {"W1": j4 & j8, "W2": j10 & j4 & j8, "W3": jscan, "W4": j4 & j8 & j10 & jscan, "W5": j4 & j8 & j10 & jscan}


def stats(df: pd.DataFrame, mask: np.ndarray) -> dict:
    """신호 행의 (y − 칸 평균) 결정일 평균 → 결정월 클러스터 t, 배율, 하루 평균 켜진 수. 판정 문구 없음."""
    r = df[mask & df["y"].notna().to_numpy() & df["ctrl"].notna().to_numpy()]
    if len(r) < 2:
        return {"n": len(r)}
    per_day = (r["y"] - r["ctrl"]).groupby(r["day"]).mean()
    days = per_day.index.to_numpy()
    mean, t, g = s1.l2.cluster_t(per_day.to_numpy(), (days // 100).astype(str))
    on_days = r.groupby("day").size()
    return {"n": len(r), "days": len(per_day), "per_day_on": float(on_days.mean()), "rate": float(r["y"].mean()),
            "ctrl": float(r["ctrl"].mean()),
            "lift": float(r["y"].sum() / r["ctrl"].sum()) if r["ctrl"].sum() > 0 else math.nan,
            "edge": float(mean), "t": float(t), "months": int(g)}


def gate_cap(df: pd.DataFrame, rows: np.ndarray) -> np.ndarray:
    """rows(위치)의 시총 근사 — R2-b 와 같음: 2025-06-02~ 는 PIT market_cap, 그 전은 가장 이른 상장주식수 × 조정 종가."""
    first, caps = r2.cap_source()
    out = np.full(len(rows), np.nan)
    sub = df.iloc[rows]
    tick = sub["ticker"].astype(str).to_numpy()
    day = sub["day"].to_numpy()
    close = sub["close"].to_numpy(dtype=float)
    for t_ in np.unique(tick):
        k = np.flatnonzero(tick == t_)
        sh = first.get(t_)
        if sh:
            out[k] = sh * close[k]
        if t_ in caps:
            d_, v_ = caps[t_]
            late = k[day[k] >= r2.CAP_FROM]
            j = np.searchsorted(d_, day[late], side="right") - 1
            ok = j >= 0
            out[late[ok]] = v_[j[ok]]
    return out


def past(limit: int | None) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    df, cls, _, judged_of = r1.build(limit)
    jm = combos(df, judged_of)
    keep = df["day"].to_numpy() < F_FROM  # 앞으로 구간(판정용)은 과거 표에 넣지 않는다
    df = df[keep].reset_index(drop=True)
    jm = {k: v[keep] for k, v in jm.items()}
    log(f"stock-days {len(df):,}")
    on_any = np.zeros(len(df), dtype=bool)
    for c_ in COMBOS:
        on_any |= df[c_].to_numpy(dtype=bool) & jm[c_]
    rows = np.flatnonzero(on_any)
    cap = np.full(len(df), np.nan)
    cap[rows] = gate_cap(df, rows)
    in_gate, below_gate = cap >= GATE_CAP, cap < GATE_CAP
    spac = set(cls.index[cls["spac"]])
    unnamed = set(cls.index[cls["unnamed13"]])
    tick = df["ticker"].astype(str)
    not_spac = ~tick.isin(spac).to_numpy()
    not_unnamed = ~tick.isin(unnamed).to_numpy()
    del tick
    dev = df["day"].to_numpy() <= s1.DEV_END
    val = df["day"].to_numpy() >= s1.VAL_FROM
    bucket = df["bucket"].to_numpy()
    rep = {"prereg": "PREREGISTRATION.md v1", "script_commit": r1._commit(), "note": "표본 안(in-sample) 보고 — 판정 없음",
           "stock_days": len(df), "events": int(df["start"].sum()), "combos": {}}
    for c_ in COMBOS:
        m = df[c_].to_numpy(dtype=bool) & jm[c_]
        rec = r1.recall(df, c_, jm[c_])
        rep["combos"][c_] = {
            "all": stats(df, m), "dev": stats(df, m & dev), "val": stats(df, val & m),
            "recall": {"events": rec["events"], "recall": rec["recall"]},  # 기대값 대조 없음(R1 의 독립 가정 결함)
            "by_bucket": {r1.BUCKET_NAMES[b]: stats(df, m & (bucket == b)) for b in (0, 1, 2)},
            "by_gate": {"CAP_GE500": stats(df, m & in_gate), "CAP_LT500": stats(df, m & below_gate),
                        "CAP_UNKNOWN": int((m & np.isnan(cap)).sum())},
            "sensitivity": {"no_spac": stats(df, m & not_spac), "no_unnamed13": stats(df, m & not_unnamed)},
        }
        a = rep["combos"][c_]["all"]
        log(f"  {c_}: n {a.get('n')} per_day {a.get('per_day_on', 0):.1f} lift {a.get('lift', math.nan):.2f} "
            f"t {a.get('t', math.nan):.1f}")
    rep["peak_ws_gb"] = s1.peak_ws_gb()
    name = "report_w1_past.json" if not limit else f"report_w1_past.limit{limit}.json"
    (OUT / name).write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json), encoding="utf-8")
    log(json.dumps({"peak": rep["peak_ws_gb"]}))


def verdict(months: float, st: dict) -> str:
    if months < 6:
        return "BEFORE_6M"
    if months < 12:
        return "REPORT_6M"
    lift, t = st.get("lift", math.nan), st.get("t", math.nan)
    if lift > 1 and t >= T_BAR:
        v = "PREDICTS_FWD"
    elif lift < 1 and t <= -T_BAR:
        v = "ANTI_FWD"
    else:
        v = "UNDECIDED"
    if months >= 24:
        return f"{v}_FINAL" if v != "UNDECIDED" else "CLOSED_UNDECIDABLE"
    return v


def forward() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    df, _, _, judged_of = r1.build(None)
    jm = combos(df, judged_of)
    fwd = (df["day"].to_numpy() >= F_FROM) & df["y"].notna().to_numpy()
    scanned_days = df.loc[df["scanned"].fillna(False).astype(bool), "day"]
    last = int(df.loc[fwd, "day"].max()) if fwd.any() else None
    months = ((pd.Timestamp(str(last)) - pd.Timestamp(str(F_FROM))).days / 30.44) if last else 0.0
    rep = {"prereg": "PREREGISTRATION.md v1", "script_commit": r1._commit(), "from": F_FROM, "last_decided": last,
           "months": round(months, 2), "scan_last_day": int(scanned_days.max()) if len(scanned_days) else None,
           "combos": {}}
    for c_ in COMBOS:
        st = stats(df, df[c_].to_numpy(dtype=bool) & jm[c_] & fwd)
        rep["combos"][c_] = {**st, "verdict": verdict(months, st)}
        log(f"  {c_}: {rep['combos'][c_]['verdict']} n {st.get('n')}")
    rep["peak_ws_gb"] = s1.peak_ws_gb()
    (OUT / "report_w1_forward.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json),
                                                encoding="utf-8")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["past", "forward"])
    ap.add_argument("--limit", type=int, default=None)
    a = ap.parse_args()
    if a.cmd == "past":
        past(a.limit)
    else:
        forward()


if __name__ == "__main__":
    main()
