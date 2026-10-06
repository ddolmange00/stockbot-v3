"""큰 움직임 후보 안에서 방향 가르기 — 오를 종목과 빠질 종목을 가르는 정보 찾기(STR-29).

사전등록: docs/research/2026-10-06-mover-precursors/PREREGISTRATION.md §10 (9e7cabb8).

    .venv/Scripts/python.exe scripts/research/mover_direction.py build    # 후보 풀 + 새 특성 + 방향 라벨 → pool_KR.parquet
    .venv/Scripts/python.exe scripts/research/mover_direction.py search   # 탐색·검증(홀드아웃 미계산)
    .venv/Scripts/python.exe scripts/research/mover_direction.py holdout  # 검증 합격의 특성 집합별 대표만, 1회
"""

from __future__ import annotations

import argparse
import glob
import itertools
import json
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parent))
import acc_factor_search as afs
import mover_features as mf
import mover_management_sim as mm

OUT = mf.OUT
REPO = mf.REPO
HORIZON = 20
UP, DN = 1.30, 0.80
LABEL = "FP_UP"
DART_FROM = 20150101
DART_KINDS = {  # 특성 이름 → (source_event_kind, 창 세션 수, 제3자배정만)
    "dart_piic3p_60": ("DS005:piicDecsn", 60, True),
    "dart_piic_60": ("DS005:piicDecsn", 60, False),
    "dart_fric_60": ("DS005:fricDecsn", 60, False),
    "dart_cr_120": ("DS005:crDecsn", 120, False),
    "dart_mg_120": ("DS005:cmpMgDecsn", 120, False),
    "dart_cvbd_60": ("DS005:cvbdIsDecsn", 60, False),
}
BINARY = ("is_kosdaq", *DART_KINDS)
COUNTS = ("mkt_ul_1", "mkt_ul_5", "sec_ul_5")
# 합격(사전등록 §10)
D_MIN_EVENTS, D_MIN_LIFT, D_MIN_Z = 50, 1.3, 3.5
V_MIN_N, V_MIN_LIFT = 300, 1.3
H_MIN_LIFT = 1.2
PAIR_POOL = 60


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


# ---------------------------------------------------------------- build

def pool_rows(feats: pd.DataFrame) -> pd.Series:
    conds = {c["name"]: c for t in ("KR", "KR_fresh")
             for c in json.loads((OUT / f"search_{t}.meta.json").read_text(encoding="utf-8"))["conditions"]}
    hit = pd.Series(False, index=feats.index)
    fresh = feats["ul_cnt_60"] == 0
    for s in mm.entry_sets():
        m = np.logical_and.reduce([mf.mask(feats, conds[c]) for c in s["rule"].split(" & ")])
        hit |= m & (fresh.to_numpy() if s["pop"] == "fresh" else True)
    return hit


def sector_map() -> dict[str, str]:
    d = json.loads((REPO / "data" / "state" / "kis_sector_master.json").read_text(encoding="utf-8"))
    out = {}
    for mkt, rows in d["markets"].items():
        for code, v in rows.items():
            ind = v[3] if v[3] != "0000" else v[2]
            if ind != "0000":
                out[code] = f"{mkt}:{ind}"
    return out


def kosdaq_set() -> set[str]:
    d = json.loads((REPO / "data" / "state" / "kis_sector_master.json").read_text(encoding="utf-8"))
    return set(d["markets"]["KOSDAQ"])


def dart_events() -> pd.DataFrame:
    rows = []
    base = REPO / "data" / "lake" / "canonical" / "events" / "market=KR" / "source=dart_ds005"
    for per in sorted(base.glob("period=*")):
        cur = (per / "CURRENT").read_text().strip()
        for f in glob.glob(str(per / f"gen-{cur}" / "*.parquet")):
            rows.append(pd.read_parquet(f, columns=["source_event_kind", "available_date", "payload_json"]))
    ev = pd.concat(rows, ignore_index=True)
    kinds = {k for k, _, _ in DART_KINDS.values()}
    ev = ev[ev["source_event_kind"].isin(kinds)].copy()

    def parse(js: str) -> tuple[str | None, bool]:
        p = json.loads(js)
        code = (p.get("report") or {}).get("stock_code") or None
        third = any("제3자" in str(d.get("ic_mthn") or "") for d in (p.get("detail") or []))
        return code, third

    parsed = ev["payload_json"].map(parse)
    ev["code"] = parsed.map(lambda x: x[0])
    ev["third"] = parsed.map(lambda x: x[1])
    ev["avail"] = pd.to_datetime(ev["available_date"]).dt.strftime("%Y%m%d").astype(int)
    return ev.dropna(subset=["code"])[["source_event_kind", "code", "third", "avail"]]


def build() -> None:
    feats = pd.read_parquet(OUT / "features_KR.parquet")
    feats = feats[feats["T"] >= mm.FIRST_T].reset_index(drop=True)
    pool = feats[pool_rows(feats).to_numpy()].reset_index(drop=True)
    del feats
    log(f"후보 풀 {len(pool):,} 종목-세션 · 종목 {pool['instrument'].nunique():,}")
    ids = afs.common_filter("KR", afs.lake_instruments("KR"))
    p = afs.read_panel("KR", ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    sessions = p["close"].index
    days = sessions.strftime("%Y%m%d").astype(int).to_numpy()
    day_idx = {int(d): i for i, d in enumerate(days)}
    cols = list(p["close"].columns)
    col_idx = {s: j for j, s in enumerate(cols)}
    o, h, lo, c, tv, seg = (p[k].to_numpy(np.float64) for k in ("open", "high", "low", "close", "turnover", "seg"))
    del p
    lim = np.where(sessions >= mf.KR_LIMIT_30_FROM, 1.30, 1.15)
    n_s, n_c = c.shape
    prev = np.vstack([np.full((1, n_c), np.nan), c[:-1]])
    same1 = np.vstack([np.zeros((1, n_c), bool), seg[1:] == seg[:-1]])
    with np.errstate(invalid="ignore", divide="ignore"):
        ul = (c / prev >= (lim[:, None] - mf.LIMIT_TOL)) & same1
    # ---- 시장 체온
    cdf = pd.DataFrame(c)
    tv20 = pd.DataFrame(tv).rolling(20, min_periods=18).mean().to_numpy()
    ma20 = cdf.rolling(20, min_periods=18).mean().to_numpy()
    ret20 = (cdf / cdf.shift(20) - 1).to_numpy()
    liquid = (tv20 >= afs.MIN_TURNOVER["KR"]) & (c >= afs.MIN_PRICE["KR"])
    with np.errstate(invalid="ignore"):
        breadth = np.where(liquid, c > ma20, np.nan)
    mkt = pd.DataFrame({
        "T": days, "mkt_breadth20": np.nanmean(breadth, axis=1),
        "mkt_ret20_med": np.nanmedian(np.where(liquid, ret20, np.nan), axis=1),
        "mkt_ul_1": ul.sum(axis=1).astype(float),
    })
    mkt["mkt_ul_5"] = mkt["mkt_ul_1"].rolling(5, min_periods=5).sum()
    pool = pool.merge(mkt, on="T", how="left")
    log("시장 체온 완료")
    # ---- 업종 동반
    smap = sector_map()
    sec_of = np.array([smap.get(s) for s in cols], dtype=object)
    ul5 = pd.DataFrame(ul.astype(np.float32)).rolling(5, min_periods=5).sum().to_numpy()
    ret5 = (cdf / cdf.shift(5) - 1).to_numpy()
    sec_ul = {}
    for sec in {s for s in sec_of if s}:
        js = np.nonzero(sec_of == sec)[0]
        sec_ul[sec] = (js, np.nansum(ul5[:, js], axis=1))
    rt, rj = pool["T"].map(day_idx).to_numpy(), pool["instrument"].map(col_idx).to_numpy()
    s_ul = np.full(len(pool), np.nan)
    s_ret = np.full(len(pool), np.nan)
    for k in range(len(pool)):
        sec = sec_of[rj[k]]
        if not sec:
            continue
        js, tot = sec_ul[sec]
        t, j = rt[k], rj[k]
        own = ul5[t, j] if not np.isnan(ul5[t, j]) else 0.0
        s_ul[k] = tot[t] - own
        peers = ret5[t, js[js != j]]
        peers = peers[~np.isnan(peers)]
        if len(peers):
            s_ret[k] = np.median(peers)
    pool["sec_ul_5"], pool["sec_ret5_med"] = s_ul, s_ret
    kq = kosdaq_set()
    pool["is_kosdaq"] = pool["instrument"].isin(kq).astype(float)
    log("업종 동반 완료")
    # ---- DART 주요사항
    ev = dart_events()
    ev["sidx"] = np.searchsorted(days, ev["avail"].to_numpy())  # 이용 가능일 이후 첫 세션
    for name, (kind, win, third) in DART_KINDS.items():
        sub = ev[(ev["source_event_kind"] == kind) & (ev["third"] if third else True)]
        by = {code: np.sort(g["sidx"].to_numpy()) for code, g in sub.groupby("code")}
        vals = np.zeros(len(pool))
        for k, (inst, t) in enumerate(zip(pool["instrument"].to_numpy(), rt, strict=True)):
            arr = by.get(inst)
            if arr is not None:
                i = np.searchsorted(arr, t, side="right")  # sidx ≤ t
                vals[k] = float(i > 0 and arr[i - 1] > t - win)
        vals[pool["T"].to_numpy() < DART_FROM] = np.nan
        pool[name] = vals
        log(f"  {name}: 사건 {len(sub):,} · 풀 안 1 = {int(np.nansum(vals)):,}")
    # ---- 방향 라벨
    e = rt + 1
    ok = e + HORIZON - 1 < n_s
    ee = np.where(ok, e, 0)
    entry = o[ee, rj]
    with np.errstate(invalid="ignore", divide="ignore"):
        unbuy = entry / c[rt, rj] >= (lim[ee] - mf.LIMIT_TOL)
    first_up = np.full(len(pool), HORIZON + 1)
    first_dn = np.full(len(pool), HORIZON + 1)
    seg_ok = ok.copy()
    for k in range(HORIZON):
        tk = np.where(ok, e + k, 0)
        seg_ok &= seg[tk, rj] == seg[rt, rj]
        with np.errstate(invalid="ignore"):
            hu = (h[tk, rj] >= UP * entry) & (first_up > HORIZON)
            hd = (lo[tk, rj] <= DN * entry) & (first_dn > HORIZON)
        first_up[hu] = k
        first_dn[hd] = k
    last = c[np.where(ok, e + HORIZON - 1, 0), rj]
    up_first = first_up < first_dn  # 같은 날이면 아래
    dn_first = (first_dn <= HORIZON) & ~up_first
    payoff = np.where(up_first, UP - 1, np.where(dn_first, DN - 1, last / entry - 1)) - afs.COST
    valid = ok & seg_ok & ~unbuy & np.isfinite(entry) & np.isfinite(last)
    pool[LABEL] = pd.array(np.where(valid, up_first, False), dtype="boolean")
    pool.loc[~valid, LABEL] = pd.NA
    pool["PAYOFF"] = np.where(valid, payoff, np.nan)
    pool["DN_FIRST"] = np.where(valid, dn_first.astype(float), np.nan)
    path = OUT / "pool_KR.parquet"
    pool.to_parquet(path, index=False, compression="zstd")
    v = pool[LABEL].dropna().astype(bool)
    log(f"→ {path} ({len(pool):,} 행, 라벨 {len(v):,} · FP_UP {v.mean():.3f} · 아래 먼저 {np.nanmean(pool['DN_FIRST']):.3f}"
        f" · PAYOFF 평균 {np.nanmean(pool['PAYOFF']):+.4f})")


# ---------------------------------------------------------------- search

VARIANT = ""  # "flow" = 사전등록 §11 — pool_KR_flow.parquet, 산출물 direction_*_KR_flow


def sfx() -> str:
    return f"_{VARIANT}" if VARIANT else ""


def feature_names(df: pd.DataFrame) -> list[str]:
    skip = {"instrument", "T", LABEL, "PAYOFF", "DN_FIRST", *mf.LABELS}
    return [c for c in df.columns if c not in skip and not c.startswith("fwd_")]


def conditions(disc: pd.DataFrame, names: list[str]) -> list[dict]:
    out = []
    for f in names:
        if f in mf.COUNT_FEATURES or f in COUNTS:
            for k in (1, 2, 3):
                out.append({"feature": f, "op": ">=", "thr": float(k)})
        elif f in mf.BINARY_FEATURES or f in BINARY:
            out.append({"feature": f, "op": ">=", "thr": 1.0})
            if f in ("is_kosdaq",):
                out.append({"feature": f, "op": "<=", "thr": 0.0})
        else:
            q = disc[f].quantile([0.1, 0.2, 0.8, 0.9])
            out += [{"feature": f, "op": "<=", "thr": float(q[0.1])}, {"feature": f, "op": "<=", "thr": float(q[0.2])},
                    {"feature": f, "op": ">=", "thr": float(q[0.8])}, {"feature": f, "op": ">=", "thr": float(q[0.9])}]
    seen, uniq = set(), []
    for c in out:
        c["name"] = f"{c['feature']}{c['op']}{c['thr']:.4g}"
        if c["name"] not in seen:
            seen.add(c["name"])
            uniq.append(c)
    return uniq


def evaluate(df: pd.DataFrame, m: np.ndarray) -> dict:
    y, k = mf.label_arrays(df, LABEL)
    s = mf.stats(m, y, k)
    pay = df["PAYOFF"].to_numpy()
    mm_ = m & k
    s["payoff"] = float(np.nanmean(pay[mm_])) if mm_.any() else np.nan
    s["dn_first"] = float(np.nanmean(df["DN_FIRST"].to_numpy()[mm_])) if mm_.any() else np.nan
    return s


def split(df: pd.DataFrame, lo: int, hi: int) -> pd.DataFrame:
    return df[(df["T"] >= lo) & (df["T"] <= hi)].reset_index(drop=True)


def search() -> None:
    pool = pd.read_parquet(OUT / f"pool_KR{sfx()}.parquet")
    names = feature_names(pool)
    disc, val = split(pool, *mf.DISCOVER), split(pool, *mf.VALIDATE)
    conds = conditions(disc, names)
    log(f"탐색 {len(disc):,} · 검증 {len(val):,} · 특성 {len(names)} · 단일 조건 {len(conds)}")
    md = {c["name"]: mf.mask(disc, c) for c in conds}
    singles = pd.DataFrame([{"rule": c["name"], "k": 1, "parts": (c["name"],), **evaluate(disc, md[c["name"]])}
                            for c in conds]).sort_values("lift", ascending=False)
    feat_of = {c["name"]: c["feature"] for c in conds}
    top = [r.rule for r in singles.itertuples() if r.events >= D_MIN_EVENTS][:PAIR_POOL]
    pairs = [{"rule": f"{a} & {b}", "k": 2, "parts": (a, b), **evaluate(disc, md[a] & md[b])}
             for a, b in itertools.combinations(top, 2) if feat_of[a] != feat_of[b]]
    allr = pd.concat([singles, pd.DataFrame(pairs)], ignore_index=True)
    n_trials = len(allr)
    cand = allr[(allr["events"] >= D_MIN_EVENTS) & (allr["lift"] >= D_MIN_LIFT) & (allr["z"] >= D_MIN_Z)]
    log(f"시험 수 N={n_trials} · 탐색 합격 {len(cand)}")
    cmap = {c["name"]: c for c in conds}
    base_v = evaluate(val, np.ones(len(val), bool))
    rows = []
    for r in cand.itertuples():
        m = np.logical_and.reduce([mf.mask(val, cmap[p]) for p in r.parts])
        v = evaluate(val, m)
        rows.append({"rule": r.rule, "k": r.k, "d_n": r.n, "d_lift": r.lift, "d_payoff": r.payoff, "d_z": r.z,
                     **{f"v_{key}": v[key] for key in ("n", "events", "precision", "lift", "z", "payoff", "dn_first")}})
    res = pd.DataFrame(rows)
    if len(res):
        res["pass"] = ((res["v_n"] >= V_MIN_N) & (res["v_lift"] >= V_MIN_LIFT) & (res["v_payoff"] > 0)
                       & (res["v_payoff"] > base_v["payoff"]))
        res = res.sort_values("v_payoff", ascending=False)
    singles.drop(columns="parts").to_csv(OUT / f"direction_singles_KR{sfx()}.csv", index=False)
    res.to_csv(OUT / f"direction_search_KR{sfx()}.csv", index=False)
    (OUT / f"direction_search_KR{sfx()}.meta.json").write_text(json.dumps(
        {"n_trials": n_trials, "n_discover_pass": len(cand), "n_validate_pass": int(res["pass"].sum()) if len(res) else 0,
         "base_validate": base_v, "base_discover": evaluate(disc, np.ones(len(disc), bool)), "conditions": conds},
        ensure_ascii=False, indent=1, default=float), encoding="utf-8")
    log(f"후보 풀 기준(검증): FP_UP {base_v['precision']:.3f} · PAYOFF {base_v['payoff']:+.4f} · 아래 먼저 {base_v['dn_first']:.3f}")
    log(f"검증 합격 {int(res['pass'].sum()) if len(res) else 0} → {OUT / f'direction_search_KR{sfx()}.csv'}")


def holdout() -> None:
    res = pd.read_csv(OUT / f"direction_search_KR{sfx()}.csv")
    meta = json.loads((OUT / f"direction_search_KR{sfx()}.meta.json").read_text(encoding="utf-8"))
    passed = res[res["pass"]].copy()
    if passed.empty:
        log("검증 합격 조건이 없다 — 홀드아웃을 열지 않는다.")
        return
    passed["feature_set"] = passed["rule"].map(lambda r: "+".join(sorted(mm.rule_features(r))))
    reps = passed.sort_values("v_n", ascending=False).drop_duplicates("feature_set")
    cmap = {c["name"]: c for c in meta["conditions"]}
    pool = pd.read_parquet(OUT / f"pool_KR{sfx()}.parquet")
    ho = pool[pool["T"] >= mf.HOLDOUT_FROM].reset_index(drop=True)
    base = evaluate(ho, np.ones(len(ho), bool))
    rows = []
    for r in reps.itertuples():
        m = np.logical_and.reduce([mf.mask(ho, cmap[p]) for p in r.rule.split(" & ")])
        h = evaluate(ho, m)
        rows.append({"rule": r.rule, "v_lift": r.v_lift, "v_payoff": r.v_payoff,
                     **{f"h_{key}": h[key] for key in ("n", "events", "precision", "lift", "z", "payoff", "dn_first")},
                     "h_pass": (h["lift"] >= H_MIN_LIFT) and (h["payoff"] > 0)})
    out = pd.DataFrame(rows)
    out.to_csv(OUT / f"direction_holdout_KR{sfx()}.csv", index=False)
    log(f"홀드아웃 후보 풀 기준: FP_UP {base['precision']:.3f} · PAYOFF {base['payoff']:+.4f}")
    log(f"홀드아웃 대표 {len(out)} · 합격 {int(out['h_pass'].sum())}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("build", "search", "holdout"))
    ap.add_argument("--variant", choices=("", "flow"), default="", help="flow = §11 수급 특성 포함(search·holdout)")
    a = ap.parse_args()
    global VARIANT
    VARIANT = a.variant
    {"build": build, "search": search, "holdout": holdout}[a.step]()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
