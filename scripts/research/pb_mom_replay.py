"""STR-32 WP5 — PB-MOM replay of 2026-10-12 (`plan/impl/STR-32-playbooks.md` §3): when would an intraday momentum
discovery have found, promoted and triggered on the day's thirteen surge names, and how many others would it have
promoted? A measurement, not an acceptance line.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\pb_mom_replay.py [--day 2026-10-12]

**Weakness first:** the live source is the KIS ranking TRs (30 rows a call, `scripts/ops/data_jobs/probe_kr_rank.py`);
no snapshot existed on 10-12, so this replay builds **proxy ranks from the full-universe M1** (lake canonical KR M1,
`kis_domestic_minute_history`, a post-session backfill): change-rate top 30 and cumulative-volume top 30 per board
(KOSPI / KOSDAQ, as two `FID_INPUT_ISCD` calls would), each minute. No execution-strength rank and no intraday VI
(the KIS VI rows arrive after the session). One day, one market regime.

* Universe: common stocks (`r_universe.classify`), a 10-08 daily bar, floors of the 10-12 decision — market cap
  ≥ 500억 (PIT `instrument_reference` ≤ 10-08) and 20-session mean official turnover ≥ 10억 (D1 ≤ 10-08).
* Minute m (bar starts 09:00 … 15:19; the 15:20–15:30 call auction is not a minute snapshot): change = close_m /
  prev close − 1; RVOL = cumulative volume / (20-session mean volume × elapsed share of 380 minutes); sector excess =
  change − the sector's median change (KIS sector master middle class) at m. The snapshot is usable at m + 1 min.
* Promotion (§3; thresholds [U] → a grid): in the board's change top 30 or volume top 30 at m, floors passed,
  change ≥ c, RVOL ≥ r, sector excess > 0. Grid c ∈ {5 %, 10 %}, r ∈ {2, 3}.
* Triggers after promotion (§2 PB-MOM, M1): ORB = the first M1 close over the 09:00–09:04 high, at or after
  09:05; VWAP reclaim = an M1 close over the session VWAP after a close at or under it, with the bar's low at or over
  the previous bar's low. Entry reference = that close (chase caps are the planner's). After it: the session high
  after the trigger and the 15:30 close, as returns on the trigger close (descriptive, not a P&L).
* Output: `data/research/pb-mom-replay/report_<day>.json` (per surge name: first rank minute, promotion minute per
  grid cell, triggers, after-trigger high/close; per cell: names promoted, promoted-and-triggered, their close vs
  trigger) and `promotions_<day>.parquet`.
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow.compute as pc
import pyarrow.dataset as ds

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import r2_turnover as r2  # noqa: E402
from scripts.research import r_universe as ru  # noqa: E402

LAKE = REPO / "data/lake/canonical/bars/market=KR"
SECTOR = REPO / "data/state/kis_sector_master.json"
OUT = REPO / "data/research/pb-mom-replay"
SURGE = {  # owner-decisions 2026-10-12 12:0x, the Toss screen (ETF/ETN/US excluded)
    "079650": "서산", "001210": "금호전기", "0220W0": "한화머시너리앤서비스홀딩스", "002990": "금호건설",
    "002995": "금호건설우", "302550": "리메드", "228340": "동양파일", "084670": "동양고속", "091590": "남화토건",
    "198440": "강동씨앤엘", "142280": "녹십자엠에스", "058730": "다스코", "225530": "HC보광산업",
}
CAP_FLOOR = 5.0e10
TURN_FLOOR = 1.0e9
TOP = 30
SESSION_MIN = 380  # 09:00–15:20 continuous
GRID = [(c, r) for c in (0.05, 0.10) for r in (2.0, 3.0)]
NS_MIN = 60 * 10**9


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def current(part: Path) -> Path:
    return part / ("gen-" + (part / "CURRENT").read_text().strip())


def minutes(day: str, open_ns: int) -> pd.DataFrame:
    t = ds.dataset(current(LAKE / "tf=M1" / f"date={day}"), format="parquet").to_table(
        columns=["instrument_id", "ts_ns", "high", "low", "close", "volume", "turnover", "price_scale"])
    t = t.filter((pc.field("ts_ns") >= open_ns) & (pc.field("ts_ns") < open_ns + SESSION_MIN * NS_MIN))
    df = t.to_pandas()
    assert set(df["price_scale"]) == {0}, "KR minutes at scale 0"
    df["m"] = ((df["ts_ns"] - open_ns) // NS_MIN).astype(np.int16)
    return df.drop(columns=["price_scale"])


def dailies(before: str) -> tuple[pd.DataFrame, str]:
    frames = []
    for part in sorted((LAKE / "tf=D1").glob("period=*")):
        if part.name < "period=2026-08" or not (part / "CURRENT").exists():
            continue
        frames.append(ds.dataset(current(part), format="parquet").to_table(
            columns=["instrument_id", "ts_ns", "close", "volume", "turnover", "price_scale"]).to_pandas())
    d = pd.concat(frames, ignore_index=True)
    d["day"] = pd.to_datetime(d["ts_ns"], unit="ns", utc=True).dt.tz_convert("Asia/Seoul").dt.strftime("%Y-%m-%d")
    d = d[d["day"] < before].sort_values(["instrument_id", "day"])
    prev_day = d["day"].max()
    last20 = d.groupby("instrument_id").tail(20)
    agg = last20.groupby("instrument_id").agg(turn20=("turnover", "mean"), vol20=("volume", "mean"))
    prev = d[d["day"] == prev_day].set_index("instrument_id")["close"].rename("prev_close")
    return agg.join(prev, how="inner"), prev_day


def sectors() -> dict[str, tuple[str, str]]:
    m = json.loads(SECTOR.read_text(encoding="utf-8"))["markets"]
    out = {}
    for board, rows in m.items():
        for code, v in rows.items():
            mid = v[3] if len(v) > 3 and v[3] not in ("0000", "", None) else (v[2] if len(v) > 2 else None)
            out[code] = (board, f"{board}:{mid}" if mid else f"{board}:?")
    return out


def run(day: str) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    open_ns = int(pd.Timestamp(f"{day} 09:00", tz="Asia/Seoul").value)
    base, prev_day = dailies(day)
    log(f"dailies to {prev_day}: {len(base):,} names")
    cls = ru.classify(sorted(base.index))
    base = base.loc[base.index.isin(set(cls.index[cls["keep"]]))]
    _, caps = r2.cap_source()
    prev_key = int(prev_day.replace("-", ""))

    def cap_of(t: str) -> float:
        if t not in caps:
            return np.nan
        d_, v_ = caps[t]
        j = int(np.searchsorted(d_, prev_key, side="right")) - 1
        return float(v_[j]) if j >= 0 else np.nan

    base["cap"] = [cap_of(t) for t in base.index]
    sec = sectors()
    base["board"] = [sec.get(t, ("?", "?"))[0] for t in base.index]
    base["sector"] = [sec.get(t, ("?", "?"))[1] for t in base.index]
    base["floors"] = (base["cap"] >= CAP_FLOOR) & (base["turn20"] >= TURN_FLOOR)
    log(f"common {len(base):,}; floors pass {int(base['floors'].sum()):,}; cap known {int(base['cap'].notna().sum()):,}")

    mins = minutes(day, open_ns)
    mins = mins[mins["instrument_id"].isin(base.index)].sort_values(["instrument_id", "m"])
    log(f"minutes {len(mins):,} rows, {mins['instrument_id'].nunique():,} names")
    # Full minute grid per name (a minute with no trade carries the last close; volume 0).
    names = sorted(mins["instrument_id"].unique())
    grid = pd.MultiIndex.from_product([names, range(SESSION_MIN)], names=["instrument_id", "m"])
    g = mins.set_index(["instrument_id", "m"]).reindex(grid)
    g["volume"] = g["volume"].fillna(0)
    g["turnover"] = g["turnover"].fillna(0)
    g["close"] = g.groupby(level=0)["close"].ffill()
    g = g.reset_index().join(base, on="instrument_id")
    g["cumvol"] = g.groupby("instrument_id")["volume"].cumsum()
    g["cumturn"] = g.groupby("instrument_id")["turnover"].cumsum()
    g["vwap"] = g["cumturn"] / g["cumvol"].where(g["cumvol"] > 0)
    g["chg"] = g["close"] / g["prev_close"] - 1
    g["rvol"] = g["cumvol"] / (g["vol20"] * (g["m"] + 1) / SESSION_MIN)
    g["sec_med"] = g.groupby(["m", "sector"])["chg"].transform("median")
    g["excess"] = g["chg"] - g["sec_med"]
    g["rk_chg"] = g.groupby(["m", "board"])["chg"].rank(ascending=False, method="first")
    g["rk_vol"] = g.groupby(["m", "board"])["cumvol"].rank(ascending=False, method="first")
    g["ranked"] = (g["rk_chg"] <= TOP) | (g["rk_vol"] <= TOP)
    # ORB: the 09:00–09:04 high, then the first close over it from 09:05.
    orh = mins[mins["m"] < 5].groupby("instrument_id")["high"].max().rename("orh")
    g = g.join(orh, on="instrument_id")
    prev_close_bar = g.groupby("instrument_id")["close"].shift(1)
    prev_vwap = g.groupby("instrument_id")["vwap"].shift(1)
    prev_low = g.groupby("instrument_id")["low"].shift(1)
    g["orb"] = (g["m"] >= 5) & (g["close"] > g["orh"]) & g["low"].notna()
    g["vwap_rc"] = (g["close"] > g["vwap"]) & (prev_close_bar <= prev_vwap) & (g["low"] >= prev_low) & g["low"].notna()
    log("grid built")

    hm = lambda m: None if m is None or (isinstance(m, float) and np.isnan(m)) else \
        f"{9 + (int(m) // 60):02d}:{int(m) % 60:02d}"
    day_close = g.groupby("instrument_id")["close"].last()
    rep = {"weakness": "proxy ranks from full-universe M1 (no ranking API snapshot on this day), no execution-strength rank, "
                       "no intraday VI, one day",
           "day": day, "prev_day": prev_day, "universe": len(base), "floors_pass": int(base["floors"].sum()),
           "grid": [], "surge": {}}
    promos = []
    for c, r in GRID:
        cond = g["ranked"] & g["floors"] & (g["chg"] >= c) & (g["rvol"] >= r) & (g["excess"] > 0)
        first = g[cond].groupby("instrument_id")["m"].min().rename("promo_m")
        x = g.join(first, on="instrument_id")
        x = x[x["promo_m"].notna() & (x["m"] >= x["promo_m"] + 1)]  # the snapshot is usable a minute later
        trig = {}
        for kind in ("orb", "vwap_rc"):
            t = x[x[kind]].groupby("instrument_id").first()[["m", "close"]]
            trig[kind] = t
        both = pd.concat([trig["orb"].assign(k="orb"), trig["vwap_rc"].assign(k="vwap_rc")])
        firsttrig = both.sort_values("m").groupby(level=0).first()
        after = []
        for t_, row in firsttrig.iterrows():
            rest = g[(g["instrument_id"] == t_) & (g["m"] > row["m"])]
            hi = rest["high"].max() if len(rest) else np.nan
            after.append((t_, hi / row["close"] - 1 if row["close"] else np.nan, day_close[t_] / row["close"] - 1))
        af = pd.DataFrame(after, columns=["instrument_id", "after_high", "to_close"]).set_index("instrument_id")
        cell = {"chg_min": c, "rvol_min": r, "promoted": len(first), "triggered": len(firsttrig),
                "triggered_close_above_trigger": int((af["to_close"] > 0).sum()) if len(af) else 0,
                "to_close_median": float(af["to_close"].median()) if len(af) else None,
                "after_high_median": float(af["after_high"].median()) if len(af) else None,
                "surge_promoted": int(first.index.isin(SURGE).sum()), "surge_triggered": int(firsttrig.index.isin(SURGE).sum())}
        rep["grid"].append(cell)
        log(json.dumps(cell, ensure_ascii=False))
        for t_ in SURGE:
            s = rep["surge"].setdefault(t_, {"name": SURGE[t_]})
            key = f"c{int(c * 100)}_r{r:g}"
            s[key] = {"promo": hm(first.get(t_)),
                      "trigger": hm(firsttrig.loc[t_, "m"]) if t_ in firsttrig.index else None,
                      "trigger_kind": firsttrig.loc[t_, "k"] if t_ in firsttrig.index else None,
                      "trigger_close": float(firsttrig.loc[t_, "close"]) if t_ in firsttrig.index else None,
                      "after_high": float(af.loc[t_, "after_high"]) if t_ in af.index else None,
                      "to_close": float(af.loc[t_, "to_close"]) if t_ in af.index else None}
        promos.append(first.reset_index().assign(chg_min=c, rvol_min=r))
    for t_ in SURGE:
        s = rep["surge"][t_]
        row = base.loc[t_] if t_ in base.index else None
        s["in_universe"] = row is not None
        if row is not None:
            s.update({"floors": bool(row["floors"]), "cap_eok": None if np.isnan(row["cap"]) else round(row["cap"] / 1e8),
                      "turn20_eok": round(float(row["turn20"]) / 1e8, 1)})
            gg = g[g["instrument_id"] == t_]
            ranked = gg[gg["ranked"]]
            s["first_ranked"] = hm(ranked["m"].min()) if len(ranked) else None
            s["day_change"] = float(gg["chg"].iloc[-1]) if len(gg) else None
    pd.concat(promos, ignore_index=True).to_parquet(OUT / f"promotions_{day}.parquet", index=False)
    (OUT / f"report_{day}.json").write_text(json.dumps(rep, ensure_ascii=False, indent=1, default=str), encoding="utf-8")
    log(f"wrote {OUT / f'report_{day}.json'}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--day", default="2026-10-12")
    run(ap.parse_args().day)


if __name__ == "__main__":
    main()
