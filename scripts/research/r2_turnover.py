"""R2 — 판정 대상 넓히기: S1 선정력을 거래대금 구간으로 나눠 다시 재고, 체결 가능성을 본다.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\r2_turnover.py population
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\r2_turnover.py measure

사전등록 `docs/research/2026-10-12-r1-r2-surge-watchlist/PREREGISTRATION.md`(v1.2) §0·R2. 재료 = S1 `events_KR.parquet`(새 빌드 없음).
* population — 모집단 보고만 쓰고 끝(결과 전에 리드에게 보냄): `data/research/r1-r2/population_r2.json`.
* measure — 31쌍(A4·E2 제외) × 구간(₩10~50억 · ≥ ₩50억, 보고만 < ₩10억)의 B10 우위(칸 기대값 대조), 체결 가능성 표.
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
import pyarrow as pa
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import r_universe as ru  # noqa: E402
from scripts.research import s1_selection as s1  # noqa: E402

EVENTS = REPO / "data/research/s1-selection/events_KR.parquet"
OUT = REPO / "data/research/r1-r2"
EXCLUDED_PAIRS = ("A4_TIGHT_AFTER_MOVE:T2", "E2_FAILED_BREAKDOWN:T3")  # 정민님 10-12 03:5x
BUCKETS = ((0.0, 1.0e9, "LT10"), (1.0e9, 5.0e9, "B10_50"), (5.0e9, math.inf, "GE50"))
JUDGED_BUCKETS = ("B10_50", "GE50")
T_BAR = 3.4  # 본페로니 0.05/62 (31쌍 × 2구간)
ONE_R = 100_000.0
CAP = 0.08
CAP_SENS = 0.003
FIXED_ORDERS = (1.0e6, 3.0e6, 5.0e6, 1.0e7)  # v1.7 — 한 종목 총 주문 금액(원)


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)


def _commit() -> str:
    import subprocess
    rel = str(Path(__file__).resolve().relative_to(REPO))
    try:
        sha = subprocess.run(["git", "-C", str(REPO), "log", "-1", "--format=%H", "--", rel], capture_output=True,
                             text=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain", "--", rel, "scripts/research/r_universe.py"],
                               capture_output=True, text=True, check=True).stdout.strip()
        return (sha or "uncommitted") + ("+dirty" if dirty else "")
    except Exception:  # noqa: BLE001
        return "unknown"


def load() -> pd.DataFrame:
    cols = ["kind", "pair", "instrument", "decided", "B10", "F22", "atrpct", "E", "X", "dec"]
    ev = pq.read_table(EVENTS, columns=cols, filters=[("kind", "in", ["PAIR", "R0V"])]).to_pandas(
        strings_to_categorical=True)
    ev["B10"] = ev["B10"].astype(object)
    ev["pair"] = ev["pair"].astype(str)
    ev["kind"] = ev["kind"].astype(str)
    ev["instrument"] = ev["instrument"].astype(str)
    return ev[~ev["pair"].isin(EXCLUDED_PAIRS)]


def population(write: bool = True) -> pd.DataFrame:
    ev = pq.read_table(EVENTS, columns=["instrument"]).to_pandas()
    cls = ru.classify(ev["instrument"].astype(str).unique().tolist())
    if write:
        OUT.mkdir(parents=True, exist_ok=True)
        rep = ru.report(cls)
        rep["source"] = "S1 events_KR.parquet instruments"
        (OUT / "population_r2.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1), encoding="utf-8")
        log(json.dumps({k: v for k, v in rep.items() if k not in ("excluded", "no_class")}, ensure_ascii=False))
    return cls


def bucket_of(turn: pd.Series) -> pd.Series:
    out = pd.Series(None, index=turn.index, dtype=object)
    for lo, hi, name in BUCKETS:
        out[(turn >= lo) & (turn < hi)] = name
    return out


def pair_deciles(ev: pd.DataFrame) -> pd.Series:
    """PAIR 행의 ATR% 10분위 — 그날 R0v 행(분위 표지가 있음)의 분위별 범위 사이 경계로 정한다(R0v 는 그날 모집단 경계로 분위가 매겨져 있음)."""
    r = ev[(ev["kind"] == "R0V") & (ev["dec"] > 0) & ev["atrpct"].notna()]
    g = r.groupby(["decided", "dec"])["atrpct"].agg(["min", "max"]).reset_index()
    edges: dict[int, np.ndarray] = {}
    for day, gd in g.groupby("decided"):
        gd = gd.set_index("dec").reindex(range(1, 11))
        cut = []
        for k in range(1, 10):
            a, b = gd.at[k, "max"], gd.at[k + 1, "min"]
            cut.append((a + b) / 2 if np.isfinite(a) and np.isfinite(b) else np.nan)
        edges[int(day)] = np.asarray(cut, dtype=float)
    p = ev[ev["kind"] == "PAIR"]
    dec = []
    for day, a in zip(p["decided"], p["atrpct"], strict=True):
        e = edges.get(int(day))
        if e is None or not np.isfinite(a) or not np.isfinite(e).all():
            dec.append(0)
        else:
            dec.append(int(np.searchsorted(e, a, side="right")) + 1)
    return pd.Series(dec, index=p.index)


def score(res: pd.Series) -> pd.Series:
    return res.map({s1.UP: 1.0, s1.DOWN: -1.0, s1.NONE: 0.0, s1.ENDED: -1.0})  # ENDED = DOWN(스트레스, S1 판정 기준)


def edge_rows(p: pd.DataFrame, cell_mean: pd.Series) -> pd.DataFrame:
    key = list(zip(p["decided"], p["dec"], p["bucket"], strict=True))
    m = pd.Series([cell_mean.get(k, np.nan) for k in key], index=p.index)
    return p.assign(ctrl=m, diff=p["s"] - m).dropna(subset=["diff"])


def verdict(d: pd.DataFrame, v: pd.DataFrame) -> dict:
    if len(d) < 2:
        return {"n_dev": len(d)}
    mean, t, g = s1.l2.cluster_t(d["diff"].to_numpy(), (d["decided"] // 100).astype(str).to_numpy())
    yrs = d.groupby(d["decided"] // 10000)["diff"].mean()
    vmean = float(v["diff"].mean()) if len(v) else math.nan
    out = {"n_dev": len(d), "edge": float(mean), "t": float(t), "months": int(g), "year_pos": float((yrs > 0).mean()),
           "val_edge": vmean, "n_val": len(v), "D_pair": float(d["s"].mean()), "D_ctrl": float(d["ctrl"].mean())}
    ok = mean > 0 and t >= T_BAR and len(d) >= 100 and out["year_pos"] >= 0.6 and np.sign(vmean) == np.sign(mean)
    out["verdict"] = ("SELECTS" if ok else "DEV_ONLY" if (mean > 0 and t >= T_BAR and len(d) >= 100)
                      else "ADVERSE" if (mean < 0 and t <= -T_BAR) else "UNDECIDED")
    return out


def measure() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    cls = population(write=True)
    keep = set(cls.index[cls["keep"]])
    ev = load()
    n0 = len(ev)
    ev = ev[ev["instrument"].isin(keep)].copy()
    log(f"rows {n0:,} → common stock {len(ev):,}")
    ev["turn"] = np.exp(ev["F22"].astype(float))
    ev["bucket"] = bucket_of(ev["turn"])
    ev.loc[ev["kind"] == "PAIR", "dec"] = pair_deciles(ev)
    ev["dec"] = ev["dec"].fillna(0).astype(int)
    ev["s"] = score(ev["B10"])
    ev = ev.dropna(subset=["s", "bucket"])
    ctrl = ev[ev["kind"] == "R0V"].drop_duplicates(["instrument", "decided"])
    cell_mean = ctrl.groupby(["decided", "dec", "bucket"])["s"].mean()
    pairs = ev[ev["kind"] == "PAIR"]
    log(f"pairs {len(pairs):,} · control cells {len(cell_mean):,} · pair rows without decile {int((pairs['dec'] == 0).sum()):,}")
    rows = []
    for (pair, bucket), p in pairs.groupby(["pair", "bucket"]):
        e = edge_rows(p, cell_mean)
        dev, val = e[e["decided"] <= s1.DEV_END], e[e["decided"] >= s1.VAL_FROM]
        r = {"pair": pair, "bucket": bucket, "rows": len(p), "paired": len(e), "unpaired": len(p) - len(e),
             "atrpct_pair": float(p["atrpct"].mean()), "atrpct_ctrl_cells": float(e["ctrl"].count()), **verdict(dev, val)}
        if bucket not in JUDGED_BUCKETS:
            r["verdict"] = "REPORT_ONLY"
        rows.append(r)
    sel = pd.DataFrame(rows)
    # 민감도(사전등록 v1.3·v1.4): 스팩 제외 · 이름 없는 13개 제외 — 판정 구간의 쌍별 판정만 다시
    def judged(sub: pd.DataFrame) -> dict[str, str | None]:
        out: dict[str, str | None] = {}
        for (pr, bk), g in sub[sub["bucket"].isin(JUDGED_BUCKETS)].groupby(["pair", "bucket"]):
            e = edge_rows(g, cell_mean)
            out[f"{pr}|{bk}"] = verdict(e[e["decided"] <= s1.DEV_END], e[e["decided"] >= s1.VAL_FROM]).get("verdict")
        return out

    sens = {name: judged(pairs[~pairs["instrument"].isin(drop)])
            for name, drop in (("no_spac", set(cls.index[cls["spac"]])),
                               ("no_unnamed13", set(cls.index[cls["unnamed13"]])))}
    main_v = {f"{r['pair']}|{r['bucket']}": r.get("verdict") for r in rows if r["bucket"] in JUDGED_BUCKETS}
    sens_changed = {k: {"main": main_v.get(k), **{n: sens[n].get(k) for n in sens}} for k in main_v
                    if any(sens[n].get(k) != main_v.get(k) for n in sens)}
    # 체결 가능성 — 1R ₩10만, stop_pct = (E − H)/E, H = X − 0.5·ATR, ATR = atrpct × E (c2 R3 정의)
    p = pairs[pairs["E"].notna() & pairs["X"].notna()].copy()
    atr = p["atrpct"] * p["E"]
    p["stop_pct"] = (p["E"] - (p["X"] - 0.5 * atr)) / p["E"]
    p = p[p["stop_pct"] > 0]
    p["cap"] = np.where(p["stop_pct"] <= CAP, "IN", "OUT")
    p["share"] = (ONE_R / p["stop_pct"]) / p["turn"]
    ex = (p.groupby(["bucket", "cap"])["share"]
          .agg(n="size", median="median", p90=lambda x: x.quantile(0.9), gt1=lambda x: (x > 0.01).mean(),
               gt5=lambda x: (x > 0.05).mean()).reset_index())
    ex_pair = (p.groupby(["pair", "bucket", "cap"])["share"]
               .agg(n="size", median="median", p90=lambda x: x.quantile(0.9), gt1=lambda x: (x > 0.01).mean())
               .reset_index())
    near = p[(p["stop_pct"] - CAP).abs() <= CAP_SENS].groupby("bucket").size().to_dict()
    # v1.7: 고정 주문 금액(정민님 10-12 13:2x 계획 3분할·NAV 4 % 사다리 — 1R 고정이 아니어서 금액 범위로 본다)
    fixed = {}
    for amount in FIXED_ORDERS:
        sh = amount / p["turn"]
        fixed[str(int(amount))] = (p.assign(sh=sh).groupby("bucket")["sh"]
                                   .agg(median="median", p90=lambda x: x.quantile(0.9),
                                        gt1=lambda x: (x > 0.01).mean(), gt5=lambda x: (x > 0.05).mean())
                                   .to_dict("index"))
    # 구간 종목 수(마지막 결정일 기준, 보통주) — S1 행의 거래대금으로 센다(종목별 가장 최근 행)
    last = ev.sort_values("decided").groupby("instrument").tail(1)
    counts = last[last["decided"] >= last["decided"].max() - 100].groupby("bucket")["instrument"].nunique().to_dict()
    rep = {"prereg": "PREREGISTRATION.md v1.2 (0ce851c7)", "script_commit": _commit(), "t_bar": T_BAR,
           "verdicts": sel["verdict"].value_counts().to_dict(), "selection": sel.to_dict("records"),
           "executability": ex.to_dict("records"), "executability_by_pair": ex_pair.to_dict("records"),
           "cap_sensitivity_rows_within_0.3pp": near, "bucket_instruments_recent": counts,
           "sensitivity_changed_verdicts": sens_changed,
           "executability_fixed_orders": fixed,
           "s1_mixed_non_common": ("S1 events held 42 non-common instruments (REIT 18, FS 12, DR 9, infra 2, fund 1) "
                                   "and the 17 no-class ones excluded here; this run judges common stocks only"),
           "peak_ws_gb": s1.peak_ws_gb()}
    (OUT / "report_r2.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json), encoding="utf-8")
    log(json.dumps({k: rep[k] for k in ("verdicts", "cap_sensitivity_rows_within_0.3pp", "bucket_instruments_recent",
                                        "peak_ws_gb")}, ensure_ascii=False, default=s1._json))


CAP_BUCKETS = ((0.0, 5.0e10, "CAP_LT500"), (5.0e10, 1.0e11, "CAP_500_1000"), (1.0e11, math.inf, "CAP_GE1000"))
CAP_T_BAR = 3.5  # 본페로니 0.05/93 (31쌍 × 3구간)
REF = REPO / "data/lake/analysis/instrument_reference/market=KR"
CAP_FROM = 20250602


def cap_source() -> tuple[dict[str, float], dict[str, tuple[np.ndarray, np.ndarray]]]:
    """(종목 → 가장 이른 listed_shares, 종목 → (as_of YYYYMMDD 정렬, market_cap)) — analysis lake instrument_reference, 각 기간 CURRENT."""
    import pyarrow.dataset as pads
    frames = []
    for part in sorted(REF.glob("period=*")):
        cur = part / "CURRENT"
        if cur.exists():
            frames.append(pads.dataset(part / f"gen-{cur.read_text().strip()}", format="parquet").to_table(
                columns=["instrument_id", "as_of_date", "listed_shares", "market_cap"]).to_pandas())
    r = pd.concat(frames, ignore_index=True)
    r["day"] = pd.to_datetime(r["as_of_date"]).dt.strftime("%Y%m%d").astype(int)
    r = r.sort_values(["instrument_id", "day"])
    first = r.dropna(subset=["listed_shares"]).groupby("instrument_id")["listed_shares"].first().to_dict()
    caps = {i: (g["day"].to_numpy(), g["market_cap"].to_numpy(dtype=float))
            for i, g in r.dropna(subset=["market_cap"]).groupby("instrument_id")}
    return first, caps


def capb() -> None:
    """R2-b(사전등록 v1.8): 시총 구간별 31쌍 B10 우위 — 시총은 근사(모듈 상수 위 주석·사전등록)."""
    OUT.mkdir(parents=True, exist_ok=True)
    cls = population(write=False)
    keep = set(cls.index[cls["keep"]])
    ev = load()
    ev = ev[ev["instrument"].isin(keep)].copy()
    first, caps = cap_source()
    # 결정일 T 조정 종가 — 조정 뷰(S1 과 같은 호출)
    close = np.full(len(ev), np.nan)
    pos_of = {}
    for i, (inst, day) in enumerate(zip(ev["instrument"], ev["decided"], strict=True)):
        pos_of.setdefault(inst, []).append((i, int(day)))
    for sym, ln in s1.iter_lanes(sorted(pos_of)):
        idx = np.asarray([i for i, _ in pos_of[sym]])
        days = np.asarray([d for _, d in pos_of[sym]])
        k = np.searchsorted(ln.days, days)
        ok = (k < len(ln.days)) & (ln.days[np.minimum(k, len(ln.days) - 1)] == days)
        close[idx[ok]] = ln.c[k[ok]]
    cap = np.full(len(ev), np.nan)
    how = np.full(len(ev), "NONE", dtype=object)
    for i, (inst, day) in enumerate(zip(ev["instrument"], ev["decided"], strict=True)):
        if day >= CAP_FROM and inst in caps:
            d_, v_ = caps[inst]
            j = int(np.searchsorted(d_, day, side="right")) - 1
            if j >= 0:
                cap[i], how[i] = v_[j], "PIT_MARKET_CAP"
                continue
        sh = first.get(inst)
        if sh and np.isfinite(close[i]):
            cap[i], how[i] = sh * close[i], "EARLIEST_SHARES_X_CLOSE"
    ev["cap"] = cap
    ev["cap_how"] = how
    ev["bucket"] = None
    for lo, hi, name in CAP_BUCKETS:
        ev.loc[(ev["cap"] >= lo) & (ev["cap"] < hi), "bucket"] = name
    ev.loc[ev["kind"] == "PAIR", "dec"] = pair_deciles(ev)
    ev["dec"] = ev["dec"].fillna(0).astype(int)
    ev["s"] = score(ev["B10"])
    missing = ev[ev["bucket"].isna()].groupby("kind").size().to_dict()
    ev = ev.dropna(subset=["s", "bucket"])
    ctrl = ev[ev["kind"] == "R0V"].drop_duplicates(["instrument", "decided"])
    cell_mean = ctrl.groupby(["decided", "dec", "bucket"])["s"].mean()
    pairs = ev[ev["kind"] == "PAIR"]
    rows = []
    for (pair, bucket), p in pairs.groupby(["pair", "bucket"]):
        e = edge_rows(p, cell_mean)
        dev, val = e[e["decided"] <= s1.DEV_END], e[e["decided"] >= s1.VAL_FROM]
        v = verdict(dev, val)
        if v.get("verdict") in ("SELECTS", "DEV_ONLY") and v.get("t", 0) < CAP_T_BAR:
            v["verdict"] = "UNDECIDED"
        if v.get("verdict") == "ADVERSE" and v.get("t", 0) > -CAP_T_BAR:
            v["verdict"] = "UNDECIDED"
        rows.append({"pair": pair, "bucket": bucket, "rows": len(p), "paired": len(e), **v})
    sel = pd.DataFrame(rows)
    rep = {"prereg": "PREREGISTRATION.md v1.8 (0e2249cc)", "script_commit": _commit(), "t_bar": CAP_T_BAR,
           "cap_approximation": ev.groupby("cap_how").size().to_dict(), "rows_without_cap": missing,
           "verdicts": sel["verdict"].value_counts().to_dict(), "selection": sel.to_dict("records"),
           "peak_ws_gb": s1.peak_ws_gb()}
    (OUT / "report_r2b.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json), encoding="utf-8")
    log(json.dumps({k: rep[k] for k in ("verdicts", "cap_approximation", "rows_without_cap", "peak_ws_gb")},
                   ensure_ascii=False, default=s1._json))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["population", "measure", "capb"])
    a = ap.parse_args()
    {"population": population, "measure": measure, "capb": capb}[a.cmd]()


if __name__ == "__main__":
    main()
