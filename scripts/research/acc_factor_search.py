"""ACC 선정 기준 탐색 — 과거 기준일마다 지표 조합 점수로 A등급을 뽑고 그 뒤 수익을 잰다.

사전등록: docs/research/2026-10-06-acc-factor-search/PREREGISTRATION.md (dada545c). 탐색 공간·기간·지표·합격
기준은 그 문서가 정한다. 이 스크립트는 그 문서를 구현할 뿐이며, 바꾸지 않는다.

    python scripts/research/acc_factor_search.py build   --market KR            # 패널·지표·전방 수익 → Parquet
    python scripts/research/acc_factor_search.py train   --market KR --tier T   # 학습 구간 조합 순위(홀드아웃 미계산)
    python scripts/research/acc_factor_search.py holdout --market KR --tier T   # 학습 합격 조합만, 홀드아웃 1회

산출물은 data/research/acc_factor_search/ (git 밖). 홀드아웃은 `holdout` 단계에서만 계산하고, 그 단계는
학습 결과 파일(train_<market>_<tier>.parquet)의 합격 조합과 비교 기준만 받는다 — 조합을 손으로 고를 수 없다.
"""

from __future__ import annotations

import argparse
import itertools
import json
import re
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow.compute as pc
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

import stockcore  # noqa: E402

LAKE = REPO / "data" / "lake" / "canonical"
ANALYSIS = REPO / "data" / "lake" / "analysis"
OUT = REPO / "data" / "research" / "acc_factor_search"

# 사전등록 §2·§5·§6 상수
COST = 0.0045
HORIZONS = (21, 63, 126, 252)
MAIN_H = 126
HOLDOUT_FROM = pd.Timestamp("2024-10-01")
START = {"KR": "2010-01-01", "US": "2016-01-01"}
FIRST_FORMATION = {"KR": pd.Timestamp("2011-01-01"), "US": pd.Timestamp("2018-01-01")}
MIN_PRICE = {"KR": 1000.0, "US": 3.0}
MIN_TURNOVER = {"KR": 1.0e9, "US": 5.0e6}
GRADES = (("top5pct", 0.05), ("top10pct", 0.10), ("top30", 30))
T_FACTORS = ("mom_12_1", "mom_6", "near_high", "trend_tpl", "tight_base", "vol_contract",
             "turnover_surge", "low_vol", "sector_rs")
F_FACTORS = ("roe", "op_margin", "rev_growth", "op_growth", "earn_yield", "low_lev", "cash_quality")
# 높을수록 좋음 = +1, 작을수록 좋음 = -1 (사전등록 §3, 탐색하지 않음)
DIRECTION = {"mom_12_1": 1, "mom_6": 1, "near_high": 1, "trend_tpl": 1, "tight_base": -1, "vol_contract": -1,
             "turnover_surge": 1, "low_vol": -1, "sector_rs": 1, "roe": 1, "op_margin": 1, "rev_growth": 1,
             "op_growth": 1, "earn_yield": 1, "low_lev": -1, "cash_quality": 1}


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


# ---------------------------------------------------------------- panel

def lake_instruments(market: str) -> list[str]:
    root = LAKE / "bars" / f"market={market}" / "tf=D1"
    ids: set[str] = set()
    for part in sorted(root.iterdir()):
        cur = part / "CURRENT"
        if not cur.exists():
            continue
        t = pq.read_table(part / f"gen-{cur.read_text().strip()}", columns=["instrument_id"])
        ids.update(pc.unique(t["instrument_id"]).to_pylist())
    return sorted(ids)


def common_filter(market: str, ids: list[str]) -> list[str]:
    if market == "KR":
        return [i for i in ids if re.fullmatch(r"[0-9A-Z]{5}0", i)]
    from stockbot.analysis.analysis_refresh_universe import us_common_symbols
    master = json.loads((REPO / "data" / "state" / "us_universe_master.json").read_text(encoding="utf-8"))
    common = set(us_common_symbols(master))
    return [i for i in ids if i in common]


def read_panel(market: str, ids: list[str], end: str, chunk: int = 400):
    """Adjusted D1 matrices (sessions x names, float32) and the cut-segment matrix (int16)."""
    known = time.time_ns()
    frames: dict[str, list[pd.DataFrame]] = {k: [] for k in ("open", "high", "low", "close", "turnover", "seg")}
    for at in range(0, len(ids), chunk):
        part = ids[at: at + chunk]
        panel = stockcore.bars_view_panel(str(LAKE), market, START[market], end, known_at_ns=known, symbols=part)
        cols: dict[str, dict[str, pd.Series]] = {k: {} for k in frames}
        for sym, b in panel["bars"].items():
            idx = pd.to_datetime(b["days"], format="%Y%m%d")
            for k in ("open", "high", "low", "close"):
                cols[k][sym] = pd.Series(np.asarray(b[k], dtype=np.float32), index=idx)
            # 거래대금이 없는 봉(KIS 일봉 원천 — 2023~ 러너 수집 종목, 미장 전부)은 종가 x 거래량으로 채운다.
            # 2026-10-06 첫 실행은 이 칸을 결측으로 두어 대형 유동주가 모집단에서 빠졌다(README "무효 실행").
            tv = np.asarray([np.nan if v is None else v for v in b["turnover"]], dtype=np.float64)
            proxy = np.asarray(b["close"], dtype=np.float64) * np.asarray(b["volume"], dtype=np.float64)
            tv = proxy if market == "US" else np.where(np.isnan(tv), proxy, tv)
            cols["turnover"][sym] = pd.Series(tv.astype(np.float32), index=idx)
            cut_days = set(b.get("cuts") or [])
            seg = np.cumsum([1 if d in cut_days else 0 for d in b["days"]]).astype(np.int16)
            cols["seg"][sym] = pd.Series(seg, index=idx)
        for k in frames:
            if cols[k]:
                frames[k].append(pd.DataFrame(cols[k]))
        log(f"  panel {market} {min(at + chunk, len(ids))}/{len(ids)}")
    out = {k: pd.concat(v, axis=1).sort_index() for k, v in frames.items()}
    sessions = out["close"].index
    for k in out:
        out[k] = out[k].reindex(index=sessions, columns=ids)
    # 세그먼트: 거래 정지로 빈 날은 직전 세그먼트를 잇는다 (빈 날은 단절이 아니다)
    out["seg"] = out["seg"].ffill()
    return out


# ---------------------------------------------------------------- factors

def same_seg(seg: pd.DataFrame, lag: int) -> pd.DataFrame:
    return seg.eq(seg.shift(lag))


def technical_factors(p: dict[str, pd.DataFrame], sectors: dict[str, str]) -> dict[str, pd.DataFrame]:
    c, h, lo, tv, seg = p["close"], p["high"], p["low"], p["turnover"], p["seg"]
    cf = c.ffill(limit=10)
    ok252 = same_seg(seg, 251) & cf.shift(251).notna()
    f: dict[str, pd.DataFrame] = {}
    f["mom_12_1"] = (cf.shift(21) / cf.shift(251) - 1).where(ok252)
    f["mom_6"] = (cf / cf.shift(126) - 1).where(same_seg(seg, 126))
    hi252 = h.rolling(252, min_periods=230).max()
    f["near_high"] = (cf / hi252).where(ok252)
    s50 = cf.rolling(50, min_periods=45).mean()
    s150 = cf.rolling(150, min_periods=135).mean()
    s200 = cf.rolling(200, min_periods=180).mean()
    tpl = (s50 > s150) & (s150 > s200) & (s200 > s200.shift(22)) & (f["near_high"] >= 0.75)
    f["trend_tpl"] = tpl.astype(np.float32).where(ok252)
    f["tight_base"] = (h.rolling(60, min_periods=54).max() / lo.rolling(60, min_periods=54).min() - 1).where(same_seg(seg, 59))
    r = np.log(cf / cf.shift(1)).where(same_seg(seg, 1))
    sd20 = r.rolling(20, min_periods=18).std()
    sd120 = r.rolling(120, min_periods=108).std()
    f["vol_contract"] = sd20 / sd120
    f["low_vol"] = sd120
    f["turnover_surge"] = tv.rolling(20, min_periods=18).mean() / tv.rolling(120, min_periods=108).mean()
    f["sector_rs"] = pd.DataFrame(np.nan, index=c.index, columns=c.columns, dtype=np.float32)  # 기준일에만 계산
    f["_adv20"] = tv.rolling(20, min_periods=18).mean()
    f["_ok252"] = ok252
    return f


def fundamental_rows(market: str) -> pd.DataFrame:
    root = ANALYSIS / "fundamental_periods" / f"market={market}"
    t = pq.read_table(root / f"gen-{(root / 'CURRENT').read_text().strip()}").to_pandas()
    t = t[(t["period_type"] == "ANNUAL") & (t["currency"] == ("KRW" if market == "KR" else "USD"))].copy()
    t["scope_rank"] = (t["statement_scope"] != "CONSOLIDATED").astype(int)  # 연결 우선
    t = t.sort_values(["instrument_id", "available_date", "scope_rank"])
    t = t.drop_duplicates(["instrument_id", "period", "available_date"], keep="first")
    t["available_date"] = pd.to_datetime(t["available_date"])
    t["roe"] = t["net_income"] / t["total_equity"].where(t["total_equity"] > 0)
    t["op_margin"] = t["operating_profit"] / t["revenue"].where(t["revenue"] > 0)
    t["rev_growth"] = t["revenue_yoy_pct"] / 100.0
    t["op_growth"] = t["operating_profit_yoy_pct"] / 100.0
    t["low_lev"] = t["net_debt"] / t["total_equity"].where(t["total_equity"] > 0)
    t["cash_quality"] = ((t["operating_cash_flow"] > 0) & (t["operating_profit"] > 0)).astype(float)
    t.loc[t["operating_cash_flow"].isna() | t["operating_profit"].isna(), "cash_quality"] = np.nan
    t["eps_"] = t["eps"]
    t["eps_yoy"] = t["net_income_yoy_pct"] / 100.0
    return t[["instrument_id", "available_date", "period", "roe", "op_margin", "rev_growth", "op_growth",
              "low_lev", "cash_quality", "eps_", "eps_yoy"]]


def fundamentals_at(rows: pd.DataFrame, day: pd.Timestamp, names: pd.Index) -> pd.DataFrame:
    """각 종목의 공개일 <= day 인 최신 연간 행 (그 뒤 정정은 보지 않는다)."""
    known = rows[rows["available_date"] <= day]
    latest = known.sort_values(["instrument_id", "available_date"]).groupby("instrument_id").tail(1)
    return latest.set_index("instrument_id").reindex(names)


# ---------------------------------------------------------------- build

def build(market: str) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    ids = common_filter(market, lake_instruments(market))
    log(f"{market}: {len(ids)} common instruments")
    end = pd.Timestamp.today().strftime("%Y-%m-%d")
    p = read_panel(market, ids, end)
    sessions = p["close"].index
    log(f"{market}: sessions {sessions[0].date()}..{sessions[-1].date()} ({len(sessions)})")
    sectors: dict[str, str] = {}
    if market == "KR":
        from stockbot.markets.kr.sources.kis_sector_master import load_cached_taxonomy
        tax = load_cached_taxonomy(REPO / "data" / "state")
        sectors = {code: row.sector for code, row in tax.rows.items() if row.sector}
    f = technical_factors(p, sectors)
    fund = fundamental_rows(market)
    log(f"{market}: factors computed; fundamentals rows {len(fund)}")

    # 기준일 = 매월 마지막 거래일, 첫 기준일 이후
    month_end = pd.Series(sessions, index=sessions).groupby(sessions.to_period("M")).max()
    formations = [d for d in month_end if d >= FIRST_FORMATION[market]]
    pos = {d: i for i, d in enumerate(sessions)}
    o, c, seg = p["open"].to_numpy(), p["close"].ffill(limit=10).to_numpy(), p["seg"].to_numpy()
    raw_c = p["close"].to_numpy()
    last_idx = np.full(len(ids), -1)
    has = ~np.isnan(raw_c)
    for j in range(len(ids)):
        nz = np.flatnonzero(has[:, j])
        if nz.size:
            last_idx[j] = nz[-1]
    n_last = len(sessions) - 1
    recs = []
    for d in formations:
        i = pos[d]
        if i + 1 > n_last:
            continue
        close = p["close"].iloc[i]
        adv = f["_adv20"].iloc[i]
        ok = f["_ok252"].iloc[i]
        universe = close.notna() & (close >= MIN_PRICE[market]) & (adv >= MIN_TURNOVER[market]) & ok
        for name in T_FACTORS:
            if name == "sector_rs":
                continue
            universe &= f[name].iloc[i].notna()
        names = close.index[universe.to_numpy()]
        if len(names) < 50:
            continue
        cols = [p["close"].columns.get_loc(n) for n in names]
        row = pd.DataFrame(index=names)
        row["date"] = d
        for name in T_FACTORS:
            if name != "sector_rs":
                row[name] = f[name].iloc[i].reindex(names).to_numpy(dtype=np.float64)
        if sectors:
            sec = pd.Series([sectors.get(n) for n in names], index=names)
            row["sector_rs"] = row.groupby(sec)["mom_6"].transform("mean")
            row.loc[sec.isna().to_numpy(), "sector_rs"] = np.nan
        else:
            row["sector_rs"] = np.nan
        fa = fundamentals_at(fund, d, names)
        for name in ("roe", "op_margin", "rev_growth", "op_growth", "low_lev", "cash_quality", "eps_yoy"):
            row[name] = fa[name].to_numpy(dtype=np.float64)
        row["earn_yield"] = fa["eps_"].to_numpy(dtype=np.float64) / close.reindex(names).to_numpy(dtype=np.float64)
        row["fund_period"] = fa["period"].to_numpy()
        entry = o[i + 1, cols] if i + 1 <= n_last else np.full(len(cols), np.nan)
        for hz in HORIZONS:
            k = i + hz
            if k > n_last:
                row[f"r{hz}"] = np.nan
                row[f"r{hz}_stress"] = np.nan
                continue
            same = seg[k, cols] == seg[i + 1, cols]
            alive = last_idx[cols] >= k
            # 보유 창 안에서 일봉이 끝남 = 상장폐지(전체 마지막 거래일보다 앞에서 끝난 경우만)
            gone = (~alive) & (last_idx[cols] < n_last) & (last_idx[cols] > i)
            exit_px = c[k, cols]
            last_px = np.array([raw_c[last_idx[j], j] if last_idx[j] >= 0 else np.nan for j in cols])
            r = np.where(alive & same, exit_px / entry - 1, np.nan)
            seg_last = np.array([seg[last_idx[j], j] if last_idx[j] >= 0 else np.nan for j in cols])
            r_gone = np.where(gone & (seg_last == seg[i + 1, cols]), last_px / entry - 1, np.nan)
            r = np.where(gone, r_gone, r)
            row[f"r{hz}"] = r - COST
            row[f"r{hz}_stress"] = np.where(gone, -1.0, r - COST)
            row[f"gone{hz}"] = gone
        recs.append(row.reset_index(names="instrument_id"))
    df = pd.concat(recs, ignore_index=True)
    path = OUT / f"panel_{market}.parquet"
    df.to_parquet(path, index=False)
    log(f"{market}: wrote {path} rows={len(df)} formations={df['date'].nunique()}")


# ---------------------------------------------------------------- evaluation

def pct_rank(df: pd.DataFrame, factors: tuple[str, ...]) -> pd.Series:
    parts = []
    for name in factors:
        x = df[name] * DIRECTION[name]
        parts.append(x.groupby(df["date"]).rank(pct=True))
    score = pd.concat(parts, axis=1)
    return score.mean(axis=1, skipna=False)


def pick(df: pd.DataFrame, score: pd.Series, grade) -> pd.Series:
    s = score.dropna()
    d = df.loc[s.index, "date"]
    if isinstance(grade, float):
        r = s.groupby(d).rank(ascending=False, pct=True)
        return r <= grade
    r = s.groupby(d).rank(ascending=False, method="first")
    return r <= grade


def nw_t(x: np.ndarray, lag: int) -> float:
    x = x[~np.isnan(x)]
    n = len(x)
    if n < 8:
        return float("nan")
    e = x - x.mean()
    v = (e @ e) / n
    for k in range(1, lag + 1):
        w = 1 - k / (lag + 1)
        v += 2 * w * (e[k:] @ e[:-k]) / n
    se = np.sqrt(max(v, 1e-18) / n)
    return float(x.mean() / se)


def cohort_stats(df: pd.DataFrame, sel: pd.Series, hz: int, stress: bool = False) -> dict:
    col = f"r{hz}_stress" if stress else f"r{hz}"
    base = df.groupby("date")[col].mean()
    a = df.loc[sel[sel].index]
    if a.empty:
        return {}
    a_mean = a.groupby("date")[col].mean()
    n = a.groupby("date")[col].count()
    ex = (a_mean - base.reindex(a_mean.index)).dropna()
    if ex.empty:
        return {}
    yearly = ex.groupby(ex.index.year).mean()
    hit = (a[col] > 0).groupby(a["date"]).mean()
    return {
        "cohorts": len(ex), "names_avg": float(n.mean()), "a_ret": float(a_mean.mean()),
        "base_ret": float(base.reindex(ex.index).mean()), "excess": float(ex.mean()),
        "nw_t": nw_t(ex.to_numpy(), max(hz // 21 - 1, 0)), "years_pos": float((yearly > 0).mean()),
        "years": len(yearly), "hit": float(hit.mean()), "worst_cohort": float(ex.min()),
    }


def configs(tier: str) -> list[tuple[tuple[str, ...], str, object]]:
    pool = T_FACTORS if tier == "T" else T_FACTORS + F_FACTORS
    combos = [cmb for k in (1, 2, 3) for cmb in itertools.combinations(pool, k)]
    return [(cmb, g, v) for cmb in combos for g, v in GRADES]


def baselines(df: pd.DataFrame) -> dict[str, pd.Series]:
    out = {"trend_tpl_only": df["trend_tpl"] >= 1}
    q1 = (df["cash_quality"] >= 1) & (df["low_lev"] < 1) & ((df["roe"] >= 0.17) | (df["eps_yoy"] >= 0.25))
    q4 = (df["trend_tpl"] >= 1) & df["tight_base"].between(0.04, 0.35)
    out["current_acc"] = q1 & q4
    return out


def evaluate(market: str, tier: str, holdout: bool) -> None:
    df = pd.read_parquet(OUT / f"panel_{market}.parquet")
    df["date"] = pd.to_datetime(df["date"])
    if tier == "F":
        first = df.loc[df["fund_period"].notna(), "date"].min()
        df = df[df["date"] >= first]
    part = df[df["date"] >= HOLDOUT_FROM] if holdout else df[df["date"] < HOLDOUT_FROM]
    part = part.reset_index(drop=True)
    rows = []
    if holdout:
        train = pd.read_parquet(OUT / f"train_{market}_{tier}.parquet")
        passed = train[train["pass_train"]]
        todo = [(tuple(r["factors"].split("+")), r["grade"], dict(GRADES)[r["grade"]]) for _, r in passed.iterrows()]
        log(f"holdout {market} {tier}: {len(todo)} train-passing configs (fixed by the train file)")
    else:
        todo = configs(tier)
        log(f"train {market} {tier}: {len(todo)} configs, cohorts {part['date'].nunique()}")
    for cmb, gname, gval in todo:
        if any(part[name].notna().sum() == 0 for name in cmb):
            continue
        score = pct_rank(part, cmb)
        sel = pick(part, score, gval)
        rec = {"factors": "+".join(cmb), "k": len(cmb), "grade": gname}
        for hz in HORIZONS:
            st = cohort_stats(part, sel, hz)
            for key, val in st.items():
                rec[f"{key}_{hz}"] = val
        st = cohort_stats(part, sel, MAIN_H, stress=True)
        rec[f"excess_{MAIN_H}_stress"] = st.get("excess", np.nan)
        rows.append(rec)
    for bname, mask in baselines(part).items():
        rec = {"factors": f"BASELINE:{bname}", "k": 0, "grade": "rule"}
        for hz in HORIZONS:
            for key, val in cohort_stats(part, mask, hz).items():
                rec[f"{key}_{hz}"] = val
        rec[f"excess_{MAIN_H}_stress"] = cohort_stats(part, mask, MAIN_H, stress=True).get("excess", np.nan)
        rows.append(rec)
    res = pd.DataFrame(rows)
    h = MAIN_H
    if not holdout:
        res["pass_train"] = (res[f"nw_t_{h}"] >= 3.0) & (res[f"years_pos_{h}"] >= 0.7) & (res[f"excess_{h}_stress"] > 0) \
            & ~res["factors"].str.startswith("BASELINE")
        res = res.sort_values(f"nw_t_{h}", ascending=False)
        res.to_parquet(OUT / f"train_{market}_{tier}.parquet", index=False)
        log(f"train {market} {tier}: {len(res)} rows, pass_train {int(res['pass_train'].sum())}")
    else:
        res["pass_holdout"] = (res[f"excess_{h}"] >= 0.05) & ~res["factors"].str.startswith("BASELINE")
        res = res.sort_values(f"excess_{h}", ascending=False)
        res.to_parquet(OUT / f"holdout_{market}_{tier}.parquet", index=False)
        log(f"holdout {market} {tier}: {len(res)} rows, pass_holdout {int(res['pass_holdout'].sum())}")
    show = ["factors", "grade", f"cohorts_{h}", f"names_avg_{h}", f"a_ret_{h}", f"excess_{h}", f"nw_t_{h}",
            f"years_pos_{h}", f"excess_{h}_stress", "excess_252", "excess_63"]
    with pd.option_context("display.width", 250, "display.max_columns", 20, "display.float_format", "{:.3f}".format):
        print(res[[c for c in show if c in res.columns]].head(25).to_string(index=False))
        print(res[res["factors"].str.startswith("BASELINE")][[c for c in show if c in res.columns]].to_string(index=False))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("step", choices=("build", "train", "holdout"))
    ap.add_argument("--market", choices=("KR", "US"), required=True)
    ap.add_argument("--tier", choices=("T", "F"), default="T")
    a = ap.parse_args()
    if a.step == "build":
        build(a.market)
    else:
        evaluate(a.market, a.tier, a.step == "holdout")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
