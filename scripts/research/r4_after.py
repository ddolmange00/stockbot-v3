"""R4 — KRX 애프터마켓 16:00~20:00 (사전등록 `docs/research/2026-10-12-r4-after-market/PREREGISTRATION.md` v1.1).

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\r4_after.py run [--from 20260914] [--to YYYYMMDD]

* 애프터 분봉: lake `bars_ext` KR `tf=M1` 일자 파티션(CURRENT), 16:00 ≤ 봉 시작 < 20:00 KST 만 — 종목-날 요약(시가·고가·저가·종가·거래대금·체결 분 수).
* 정규장: 조정 뷰 일봉(`s1_selection.iter_lanes`). 거래량은 정규장 기준(정민님 15:1x), 애프터 거래량은 요약 열로만.
* 손절선: E1′ 스캔 산출(규칙 `.4`)의 X·H = X − 0.5 ATR, READY/WATCH, 31쌍(A4·E2 제외).
* 과거 구간은 방향·크기만 보고(판정 문구 없음) — 사전등록 §2. 산출 `data/research/r4-after/`.
"""
from __future__ import annotations

import argparse
import json
import math
import sys
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow.dataset as ds
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import r_universe as ru  # noqa: E402
from scripts.research import s1_selection as s1  # noqa: E402

EXT = REPO / "data/lake/canonical/bars_ext/market=KR/tf=M1"
SCAN = REPO / "data/research/l2-e1p/scan"
DART = REPO / "data/lake/canonical/events/market=KR/source=dart_ds005"
OUT = REPO / "data/research/r4-after"
KST = timezone(timedelta(hours=9))
AFTER_FROM, AFTER_TO = (16, 0), (20, 0)
EXCLUDED_PAIRS = {("A4_TIGHT_AFTER_MOVE", "T2"), ("E2_FAILED_BREAKDOWN", "T3")}
ORDERS = (1.0e6, 3.0e6, 6.0e6)
START = 20260914


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)


def _commit() -> str:
    import subprocess
    try:
        sha = subprocess.run(["git", "-C", str(REPO), "log", "-1", "--format=%H", "--", "scripts/research/r4_after.py"],
                             capture_output=True, text=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain", "--", "scripts/research/r4_after.py"],
                               capture_output=True, text=True, check=True).stdout.strip()
        return (sha or "uncommitted") + ("+dirty" if dirty else "")
    except Exception:  # noqa: BLE001
        return "unknown"


def after_day(part: Path, day: int) -> pd.DataFrame:
    """한 날의 애프터 요약(종목별) — 16:00 ≤ 봉 시작 < 20:00 KST."""
    t = ds.dataset(part / f"gen-{(part / 'CURRENT').read_text().strip()}", format="parquet").to_table(
        columns=["instrument_id", "ts_ns", "open", "high", "low", "close", "price_scale", "volume", "turnover"]).to_pandas()
    d = datetime.strptime(str(day), "%Y%m%d").replace(tzinfo=KST)
    lo = int(d.replace(hour=AFTER_FROM[0], minute=AFTER_FROM[1]).timestamp() * 1e9)
    hi = int(d.replace(hour=AFTER_TO[0], minute=AFTER_TO[1]).timestamp() * 1e9)
    raw_rows = len(t)
    t = t[(t["ts_ns"] >= lo) & (t["ts_ns"] < hi)].sort_values(["instrument_id", "ts_ns"])
    scale = np.power(10.0, t["price_scale"].fillna(0).astype(float))
    for c in ("open", "high", "low", "close"):
        t[c] = t[c].astype(float) / scale
    t["tv"] = t["turnover"].astype(float).where(t["turnover"].notna(), t["close"] * t["volume"].astype(float))
    t["traded"] = t["volume"].fillna(0) > 0
    g = t.groupby("instrument_id")
    out = pd.DataFrame({
        "a_open": g["open"].first(), "a_high": g["high"].max(), "a_low": g["low"].min(), "a_close": g["close"].last(),
        "a_tv": g["tv"].sum(), "a_minutes": g["traded"].sum(), "a_volume": g["volume"].sum(),
    }).reset_index().rename(columns={"instrument_id": "ticker"})
    out["day"] = day
    out.attrs["raw_rows"] = raw_rows
    return out


def setup_lines(days: set[int], tickers: set[str]) -> pd.DataFrame:
    """(종목, 날) → 정규장 종가 ≥ H 인 셋업 중 가장 높은 H 와 그 X(READY/WATCH, 31쌍)."""
    rows = []
    want = [("instrument", "in", sorted(tickers))]
    for f in sorted(SCAN.glob("scan_KR_*.parquet")):
        if f.name.endswith(".members.parquet"):
            continue
        t = pq.read_table(f, columns=["as_of", "instrument", "setup", "timing", "bucket", "close", "invalidation", "atr"],
                          filters=want).to_pandas()
        t["day"] = pd.to_datetime(t["as_of"], unit="D").dt.strftime("%Y%m%d").astype(int)
        t = t[t["day"].isin(days) & t["bucket"].isin(["READY", "WATCH"])]
        if t.empty:
            continue
        t["tshort"] = t["timing"].str.split("_").str[0]
        t = t[[(s, tm) not in EXCLUDED_PAIRS for s, tm in zip(t["setup"], t["tshort"], strict=True)]]
        t["H"] = t["invalidation"] - 0.5 * t["atr"]
        rows.append(t[["instrument", "day", "close", "invalidation", "H"]])
    if not rows:
        return pd.DataFrame(columns=["ticker", "day", "H", "X"])
    t = pd.concat(rows, ignore_index=True)
    t = t[t["close"] >= t["H"]]
    idx = t.groupby(["instrument", "day"])["H"].idxmax()
    best = t.loc[idx, ["instrument", "day", "H", "invalidation"]]
    return best.rename(columns={"instrument": "ticker", "invalidation": "X"})


def cluster(df: pd.DataFrame, col: str) -> dict:
    r = df.dropna(subset=[col])
    if len(r) < 2:
        return {"n": len(r)}
    per_day = r.groupby("day")[col].mean()
    days = per_day.index.to_numpy()
    mean, t, g = s1.l2.cluster_t(per_day.to_numpy(), days.astype(str))
    return {"n": len(r), "days": len(per_day), "mean": float(mean), "t_day": float(t)}


def run(day_from: int, day_to: int) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    parts = sorted(EXT.glob("date=*"))
    per_date = {}
    frames = []
    for part in parts:
        day = int(part.name.split("=")[1].replace("-", ""))
        if not (day_from <= day <= day_to) or not (part / "CURRENT").exists():
            continue
        a = after_day(part, day)
        per_date[day] = {"raw_minute_rows": a.attrs.get("raw_rows"), "after_tickers": len(a)}
        frames.append(a)
    after = pd.concat(frames, ignore_index=True)
    log(f"after-market days {len(per_date)} · ticker-days {len(after):,}")
    cls = ru.classify(sorted(after["ticker"].unique()))
    keep = set(cls.index[cls["keep"]])
    after = after[after["ticker"].isin(keep)]
    # 정규장 일봉(조정 뷰) — d 종가, d+1 시가·종가, d+5 종가
    reg = []
    for sym, ln in s1.iter_lanes(sorted(after["ticker"].unique())):
        n = len(ln.days)
        for i in np.flatnonzero((ln.days >= day_from) & (ln.days <= day_to)):
            d = ln.days[i]
            nxt = i + 1 < n and ln.seg[i + 1] == ln.seg[i]
            five = i + 5 < n and ln.seg[i + 5] == ln.seg[i]
            reg.append((sym, int(d), ln.c[i], ln.o[i + 1] if nxt else np.nan, ln.c[i + 1] if nxt else np.nan,
                        ln.c[i + 5] if five else np.nan, ln.tv[i]))
    reg = pd.DataFrame(reg, columns=["ticker", "day", "close", "next_open", "next_close", "close5", "reg_tv"])
    df = after.merge(reg, on=["ticker", "day"], how="inner")
    df = df[df["close"] >= 1000]
    df["a_ret"] = df["a_close"] / df["close"] - 1
    # 조정 뷰 종가와 애프터 원가가 크게 어긋나면(기업행동 등) 제외하고 센다
    odd = (df["a_open"] / df["close"] - 1).abs() > 0.3
    df = df[~odd]
    df["gap"] = df["next_open"] / df["close"] - 1
    df["cc"] = df["next_close"] / df["close"] - 1
    df["after_to_open"] = df["next_open"] / df["a_close"] - 1
    df["r5"] = df["close5"] / df["close"] - 1
    df["q"] = df.groupby("day")["a_ret"].transform(lambda x: np.ceil(x.rank(pct=True) * 5)).clip(1, 5)
    rep: dict = {"prereg": "PREREGISTRATION.md v1.1", "script_commit": _commit(), "per_date": per_date,
                 "excluded_price_mismatch": int(odd.sum()), "rows": len(df)}
    # Q2
    q2 = {}
    for col in ("gap", "cc", "after_to_open"):
        q2[col] = {int(k): float(v) for k, v in df.groupby("q")[col].mean().items()}
        spread = df[df["q"] == 1].groupby("day")[col].mean() - df[df["q"] == 5].groupby("day")[col].mean()
        q2[f"{col}_q1_minus_q5"] = cluster(pd.DataFrame({"day": spread.index, "v": spread.values}), "v")
    rep["Q2"] = q2
    # Q1
    lines = setup_lines(set(df["day"].unique()), set(df["ticker"].unique()))
    q1df = df.merge(lines, on=["ticker", "day"], how="inner")
    q1df["h_breach"] = q1df["a_low"] < q1df["H"]
    q1df["x_breach"] = q1df["a_low"] < q1df["X"]
    q1 = {}
    for flag in ("h_breach", "x_breach"):
        for col in ("gap", "cc"):
            ctrl = q1df[~q1df[flag]].groupby(["day", "q"])[col].mean()
            key = list(zip(q1df["day"], q1df["q"], strict=True))
            cell = pd.Series([ctrl.get(k, np.nan) for k in key], index=q1df.index)
            q1df[f"d_{flag}_{col}"] = np.where(q1df[flag], q1df[col] - cell, np.nan)
            q1[f"{flag}_{col}"] = cluster(q1df, f"d_{flag}_{col}")
        q1[f"{flag}_count"] = int(q1df[flag].sum())
    q1["candidates"] = len(q1df)
    rep["Q1"] = q1
    # Q3
    q3 = {}
    df["bucket"] = np.select([df["reg_tv"] < 1e9, df["reg_tv"] < 5e9], ["LT10", "B10_50"], "GE50")
    for amt in ORDERS:
        sh = amt / df["a_tv"].where(df["a_tv"] > 0)
        q3[str(int(amt))] = {b: {"median": float(g.median()), "p90": float(g.quantile(0.9)), "gt10": float((g > 0.1).mean()),
                                 "no_trade": float(g.isna().mean())}
                             for b, g in sh.groupby(df["bucket"])}
    q3["minutes_lt10_share"] = {b: float((g < 10).mean()) for b, g in df.groupby("bucket")["a_minutes"]}
    rep["Q3"] = q3
    # Q4(설명용 — 접수 시각 없음, 사전등록 §0 ②: 판정 안 함): DS005 접수일 d ∧ d 애프터 수익률 > 0 → 다음 날·5일, 같은 날·같은 분위 칸 대비
    from scripts.research import r1_surge as r1
    idmap = r1.id_map()
    frames_ = []
    for part in sorted(DART.glob("period=*")):
        cur = part / "CURRENT"
        if cur.exists():
            frames_.append(ds.dataset(part / f"gen-{cur.read_text().strip()}", format="parquet").to_table(
                columns=["instrument_id", "available_date"]).to_pandas())
    dart = pd.concat(frames_, ignore_index=True).dropna()
    dart["ticker"] = dart["instrument_id"].map(idmap)
    dart["day"] = pd.to_datetime(dart["available_date"]).dt.strftime("%Y%m%d").astype(int)
    hit = set(zip(dart["ticker"], dart["day"], strict=True))
    df["dart_d"] = [(t_, int(d_)) in hit for t_, d_ in zip(df["ticker"], df["day"], strict=True)]
    q4 = {"events": int((df["dart_d"] & (df["a_ret"] > 0)).sum())}
    for col in ("cc", "r5"):
        ctrl = df[~df["dart_d"]].groupby(["day", "q"])[col].mean()
        key = list(zip(df["day"], df["q"], strict=True))
        cell = pd.Series([ctrl.get(k, np.nan) for k in key], index=df.index)
        df[f"d4_{col}"] = np.where(df["dart_d"] & (df["a_ret"] > 0), df[col] - cell, np.nan)
        q4[col] = cluster(df, f"d4_{col}")
    q4["note"] = "접수 시각 없음 — 장중 접수와 섞임, 판정 안 함(전방은 폴이 켜진 날부터)"
    rep["Q4_descriptive"] = q4
    rep["peak_ws_gb"] = s1.peak_ws_gb()
    (OUT / f"report_r4_{day_from}_{day_to}.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=s1._json),
                                                          encoding="utf-8")
    log(json.dumps({"rows": rep["rows"], "Q1": {k: v for k, v in q1.items() if "count" in k or k == "candidates"},
                    "peak": rep["peak_ws_gb"]}, ensure_ascii=False, default=s1._json))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["run"])
    ap.add_argument("--from", dest="day_from", type=int, default=START)
    ap.add_argument("--to", dest="day_to", type=int, default=int(time.strftime("%Y%m%d")))
    a = ap.parse_args()
    run(a.day_from, a.day_to)


if __name__ == "__main__":
    main()
