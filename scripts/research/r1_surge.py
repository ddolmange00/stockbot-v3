"""R1 — 급등 전 신호 (사전등록 `docs/research/2026-10-12-r1-r2-surge-watchlist/PREREGISTRATION.md` v1.5).

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\r1_surge.py run [--limit N]

* 모집단: `r_universe.classify`(보통주만), 종목-날 = 상장 60봉 이상 ∧ 종가 ≥ 1,000원.
* 사건(급등 시작일 d): c_d/c_{d−1} ≥ 1.15 또는 max(c_d..c_{d+4})/c_{d−1} ≥ 1.30 이 처음 성립한 날, 같은 종목 다음 사건은 10거래일 뒤부터, 창 안 단절 없음.
* 결과 y(s) = s+1~s+5 안 사건 시작(데이터가 시장 끝에 닿으면 미결 NaN, 상폐로 끝나면 0).
* 신호 G1~G10·K1~K4(사전등록 표), 보조 G9(업종 — 현재 분류, PIT 아님), 층 G11(거래대금 구간).
* 대조 = 같은 날 · ATR% 10분위 · 거래대금 구간 칸의 y 평균(칸 기대값). 우위 = 신호 행의 (y − 칸 평균) 결정일 평균 → 결정월 클러스터 t.
* 산출 `data/research/r1-r2/`: `report_r1.json`, `population_r1.json`. 조정 뷰는 `s1_selection.iter_lanes`(S1 과 같은 호출).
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
import pyarrow.dataset as ds
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402
from scripts.research import r_universe as ru  # noqa: E402
from scripts.research import s1_selection as s1  # noqa: E402

OUT = REPO / "data/research/r1-r2"
SCAN = REPO / "data/research/l2-e1p/scan"
DART = REPO / "data/lake/canonical/events/market=KR/source=dart_ds005"
SECTOR = REPO / "data/state/kis_sector_master.json"
MIN_AGE = 60
DAY_UP, RUN_UP, RUN_N, GAP = 1.15, 1.30, 5, 10
H = 5
EXCLUDED_PAIRS = {("A4_TIGHT_AFTER_MOVE", "T2"), ("E2_FAILED_BREAKDOWN", "T3")}
ZONE_SETUPS = {"B2_FLIP_RETEST", "C4_SUPPORT_ZONE", "D2_CONFLUENCE_ZONE", "D3_DOWNTREND_SUPPORT_LADDER", "D1_BOX_BOTTOM"}
BUCKETS = ((0.0, 1.0e9, 0), (1.0e9, 5.0e9, 1), (5.0e9, math.inf, 2))
BUCKET_NAMES = {0: "LT10", 1: "B10_50", 2: "GE50"}
T_BAR = 3.1  # 본페로니 0.05/19
SIGNALS = ("G1", "G1_A", "G1_B", "G1_C", "G1_D", "G1_E", "G1_F", "G2", "G3", "G4", "G5", "G6", "G7", "G8", "G10",
           "K1", "K2", "K3", "K4")
AUX = ("G9_1", "G9_2")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)


def _commit() -> str:
    import subprocess
    try:
        sha = subprocess.run(["git", "-C", str(REPO), "log", "-1", "--format=%H", "--", "scripts/research/r1_surge.py"],
                             capture_output=True, text=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain", "--", "scripts/research/r1_surge.py",
                                "scripts/research/r_universe.py"], capture_output=True, text=True, check=True).stdout.strip()
        return (sha or "uncommitted") + ("+dirty" if dirty else "")
    except Exception:  # noqa: BLE001
        return "unknown"


# ---------------------------------------------------------------- 종목별 열

def lead(x: np.ndarray, k: int, fill) -> np.ndarray:
    """k 봉 뒤 값(뒤 k 칸 = fill), 길이 그대로 — k 가 길이보다 길어도."""
    out = np.full(len(x), fill, dtype=np.result_type(x, type(fill)))
    if k < len(x):
        out[: len(x) - k] = x[k:]
    return out


def event_starts(c: np.ndarray, seg: np.ndarray, age: np.ndarray) -> np.ndarray:
    """급등 시작일 표지(bool) — 사전등록 R1 사건 정의."""
    n = len(c)
    prev = np.r_[np.nan, c[:-1]]
    same_prev = np.r_[False, seg[1:] == seg[:-1]]
    one = same_prev & (c / prev >= DAY_UP)
    fwd = np.full(n, np.nan)
    for k in range(RUN_N):  # max(c_d .. c_{d+4}) — 같은 세그먼트 안만
        sh = lead(c, k, np.nan)
        sg = lead(seg, k, -1)
        sh = np.where(sg == seg, sh, np.nan)
        fwd = np.fmax(fwd, sh)
    run = same_prev & (fwd / prev >= RUN_UP)
    cand = (one | run) & (age >= MIN_AGE) & (prev >= 1000.0)
    out = np.zeros(n, dtype=bool)
    last = -10**9
    for d in np.flatnonzero(cand):
        if d - last >= GAP:
            out[d] = True
            last = d
    return out


def lane_rows(ln: s1.Lane) -> pd.DataFrame:
    """한 종목의 모집단 종목-날 열(PIT 특징 + y). y 의 미결(시장 끝)은 run 이 `from_end` 로 다시 정한다."""
    c, v = ln.c, ln.v
    n = len(c)
    age = s1.bars_since_cut(ln.seg)
    starts = event_starts(c, ln.seg, np.arange(n))
    # y(s): s+1..s+5 안 시작
    y = np.zeros(n, dtype=float)
    for k in range(1, H + 1):
        y = np.maximum(y, lead(starts.astype(float), k, 0.0))
    v5 = s1.rolling(v, 5, "mean")
    v50 = s1.rolling(v, 50, "mean")
    ret5 = c / np.r_[np.full(5, np.nan), c[:-5]] - 1 if n > 5 else np.full(n, np.nan)
    ret5 = np.where(age >= 5, ret5, np.nan)
    f = ln.feat
    keep = (np.arange(n) >= MIN_AGE) & (c >= 1000.0)
    df = pd.DataFrame({
        "day": ln.days.astype(np.int32), "y": y.astype(np.float32), "start": starts,
        "atrpct": f["atrpct"].astype(np.float32), "turn": f["turn20"].astype(np.float32),
        "ret20": f["F10"].astype(np.float32), "dd252": f["F05"].astype(np.float32),
        "vr": np.where(age >= 50, v5 / np.where(v50 > 0, v50, np.nan), np.nan).astype(np.float32),
        "ret5": ret5.astype(np.float32),
        "close": c.astype(np.float32),  # W1 의 시총 근사층(이른 상장주식수 × 조정 종가)만 읽는다
        "from_end": (n - 1 - np.arange(n)).astype(np.int32),
    })
    return df[keep | starts]


# ---------------------------------------------------------------- 신호 원천

def scan_flags(tickers: set[str]) -> pd.DataFrame:
    """(종목, YYYYMMDD) → G1(아키타입별)·G2·G7 표지와 판정 여부(members)."""
    mem, hits = [], []
    for f in sorted(SCAN.glob("scan_KR_*.parquet")):
        if f.name.endswith(".members.parquet"):
            continue
        want = [("instrument", "in", sorted(tickers))]
        m = pq.read_table(f.with_suffix(".members.parquet"), columns=["as_of", "instrument"], filters=want).to_pandas()
        mem.append(m)
        t = pq.read_table(f, columns=["as_of", "instrument", "setup", "archetype", "timing", "bucket", "close", "entry",
                                      "atr"], filters=want).to_pandas()
        t["tshort"] = t["timing"].str.split("_").str[0]
        t = t[[(s, tm) not in EXCLUDED_PAIRS for s, tm in zip(t["setup"], t["tshort"], strict=True)]]
        t["ready"] = t["bucket"] == "READY"
        t["watch"] = t["bucket"] == "WATCH"
        t["near"] = t["setup"].isin(ZONE_SETUPS) & (t["close"] >= t["entry"]) & (t["close"] - t["entry"] <= 0.5 * t["atr"])
        for a in "ABCDEF":
            t[f"r{a}"] = t["ready"] & t["setup"].str.startswith(a)
        g = t.groupby(["instrument", "as_of"])[["ready", "watch", "near", *[f"r{a}" for a in "ABCDEF"]]].any().reset_index()
        hits.append(g)
        log(f"  scan {f.name}: members {len(m):,} rows {len(t):,}")
    mem_df = pd.concat(mem, ignore_index=True).drop_duplicates()
    mem_df["scanned"] = True
    h = pd.concat(hits, ignore_index=True).groupby(["instrument", "as_of"]).any().reset_index()
    out = mem_df.merge(h, on=["instrument", "as_of"], how="left").fillna(False)
    out["day"] = (pd.to_datetime(out["as_of"], unit="D")).dt.strftime("%Y%m%d").astype(np.int32)
    return out.drop(columns="as_of").rename(columns={"instrument": "ticker"})


def dart_days(id_to_ticker: dict[str, str]) -> pd.DataFrame:
    """DS005 접수 (종목, 접수일 YYYYMMDD) — 가장 최근 세대만."""
    frames = []
    for part in sorted(DART.glob("period=*")):
        cur = part / "CURRENT"
        if not cur.exists():
            continue
        t = ds.dataset(part / f"gen-{cur.read_text().strip()}", format="parquet").to_table(
            columns=["instrument_id", "available_date"]).to_pandas()
        frames.append(t)
    d = pd.concat(frames, ignore_index=True).dropna()
    d["ticker"] = d["instrument_id"].map(id_to_ticker)
    d["day"] = pd.to_datetime(d["available_date"]).dt.strftime("%Y%m%d").astype(np.int32)
    return d.dropna(subset=["ticker"])[["ticker", "day"]].drop_duplicates()


def sectors() -> dict[str, str]:
    m = json.loads(SECTOR.read_text(encoding="utf-8"))["markets"]
    out = {}
    for mk, rows in m.items():
        for code, v in rows.items():
            mid = v[3] if len(v) > 3 and v[3] not in ("0000", "", None) else (v[2] if len(v) > 2 else None)
            if mid:
                out[code] = f"{mk}:{mid}"
    return out


def id_map() -> dict[str, str]:
    frames = []
    for part in sorted(ru.MASTER.glob("period=*")):
        cur = part / "CURRENT"
        if cur.exists():
            frames.append(ds.dataset(part / f"gen-{cur.read_text().strip()}", format="parquet").to_table().to_pandas())
    m = pd.concat(frames, ignore_index=True)
    m = m[(m["provider_id"] == "kis") & (m["namespace"] == "KRX") & (m["record_kind"] == "LISTING")]
    return m.sort_values("valid_from_ns").groupby("instrument_id").tail(1).set_index("instrument_id")["alias"].to_dict()


# ---------------------------------------------------------------- 측정

def edge(df: pd.DataFrame, mask: np.ndarray) -> dict:
    """신호 행의 (y − 칸 평균) — 결정일 평균 → 결정월 클러스터 t, 배율, DEV/VAL, 연도 양수."""
    out = {}
    for name, part in (("dev", df["day"] <= s1.DEV_END), ("val", df["day"] >= s1.VAL_FROM)):
        r = df[mask & part.to_numpy() & df["y"].notna().to_numpy() & df["ctrl"].notna().to_numpy()]
        if len(r) < 2:
            out[name] = {"n": len(r)}
            continue
        per_day = (r["y"] - r["ctrl"]).groupby(r["day"]).mean()
        days = per_day.index.to_numpy()
        mean, t, g = s1.l2.cluster_t(per_day.to_numpy(), (days // 100).astype(str))
        yrs = per_day.groupby(days // 10000).mean()
        out[name] = {"n": len(r), "days": len(per_day), "rate": float(r["y"].mean()), "ctrl": float(r["ctrl"].mean()),
                     "lift": float(r["y"].sum() / r["ctrl"].sum()) if r["ctrl"].sum() > 0 else math.nan,
                     "edge": float(mean), "t": float(t), "months": int(g), "year_pos": float((yrs > 0).mean())}
    d, v = out.get("dev", {}), out.get("val", {})
    ok = d.get("edge", 0) > 0 and d.get("t", 0) >= T_BAR and d.get("year_pos", 0) >= 0.6 and v.get("edge", 0) > 0
    out["verdict"] = ("PREDICTS" if ok else "ANTI" if (d.get("edge", 0) < 0 and d.get("t", 0) <= -T_BAR) else "UNDECIDED")
    return out


def recall(df: pd.DataFrame, sig: str, judged: np.ndarray) -> dict:
    """사건 중 시작 1~5일 전에 신호가 켜졌던 비율 vs 칸 켜짐 비율로 본 기대값."""
    on = df[sig].to_numpy() & judged
    p_cell = pd.Series(on.astype(float)).groupby([df["day"].to_numpy(), df["dec"].to_numpy(), df["bucket"].to_numpy()]
                                                   ).transform("mean").to_numpy()
    hit, exp, n = 0, 0.0, 0
    lane = df["lane"].to_numpy()
    starts = np.flatnonzero(df["start"].to_numpy())
    for i in starts:
        lo = i - H
        j = np.arange(max(lo, 0), i)
        j = j[(lane[j] == lane[i]) & judged[j]]
        if len(j) < H:
            continue
        n += 1
        hit += bool(on[j].any())
        exp += 1 - np.prod(1 - p_cell[j])
    return {"events": n, "recall": hit / n if n else math.nan, "expected": exp / n if n else math.nan}


def build(limit: int | None) -> tuple[pd.DataFrame, pd.DataFrame, list[str], dict[str, np.ndarray]]:
    """(종목-날 표 + 신호 열, 모집단 분류, lane 순서의 종목, 신호 → 판정 가능 마스크) — R1 `run` 과 W1 이 같이 쓴다."""
    OUT.mkdir(parents=True, exist_ok=True)
    ids = afs.common_filter("KR", afs.lake_instruments("KR"))
    cls = ru.classify(ids)
    keep = sorted(cls.index[cls["keep"]])
    if limit:
        keep = keep[:limit]
    (OUT / "population_r1.json").write_text(json.dumps(ru.report(cls), ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"population kept {len(keep):,} of {len(cls):,}")
    frames, last_day = [], 0
    lanes_seen: list[str] = []
    for sym, ln in s1.iter_lanes(keep):
        last_day = max(last_day, int(ln.days[-1]))
        df = lane_rows(ln)
        df["lane"] = np.int32(len(lanes_seen))
        df["lane_end"] = np.int32(ln.days[-1])
        lanes_seen.append(sym)
        frames.append(df)
    df = pd.concat(frames, ignore_index=True)
    del frames
    # 시장 끝에 닿은 lane 의 마지막 H 봉 중 y = 0 은 미결(상폐로 끝난 lane 은 0 그대로)
    open_tail = ((df["lane_end"].to_numpy() >= last_day) & (df["from_end"].to_numpy() < H)
                 & (df["y"].to_numpy() == 0))
    df.loc[open_tail, "y"] = np.nan
    df["ticker"] = pd.Categorical.from_codes(df["lane"].to_numpy(), categories=lanes_seen)
    log(f"stock-days {len(df):,} · events {int(df['start'].sum()):,} · last day {last_day}")
    # 층·칸
    turn = df["turn"].to_numpy()
    df["bucket"] = np.select([turn < 1e9, turn < 5e9], [0, 1], 2).astype(np.int8)
    df["dec"] = np.nan_to_num(np.clip(np.ceil(df.groupby("day")["atrpct"].rank(pct=True).to_numpy() * 10), 1, 10)
                              ).astype(np.int8)
    df["ctrl"] = df.groupby(["day", "dec", "bucket"])["y"].transform("mean")
    # 신호
    sf = scan_flags(set(lanes_seen))
    sf["ticker"] = pd.Categorical(sf["ticker"], categories=lanes_seen)
    df = df.merge(sf, on=["ticker", "day"], how="left")
    del sf
    for c_ in ("ready", "watch", "near", *[f"r{a}" for a in "ABCDEF"]):
        df[c_] = df[c_].fillna(False).astype(bool)
    df["G1"] = df["ready"]
    for a in "ABCDEF":
        df[f"G1_{a}"] = df[f"r{a}"]
    df["G2"] = df["watch"] & ~df["ready"]
    df["G3"] = (df["ret20"] >= -0.33) & (df["ret20"] <= -0.15)
    q1 = df.groupby("day")["dd252"].transform(lambda x: x.quantile(0.2))
    df["G4"] = df["dd252"] <= q1
    df["G5"] = df["vr"] <= 0.3
    df["G6"] = df["G3"] & df["G5"]
    df["G7"] = df["near"]
    df["G8"] = df["ret5"] >= 0.15
    dd = dart_days(id_map())
    dd = dd[dd["ticker"].isin(set(lanes_seen))]
    axis = np.sort(df["day"].unique())
    rows_ = []
    for t_, d_ in zip(dd["ticker"], dd["day"], strict=True):  # 접수일 d → s ∈ (d, d+5] 세션(다음 세션부터 — NEXT_SESSION)
        i = int(np.searchsorted(axis, d_, side="right"))
        rows_.extend((t_, int(axis[k])) for k in range(i, min(i + 5, len(axis))))
    disc = pd.DataFrame(rows_, columns=["ticker", "day"]).drop_duplicates()
    disc["ticker"] = pd.Categorical(disc["ticker"], categories=lanes_seen)
    disc["G10"] = True
    df = df.merge(disc, on=["ticker", "day"], how="left")
    df["G10"] = df["G10"].fillna(False).astype(bool)
    del disc, rows_
    judged_dart = df["day"].to_numpy() >= 20150101
    df["K1"] = df["G6"] & df["G1"]
    df["K2"] = df["G6"] & df["G7"]
    df["K3"] = df["G7"] & df["G5"]  # v1.6: G1 ∧ G7 ≡ G7 (존 셋업은 근접이면 READY) → 지지 근접 ∧ 거래량 마름
    df["K4"] = df["G6"] & df["G10"]
    sec = sectors()
    df["sector"] = df["ticker"].map(lambda t_: sec.get(str(t_))).astype("category")
    st = df[df["start"]].groupby(["sector", "day"], observed=True).size().rename("n").reset_index()
    prev_of = pd.Series(axis[:-1], index=axis[1:])
    st_prev = st.assign(day=st["day"].map(pd.Series(axis[1:], index=axis[:-1]))).dropna(subset=["day"])
    st_prev["day"] = st_prev["day"].astype(np.int32)
    df = df.merge(st.rename(columns={"n": "n_today"}), on=["sector", "day"], how="left")
    df = df.merge(st_prev.rename(columns={"n": "n_prev"}), on=["sector", "day"], how="left")
    del prev_of
    others = (df["n_today"].fillna(0).to_numpy() + df["n_prev"].fillna(0).to_numpy()
              - df["start"].to_numpy().astype(float))
    df["G9_1"] = (others >= 1) & df["sector"].notna().to_numpy()
    df["G9_2"] = (others >= 2) & df["sector"].notna().to_numpy()
    has3 = df["ret20"].notna().to_numpy()
    has5 = df["vr"].notna().to_numpy()
    judged_scan = df["scanned"].fillna(False).to_numpy(dtype=bool)
    judged_of = {**{s_: judged_scan for s_ in ("G1", "G1_A", "G1_B", "G1_C", "G1_D", "G1_E", "G1_F", "G2", "G7")},
                 "K3": judged_scan & has5,
                 "G3": has3, "G4": df["dd252"].notna().to_numpy(), "G5": has5, "G6": has3 & has5,
                 "G8": df["ret5"].notna().to_numpy(), "K1": judged_scan & has3 & has5, "K2": judged_scan & has3 & has5,
                 "G10": judged_dart, "K4": judged_dart & has3 & has5}
    log("signals built")
    return df, cls, lanes_seen, judged_of


def run(limit: int | None) -> None:
    df, cls, _, judged_of = build(limit)
    judged_scan = judged_of["G1"]
    allj = np.ones(len(df), dtype=bool)
    rep = {"prereg": "PREREGISTRATION.md v1.5 (799f99fd)", "script_commit": _commit(), "t_bar": T_BAR,
           "stock_days": len(df), "events": int(df["start"].sum()), "scan_judged_share": float(judged_scan.mean()),
           "signals": {}, "aux": {}, "by_bucket": {}, "recall": {}, "pr_table": {}, "sensitivity": {}}
    spac = set(cls.index[cls["spac"]])
    unnamed = set(cls.index[cls["unnamed13"]])
    tick = df["ticker"].astype(str)
    not_spac = ~tick.isin(spac).to_numpy()
    not_unnamed = ~tick.isin(unnamed).to_numpy()
    del tick
    for sig in (*SIGNALS, *AUX):
        j = judged_of.get(sig, allj)
        m = df[sig].to_numpy(dtype=bool) & j
        target = rep["aux"] if sig in AUX else rep["signals"]
        target[sig] = edge(df, m)
        rep["by_bucket"][sig] = {BUCKET_NAMES[b]: edge(df, m & (df["bucket"].to_numpy() == b)) for b in (0, 1, 2)}
        if sig in SIGNALS:
            rep["sensitivity"][sig] = {
                "no_spac": edge(df, m & not_spac).get("verdict"),
                "no_unnamed13": edge(df, m & not_unnamed).get("verdict")}
        if sig in ("G1", "G6", "G7", "K1", "K2", "K3", "K4", "G8"):
            rep["recall"][sig] = recall(df, sig, j)
            on_days = df[m].groupby("day").size()
            rep["pr_table"][sig] = {"per_day_mean": float(on_days.mean()) if len(on_days) else 0.0,
                                    "rate": float(df.loc[m, "y"].mean()), "recall": rep["recall"][sig]["recall"]}
        log(f"  {sig}: {target[sig].get('verdict')}")
    rep["verdicts"] = pd.Series({k: v.get("verdict") for k, v in rep["signals"].items()}).value_counts().to_dict()
    rep["peak_ws_gb"] = s1.peak_ws_gb()
    name = "report_r1.json" if not limit else f"report_r1.limit{limit}.json"
    (OUT / name).write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json), encoding="utf-8")
    log(json.dumps({"verdicts": rep["verdicts"], "events": rep["events"], "peak": rep["peak_ws_gb"]}))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["run"])
    ap.add_argument("--limit", type=int, default=None)
    a = ap.parse_args()
    run(a.limit)


if __name__ == "__main__":
    main()
