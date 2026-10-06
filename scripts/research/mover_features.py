"""STR-29 ① 급등 전조 탐색 — 결정 시점 가격·거래대금 특성으로 "곧 터질 종목" 조건을 찾는다(트랙 A).

사전등록: docs/research/2026-10-06-mover-precursors/PREREGISTRATION.md. 특성·기간 분할·탐색 공간·합격 기준은 그 문서가
정한다. 이 스크립트는 그 문서를 구현할 뿐이며 바꾸지 않는다.

    .venv/Scripts/python.exe scripts/research/mover_features.py build    --market KR   # 특성 + MEA-17 라벨 → Parquet
    .venv/Scripts/python.exe scripts/research/mover_features.py search   --market KR   # 탐색·검증 구간만(홀드아웃 미계산)
    .venv/Scripts/python.exe scripts/research/mover_features.py buyability --market KR # §8-1 합격 조건의 매수 가능성(측정만)
    .venv/Scripts/python.exe scripts/research/mover_features.py holdout  --market KR   # §8-3 계열 대표만, 홀드아웃 1회
    (--pop fresh = §8-2 최근 60세션 상한가 마감 0 인 모집단, 산출물 이름 <market>_fresh)

* 특성은 결정 세션 T 의 종가까지만 쓴다(T 행 = T 까지의 봉). 라벨 = `mover_labels.py`(T+1 부터).
* 모집단 = MEA-17 기준선과 같다: 보통주, 종가 ≥ 1,000원, 20세션 평균 거래대금 ≥ 10억 원(라벨 원장의 값).
* 창이 단절(cut)을 건너면 그 특성은 결측이다(0 아님). 결측 특성은 그 조건에서 "해당 없음"으로 빠진다.

산출물 = data/research/mover-precursors-2026-10-06/ (git 밖).
"""

from __future__ import annotations

import argparse
import itertools
import json
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

LABELS_DIR = REPO / "data" / "research" / "mover-labels-2026-10-06"
OUT = REPO / "data" / "research" / "mover-precursors-2026-10-06"
KR_LIMIT_30_FROM = pd.Timestamp("2015-06-15")
LIMIT_TOL = 0.01
LABELS = ("UL_W1", "UP30_W1", "UP50_W1")
PRIMARY = "UL_W1"
DISCOVER = (20110101, 20211231)
VALIDATE = (20220101, 20240930)
HOLDOUT_FROM = 20241001
#: 횟수형 특성 — 분위 대신 고정 문턱(≥1·≥2·≥3).
COUNT_FEATURES = ("ul_cnt_20", "ul_cnt_60", "ul_cnt_250", "up15_cnt_60", "ulfail_cnt_20", "wick_acc_20", "gapup_cnt_20")
BINARY_FEATURES = ("ma_stack",)
# 합격 기준(사전등록 §6)
MIN_DISCOVER_EVENTS = 100
MIN_DISCOVER_Z = 4.5
MIN_DISCOVER_LIFT = 3.0
MIN_VALIDATE_N = 2000
MIN_VALIDATE_LIFT = 2.5
MIN_VALIDATE_YEAR_LIFT = 1.5
HOLDOUT_MIN_LIFT = 2.0
HOLDOUT_MIN_Z = 2.0
PAIR_POOL = 60  # 단일 조건 상위 몇 개로 쌍을 만드나
TRIPLE_POOL = 50  # 상위 몇 개 쌍에 세 번째 조건을 붙이나


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


# ---------------------------------------------------------------- build

def chunk_features(p: dict[str, pd.DataFrame]) -> dict[str, pd.DataFrame]:
    c, h, lo, o, tv, seg = p["close"], p["high"], p["low"], p["open"], p["turnover"], p["seg"]
    sessions = c.index

    def ok(n: int) -> pd.DataFrame:  # T-n..T 가 한 세그먼트
        return seg.eq(seg.shift(n))

    def cnt(x: pd.DataFrame, n: int) -> pd.DataFrame:
        return x.astype(np.float32).fillna(0).rolling(n, min_periods=n).sum().where(ok(n - 1) & c.notna())

    def mean(x: pd.DataFrame, n: int) -> pd.DataFrame:
        return x.rolling(n, min_periods=int(n * 0.9)).mean().where(ok(n - 1))

    prev = c.shift(1)
    ok1 = ok(1)
    r1 = (c / prev - 1).where(ok1)
    lim = pd.Series(np.where(sessions >= KR_LIMIT_30_FROM, 1.30, 1.15), index=sessions)
    ul_day = (c / prev).ge(lim - LIMIT_TOL, axis=0) & ok1
    touch = (h / prev).ge(lim - LIMIT_TOL, axis=0) & ok1
    f: dict[str, pd.DataFrame] = {}
    # 상한가·급등 이력 — "한 번 터진 종목이 또 터진다"(C6 2.3~2.5배)의 확장
    f["ul_cnt_20"], f["ul_cnt_60"], f["ul_cnt_250"] = cnt(ul_day, 20), cnt(ul_day, 60), cnt(ul_day, 250)
    f["up15_cnt_60"] = cnt(r1 >= 0.15, 60)
    f["ulfail_cnt_20"] = cnt(touch & ~ul_day, 20)
    pos = np.arange(len(sessions), dtype=np.float32)[:, None]
    last = pd.DataFrame(np.where(ul_day.to_numpy(), pos, np.nan), index=sessions, columns=c.columns)
    seg_at_last = seg.where(ul_day).ffill()
    ds = pd.DataFrame(pos - last.ffill().to_numpy(), index=sessions, columns=c.columns)
    f["days_since_ul"] = ds.where(seg_at_last.eq(seg)).fillna(999.0).where(c.notna())
    f["maxr1_20"] = r1.rolling(20, min_periods=18).max().where(ok(19))
    # 수익률·위치
    for n in (5, 20, 60, 120):
        f[f"ret{n}"] = (c / c.shift(n) - 1).where(ok(n))
    f["dd_h20"] = (c / h.rolling(20, min_periods=18).max() - 1).where(ok(19))
    f["dd_h60"] = (c / h.rolling(60, min_periods=54).max() - 1).where(ok(59))
    f["pos_h250"] = (c / h.rolling(250, min_periods=200).max()).where(ok(249))
    f["pos_l250"] = (c / lo.rolling(250, min_periods=200).min()).where(ok(249))
    ma5, ma20, ma60 = mean(c, 5), mean(c, 20), mean(c, 60)
    f["ma20r"], f["ma60r"] = c / ma20 - 1, c / ma60 - 1
    f["ma_stack"] = ((ma5 > ma20) & (ma20 > ma60)).astype(np.float32).where(ma60.notna())
    # 매집 흔적(가격·거래대금 대용) — 자금 흐름(CMF)·부호 거래대금(OBV 비율)·거래 마름·거래 폭발
    rng = h - lo
    mfm = (((c - lo) - (h - c)) / rng).where(rng > 0, 0.0)
    for n in (20, 60):
        tvs = tv.rolling(n, min_periods=int(n * 0.9)).sum()
        f[f"cmf{n}"] = ((mfm * tv).rolling(n, min_periods=int(n * 0.9)).sum() / tvs).where(ok(n - 1))
        f[f"obv{n}"] = ((np.sign(r1) * tv).rolling(n, min_periods=int(n * 0.9)).sum() / tvs).where(ok(n - 1))
    tv20 = mean(tv, 20)
    f["tv5_60"] = mean(tv, 5) / mean(tv, 60)
    f["tv20_120"] = tv20 / mean(tv, 120)
    f["tv_spike20"] = (tv.rolling(20, min_periods=18).max() / tv.rolling(120, min_periods=108).median()).where(ok(119))
    f["tv1_20"] = (tv / tv.shift(1).rolling(20, min_periods=18).mean()).where(ok(20))
    clv = ((c - lo) / rng).where(rng > 0, 0.5)
    f["clv"], f["clv5"] = clv, mean(clv, 5)
    tr = pd.concat([rng, (h - prev).abs(), (lo - prev).abs()]).groupby(level=0).max().reindex(sessions) / c
    f["atr20"] = mean(tr, 20)
    f["atr10_60"] = mean(tr, 10) / mean(tr, 60)
    f["range20"] = ((h.rolling(20, min_periods=18).max() - lo.rolling(20, min_periods=18).min()) / c).where(ok(19))
    f["range60"] = ((h.rolling(60, min_periods=54).max() - lo.rolling(60, min_periods=54).min()) / c).where(ok(59))
    body = (c - o).abs()
    lw = np.minimum(o, c) - lo
    tv_prev20 = tv.shift(1).rolling(20, min_periods=18).mean()
    f["wick_acc_20"] = cnt((lw >= 2 * body) & (lw / c >= 0.03) & (tv >= 2 * tv_prev20), 20)
    f["gapup_cnt_20"] = cnt((o / prev >= 1.03) & ok1, 20)
    f["up_days_20"] = cnt(r1 > 0, 20) / 20
    f["log_close"] = np.log(c)
    f["log_tv20"] = np.log(tv20)
    f["_tv20"], f["_tv20_lag20"] = tv20, tv20.shift(20).where(ok(20))
    # 사전등록 §8-1 결과 열(특성 아님): 진입 = T+1 시가, T+1..T+5 가 한 세그먼트일 때만.
    fwd_ok = seg.eq(seg.shift(-5))
    open1 = o.shift(-1)
    f["fwd_unbuyable"] = (open1 / c).ge(lim.shift(-1) - LIMIT_TOL, axis=0).astype(np.float32).where(fwd_ok & open1.notna())
    f["fwd_close5"] = (c.shift(-5) / open1).where(fwd_ok)
    f["fwd_maxh5"] = (h[::-1].rolling(5, min_periods=5).max()[::-1].shift(-1) / open1).where(fwd_ok)
    return f


def build(market: str) -> Path:
    if market != "KR":
        raise SystemExit("트랙 A 는 국장부터(사전등록 §1). 미장은 생존 편향 표기와 함께 별도 실행.")
    lab = pd.read_parquet(LABELS_DIR / f"labels_{market}.parquet")
    lab = lab[(lab["turnover20"] >= afs.MIN_TURNOVER[market]) & (lab["close"] >= afs.MIN_PRICE[market])]
    lab = lab[["instrument", "T", *LABELS]]
    log(f"모집단(유동) {len(lab):,} 종목-세션")
    ids = sorted(lab["instrument"].unique())
    end = pd.Timestamp.today().strftime("%Y-%m-%d")
    parts: list[pd.DataFrame] = []
    step = 500
    for at in range(0, len(ids), step):
        part = ids[at: at + step]
        p = afs.read_panel(market, part, end)
        f = chunk_features(p)
        days = p["close"].index.strftime("%Y%m%d").astype(int).values
        n_s, n_c = p["close"].shape
        long = pd.DataFrame({
            "instrument": np.repeat(np.asarray(part, dtype=object)[None, :], n_s, axis=0).ravel(),
            "T": np.repeat(days, n_c),
            **{k: v.to_numpy(np.float32).ravel() for k, v in f.items()},
        })  # fmt: skip
        long = long.merge(lab[lab["instrument"].isin(part)], on=["instrument", "T"], how="inner")
        parts.append(long)
        log(f"  features {min(at + step, len(ids))}/{len(ids)} → {len(long):,} rows")
        del p, f
    df = pd.concat(parts, ignore_index=True)
    # 단면 특성(같은 세션 안 백분위)
    g = df.groupby("T")
    df["rs20"] = g["ret20"].rank(pct=True).astype(np.float32)
    df["rs60"] = g["ret60"].rank(pct=True).astype(np.float32)
    df["tv_rank_jump"] = (g["_tv20"].rank(pct=True) - g["_tv20_lag20"].rank(pct=True)).astype(np.float32)
    df = df.drop(columns=["_tv20", "_tv20_lag20"])
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / f"features_{market}.parquet"
    df.to_parquet(path, index=False, compression="zstd")
    log(f"{len(df):,} rows × {df.shape[1]} cols → {path}")
    return path


# ---------------------------------------------------------------- search

def feature_names(df: pd.DataFrame) -> list[str]:
    return [c for c in df.columns if c not in ("instrument", "T", *LABELS) and not c.startswith("fwd_")]


def conditions(disc: pd.DataFrame, names: list[str]) -> list[dict]:
    """사전등록 §4: 특성마다 꼬리 조건. 문턱은 탐색 구간 분포에서만 정한다."""
    out = []
    for f in names:
        if f in COUNT_FEATURES:
            for k in (1, 2, 3):
                out.append({"feature": f, "op": ">=", "thr": float(k)})
        elif f in BINARY_FEATURES:
            out.append({"feature": f, "op": ">=", "thr": 1.0})
        else:
            q = disc[f].quantile([0.1, 0.2, 0.8, 0.9])
            out += [{"feature": f, "op": "<=", "thr": float(q[0.1])}, {"feature": f, "op": "<=", "thr": float(q[0.2])},
                    {"feature": f, "op": ">=", "thr": float(q[0.8])}, {"feature": f, "op": ">=", "thr": float(q[0.9])}]
    for c in out:
        c["name"] = f"{c['feature']}{c['op']}{c['thr']:.4g}"
    return out


def mask(df: pd.DataFrame, c: dict) -> np.ndarray:
    v = df[c["feature"]].to_numpy()
    return (v >= c["thr"]) if c["op"] == ">=" else (v <= c["thr"])


def stats(m: np.ndarray, y: np.ndarray, known: np.ndarray) -> dict:
    m = m & known
    n, total = int(m.sum()), int(known.sum())
    ev_all = int(y[known].sum())
    tp = int((m & y).sum())
    base = ev_all / total if total else np.nan
    prec = tp / n if n else np.nan
    z = (tp - n * base) / np.sqrt(n * base * (1 - base)) if n and 0 < base < 1 else np.nan
    return {"n": n, "events": tp, "precision": prec, "recall": tp / ev_all if ev_all else np.nan,
            "lift": prec / base if n and base else np.nan, "z": z}


def label_arrays(df: pd.DataFrame, label: str) -> tuple[np.ndarray, np.ndarray]:
    s = df[label]
    known = s.notna().to_numpy()
    return s.fillna(False).astype(bool).to_numpy(), known


def population(df: pd.DataFrame, pop: str) -> pd.DataFrame:
    """사전등록 §2 모집단(`all`) 또는 §8-2 처음 터지는 종목(`fresh` = 최근 60세션 상한가 마감 0)."""
    return df if pop == "all" else df[df["ul_cnt_60"] == 0].reset_index(drop=True)


VARIANT = ""  # "flow" = 사전등록 §11 수급 특성이 붙은 features_<market>_flow.parquet


def tag(market: str, pop: str) -> str:
    base = market if pop == "all" else f"{market}_{pop}"
    return f"{base}_{VARIANT}" if VARIANT else base


def features_file(market: str) -> Path:
    return OUT / (f"features_{market}_{VARIANT}.parquet" if VARIANT else f"features_{market}.parquet")


def search(market: str, pop: str = "all") -> None:
    df = pd.read_parquet(features_file(market))
    names = feature_names(df)
    disc = df[(df["T"] >= DISCOVER[0]) & (df["T"] <= DISCOVER[1])].reset_index(drop=True)
    val = df[(df["T"] >= VALIDATE[0]) & (df["T"] <= VALIDATE[1])].reset_index(drop=True)
    del df
    full_base = {}
    for label in LABELS:
        y, k = label_arrays(val, label)
        full_base[label] = y[k].mean()
    disc, val = population(disc, pop), population(val, pop)
    log(f"[{pop}] 탐색 {len(disc):,} · 검증 {len(val):,} 종목-세션 · 특성 {len(names)}")
    conds = conditions(disc, names)
    yd, kd = label_arrays(disc, PRIMARY)
    md = {c["name"]: mask(disc, c) for c in conds}
    singles = [{"rule": c["name"], "k": 1, **stats(md[c["name"]], yd, kd)} for c in conds]
    single_df = pd.DataFrame(singles).sort_values("lift", ascending=False)
    log(f"단일 조건 {len(conds)}개")
    # 쌍: 단일 조건 상위 PAIR_POOL(서로 다른 특성)
    pool = [r for r in single_df.itertuples() if r.events >= MIN_DISCOVER_EVENTS][:PAIR_POOL]
    feat_of = {c["name"]: c["feature"] for c in conds}
    pairs = []
    for a, b in itertools.combinations([r.rule for r in pool], 2):
        if feat_of[a] == feat_of[b]:
            continue
        pairs.append({"rule": f"{a} & {b}", "k": 2, "parts": (a, b), **stats(md[a] & md[b], yd, kd)})
    pair_df = pd.DataFrame(pairs).sort_values("lift", ascending=False)
    log(f"쌍 {len(pairs)}개")
    top_pairs = pair_df[pair_df["events"] >= MIN_DISCOVER_EVENTS].head(TRIPLE_POOL)
    triples, seen = [], set()
    for r in top_pairs.itertuples():
        a, b = r.parts
        for c in [x.rule for x in pool]:
            if feat_of[c] in (feat_of[a], feat_of[b]):
                continue
            key = frozenset((a, b, c))
            if key in seen:
                continue
            seen.add(key)
            triples.append({"rule": " & ".join(sorted(key)), "k": 3, "parts": tuple(sorted(key)),
                            **stats(md[a] & md[b] & md[c], yd, kd)})
    tri_df = pd.DataFrame(triples)
    log(f"셋 {len(triples)}개")
    single_df["parts"] = single_df["rule"].map(lambda s: (s,))
    allr = pd.concat([single_df, pair_df, tri_df], ignore_index=True)
    n_trials = len(allr)
    # 탐색 합격
    cand = allr[(allr["events"] >= MIN_DISCOVER_EVENTS) & (allr["z"] >= MIN_DISCOVER_Z)
                & (allr["lift"] >= MIN_DISCOVER_LIFT)].copy()
    log(f"시험 수 N={n_trials} · 탐색 합격 {len(cand)}")
    # 검증 구간: 합격 후보만
    cmap = {c["name"]: c for c in conds}
    mv_cache: dict[str, np.ndarray] = {}

    def mv(name: str) -> np.ndarray:
        if name not in mv_cache:
            mv_cache[name] = mask(val, cmap[name])
        return mv_cache[name]

    years = sorted(set(val["T"] // 10000))
    rows = []
    for r in cand.itertuples():
        m = np.logical_and.reduce([mv(p) for p in r.parts])
        row = {"rule": r.rule, "k": r.k, "d_n": r.n, "d_events": r.events, "d_precision": r.precision,
               "d_recall": r.recall, "d_lift": r.lift, "d_z": r.z}
        for label in LABELS:
            y, k = label_arrays(val, label)
            s = stats(m, y, k)
            row.update({f"v_{label}_{key}": s[key] for key in ("n", "events", "precision", "recall", "lift", "z")})
            row[f"v_{label}_lift_fullbase"] = s["precision"] / full_base[label] if s["n"] else np.nan
        y, k = label_arrays(val, PRIMARY)
        yr = val["T"].to_numpy() // 10000
        ylifts = [stats(m & (yr == yy), y, k & (yr == yy))["lift"] for yy in years]
        row["v_year_lifts"] = json.dumps({int(yy): round(float(v), 2) for yy, v in zip(years, ylifts, strict=True)})
        row["v_min_year_lift"] = float(np.nanmin(ylifts)) if len(ylifts) else np.nan
        row["v_hits_per_session"] = int(m.sum()) / val["T"].nunique()
        rows.append(row)
    res = pd.DataFrame(rows)
    if len(res):
        res["pass"] = ((res[f"v_{PRIMARY}_n"] >= MIN_VALIDATE_N) & (res[f"v_{PRIMARY}_lift"] >= MIN_VALIDATE_LIFT)
                       & (res["v_min_year_lift"] >= MIN_VALIDATE_YEAR_LIFT))
        res = res.sort_values([f"v_{PRIMARY}_lift"], ascending=False)
    res.attrs["n_trials"] = n_trials
    t = tag(market, pop)
    single_df.to_csv(OUT / f"singles_{t}.csv", index=False)
    res.to_csv(OUT / f"search_{t}.csv", index=False)
    (OUT / f"search_{t}.meta.json").write_text(json.dumps(
        {"n_trials": n_trials, "n_discover_pass": len(cand), "n_validate_pass": int(res["pass"].sum()) if len(res) else 0,
         "conditions": conds, "discover": DISCOVER, "validate": VALIDATE}, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"검증 합격 {int(res['pass'].sum()) if len(res) else 0} → {OUT / f'search_{t}.csv'}")
    validate_reference(market, val, t)


def validate_reference(market: str, val: pd.DataFrame, t: str) -> None:
    """비교 기준: 검증 구간 중 scan-setups 출력이 있는 세션(2023-08-16~)의 C6·러너 2검색식, 같은 모집단."""
    scan = pd.read_parquet(LABELS_DIR / f"scan_{market}.parquet", columns=["as_of", "instrument", "setup"])
    mem = pd.read_parquet(LABELS_DIR / f"scan_{market}.members.parquet", columns=["as_of", "instrument", "baseline"])
    for d in (scan, mem):
        d["T"] = (pd.Timestamp("1970-01-01") + pd.to_timedelta(d["as_of"], unit="D")).dt.strftime("%Y%m%d").astype(int)
    sub = val[val["T"] >= int(mem["T"].min())].reset_index(drop=True)
    key = pd.MultiIndex.from_frame(sub[["instrument", "T"]])
    groups = {"C6_SURGE_PULLBACK": scan[scan["setup"] == "C6_SURGE_PULLBACK"],
              "A8_STAGE2_WEEKLY": scan[scan["setup"] == "A8_STAGE2_WEEKLY"],
              "runner_baseline": mem[mem["baseline"].astype(bool)]}
    out = []
    for g, hits in groups.items():
        m = key.isin(pd.MultiIndex.from_frame(hits[["instrument", "T"]]))
        for label in LABELS:
            y, k = label_arrays(sub, label)
            out.append({"group": g, "label": label, **stats(m, y, k)})
    ref = pd.DataFrame(out)
    ref.to_csv(OUT / f"reference_{t}.csv", index=False)
    log(f"비교 기준(검증 구간 {sub['T'].min()}~{sub['T'].max()}):\n{ref.to_string(index=False)}")


def representatives(res: pd.DataFrame) -> pd.DataFrame:
    """사전등록 §8-3: 검증 합격 조건을 특성 집합으로 묶고 묶음마다 검증 크기(n)가 가장 큰 조건 하나."""
    passed = res[res["pass"]].copy()
    passed["feature_set"] = passed["rule"].map(
        lambda r: "+".join(sorted({p.split("<=")[0].split(">=")[0] for p in r.split(" & ")})))
    return passed.sort_values(f"v_{PRIMARY}_n", ascending=False).drop_duplicates("feature_set")


def outcome(sub: pd.DataFrame) -> dict:
    """T+1 시가 진입 결과 — 매수 불가 비율·매수 가능 사례의 5세션 총수익(손절·관리 없음)."""
    known = sub["fwd_unbuyable"].notna()
    buy = sub[known & (sub["fwd_unbuyable"] == 0)]
    c5 = buy["fwd_close5"].dropna()
    return {"unbuyable_share": float(sub.loc[known, "fwd_unbuyable"].mean()) if known.any() else np.nan,
            "buy_n": len(c5), "close5_mean": c5.mean() - 1, "close5_median": c5.median() - 1,
            "close5_net_mean": c5.mean() - 1 - afs.COST, "maxh5_median": buy["fwd_maxh5"].median() - 1,
            "buy_ul_w1_precision": float(buy[PRIMARY].dropna().astype(bool).mean())}


def buyability(market: str, pop: str = "all") -> None:
    """사전등록 §8-1: 검증 합격 조건마다 검증 구간에서 측정(선택에 쓰지 않는다)."""
    t = tag(market, pop)
    res = pd.read_csv(OUT / f"search_{t}.csv")
    meta = json.loads((OUT / f"search_{t}.meta.json").read_text(encoding="utf-8"))
    cmap = {c["name"]: c for c in meta["conditions"]}
    df = pd.read_parquet(features_file(market))
    val = population(df[(df["T"] >= VALIDATE[0]) & (df["T"] <= VALIDATE[1])].reset_index(drop=True), pop)
    del df
    rows = []
    for r in res[res["pass"]].itertuples():
        m = np.logical_and.reduce([mask(val, cmap[p]) for p in r.rule.split(" & ")])
        rows.append({"rule": r.rule, "n": int(m.sum()), "v_lift": getattr(r, f"v_{PRIMARY}_lift"), **outcome(val[m])})
    out = pd.DataFrame(rows)
    base = outcome(val)
    log(f"[{pop}] 모집단 전체(검증): {json.dumps({k: round(float(v), 4) for k, v in base.items()})}")
    out.to_csv(OUT / f"buyability_{t}.csv", index=False)
    log(f"[{pop}] 매수 가능성 {len(out)}개 조건 → {OUT / f'buyability_{t}.csv'}")


def holdout(market: str, pop: str = "all") -> None:
    t = tag(market, pop)
    reps = representatives(pd.read_csv(OUT / f"search_{t}.csv"))
    if reps.empty:
        log("검증 합격 조건이 없다 — 홀드아웃을 열지 않는다.")
        return
    meta = json.loads((OUT / f"search_{t}.meta.json").read_text(encoding="utf-8"))
    cmap = {c["name"]: c for c in meta["conditions"]}
    df = pd.read_parquet(features_file(market))
    ho = population(df[df["T"] >= HOLDOUT_FROM].reset_index(drop=True), pop)
    del df
    rows = []
    for r in reps.itertuples():
        m = np.logical_and.reduce([mask(ho, cmap[p]) for p in r.rule.split(" & ")])
        row = {"rule": r.rule, "feature_set": r.feature_set, "v_lift": getattr(r, f"v_{PRIMARY}_lift")}
        for label in LABELS:
            y, k = label_arrays(ho, label)
            s = stats(m, y, k)
            row.update({f"h_{label}_{key}": s[key] for key in ("n", "events", "precision", "recall", "lift", "z")})
        row.update({f"h_{k}": v for k, v in outcome(ho[m]).items()})
        row["h_hits_per_session"] = int(m.sum()) / ho["T"].nunique()
        row["h_pass"] = (row[f"h_{PRIMARY}_lift"] >= HOLDOUT_MIN_LIFT) and (row[f"h_{PRIMARY}_z"] >= HOLDOUT_MIN_Z)
        rows.append(row)
    out = pd.DataFrame(rows)
    out.to_csv(OUT / f"holdout_{t}.csv", index=False)
    log(f"[{pop}] 홀드아웃 {ho['T'].min()}~{ho['T'].max()} · 대표 {len(out)} · 합격 {int(out['h_pass'].sum())}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("build", "search", "buyability", "holdout"))
    ap.add_argument("--market", choices=("KR", "US"), required=True)
    ap.add_argument("--pop", choices=("all", "fresh"), default="all", help="all = §2 모집단, fresh = §8-2")
    ap.add_argument("--variant", choices=("", "flow"), default="", help="flow = §11 수급 특성 포함")
    a = ap.parse_args()
    global VARIANT
    VARIANT = a.variant
    if a.step == "build":
        build(a.market)
    else:
        {"search": search, "buyability": buyability, "holdout": holdout}[a.step](a.market, a.pop)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
