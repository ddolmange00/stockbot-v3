"""Regenerate ``confirm_parity.json`` — real-session verdicts ``stock_data::confirm`` must reproduce.

Run from the repository root with the development interpreter (it reads the lake, read only):

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 rust/stock-data/tests/fixtures/gen_confirm_parity.py [--lake data/lake/canonical]

Bars: the canonical lake's KR M1 of 2026-10-12 (``kis_domestic_minute_history``, labels = the bar's
start, price scale 0), the regular session rolled into M5 by the bar's start (``(ts − 09:00) // 5
min``: open = the first, high = max, low = min, close = the last, volume = sum). Names: the four
largest intraday ranges of the day (``max high / first open``) among names with a session turnover
of at least 10 bn won, plus 003490 and 005930 — moves that make every answer occur.

The oracle below is written from the rule table of ``confirm.rs`` (STR-32 §2), not from its code:
integers only (scale 0), a buffer as ``level × (10 000 − b)`` against ``price × 10 000``.
Slices: every fourth start, 18 bars; the levels come from the slice's first bar so that
confirmations, invalidations and waits all occur. ``volume_climax`` reads the session from its first
bar. The committed JSON is the golden; this file documents where it came from.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import pyarrow.compute as pc
import pyarrow.dataset as ds

DAY = "2026-10-12"
OPEN_NS = 1_791_763_200_000_000_000  # 2026-10-12 09:00 KST
CLOSE_NS = OPEN_NS + 390 * 60 * 10**9  # 15:30
M5_NS = 5 * 60 * 10**9
BP = 10_000
OUT = Path(__file__).with_name("confirm_parity.json")


def m5_lanes(lake: Path) -> dict[str, list[list[int]]]:
    part = lake / "bars" / "market=KR" / "tf=M1" / f"date={DAY}"
    t = ds.dataset(part / ("gen-" + (part / "CURRENT").read_text().strip()), format="parquet").to_table(
        columns=["instrument_id", "ts_ns", "open", "high", "low", "close", "volume", "turnover", "price_scale"])
    t = t.filter((pc.field("ts_ns") >= OPEN_NS) & (pc.field("ts_ns") < CLOSE_NS))
    df = t.to_pandas()
    assert set(df["price_scale"]) == {0}
    df = df.sort_values(["instrument_id", "ts_ns"])
    agg = df.groupby("instrument_id").agg(o=("open", "first"), h=("high", "max"), tv=("turnover", "sum"))
    liquid = agg[agg["tv"] >= 10_000_000_000]
    movers = (liquid["h"] / liquid["o"]).sort_values(ascending=False).head(4).index.tolist()
    names = movers + [n for n in ("003490", "005930") if n not in movers]
    lanes = {}
    for name in names:
        g = df[df["instrument_id"] == name]
        g = g.assign(b=(g["ts_ns"] - OPEN_NS) // M5_NS)
        rows = []
        for b, x in g.groupby("b", sort=True):
            rows.append([int(OPEN_NS + b * M5_NS), int(x["open"].iloc[0]), int(x["high"].max()), int(x["low"].min()),
                         int(x["close"].iloc[-1]), int(x["volume"].sum())])
        lanes[name] = rows
    return lanes


# ---- the oracle (rule table of confirm.rs; bar = [ts, open, high, low, close, volume])

def under(close: int, level: int, b: int) -> bool:
    return close * BP < level * (BP - b)


def reclaim(bars, band_low, b):
    if not bars:
        return ["U", "NoBars"]
    for t, bar in enumerate(bars):
        if under(bar[4], band_low, b):
            return ["I", t]
        if t >= 1 and bar[3] > bars[t - 1][3] and bar[4] > bars[t - 1][2]:
            return ["C", t]
    return ["N"]


def higher_low(bars):
    if not bars:
        return ["U", "NoBars"]
    lowest, at = bars[0][3], 0
    for t in range(1, len(bars)):
        if at == t - 1 and bars[t][3] > lowest:
            return ["C", t]
        if bars[t][3] <= lowest:
            lowest, at = bars[t][3], t
    return ["N"]


def failed_breakout(bars, pivot, b, breakout_low):
    if not bars:
        return ["U", "NoBars"]
    broke = False
    for t, bar in enumerate(bars):
        broke = broke or bar[3] < breakout_low
        if broke and under(bar[4], pivot, b):
            return ["C", t]
    return ["N"]


def retest_hold(bars, pivot, touch, b):
    if not bars:
        return ["U", "NoBars"]
    retested = False
    for t, bar in enumerate(bars):
        if under(bar[4], pivot, b):
            return ["I", t]
        retested = retested or bar[3] * BP <= pivot * (BP + touch)
        if retested and bar[4] > pivot and bar[4] > bar[1]:
            return ["C", t]
    return ["N"]


def volume_climax(bars, at, rank, min_bars):
    read = bars[: at + 1]
    need = max(min_bars, rank)
    if len(read) < need:
        return ["U", "TooFewBars", need, len(read)]
    top = sorted((bar[5] for bar in read), reverse=True)[rank - 1]
    return ["C", at] if bars[at][5] >= top else ["N"]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lake", default="data/lake/canonical")
    lanes = m5_lanes(Path(ap.parse_args().lake))
    cases = []
    for name, bars in lanes.items():
        for k in range(0, len(bars) - 1, 4):
            s = bars[k:k + 18]
            first = s[0]
            for band_low, b in ((first[3], 0), (first[3], 50), (first[3] * 102 // 100, 50)):
                cases.append({"lane": name, "from": k, "len": len(s), "kernel": "reclaim",
                              "level": band_low, "buffer_bp": b, "expect": reclaim(s, band_low, b)})
            cases.append({"lane": name, "from": k, "len": len(s), "kernel": "higher_low",
                          "expect": higher_low(s)})
            # The slice's first bar plays the breakout bar: its low is the line, the rest are after it.
            for pivot in (first[2], first[4]):
                cases.append({"lane": name, "from": k + 1, "len": len(s) - 1, "kernel": "failed_breakout",
                              "level": pivot, "buffer_bp": 50, "breakout_low": first[3],
                              "expect": failed_breakout(s[1:], pivot, 50, first[3])})
            for pivot in (first[3], first[4]):
                cases.append({"lane": name, "from": k, "len": len(s), "kernel": "retest_hold", "level": pivot,
                              "touch_bp": 50, "buffer_bp": 50, "expect": retest_hold(s, pivot, 50, 50)})
        for at in range(0, len(bars), 3):
            for rank, min_bars in ((3, 6), (1, 1)):
                cases.append({"lane": name, "from": 0, "len": len(bars), "kernel": "volume_climax", "at": at,
                              "rank": rank, "min_bars": min_bars,
                              "expect": volume_climax(bars, at, rank, min_bars)})
    tally = {}
    for c in cases:
        key = f"{c['kernel']}:{c['expect'][0]}"
        tally[key] = tally.get(key, 0) + 1
    doc = {"day": DAY, "source": "lake canonical KR M1 kis_domestic_minute_history, regular session, M5 by start",
           "lanes": lanes, "cases": cases, "tally": dict(sorted(tally.items()))}
    OUT.write_text(json.dumps(doc, separators=(",", ":")) + "\n", encoding="utf-8")
    print(len(cases), "cases;", doc["tally"], "; lanes", {k: len(v) for k, v in lanes.items()})


if __name__ == "__main__":
    main()
