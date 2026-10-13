"""Fixture for rust/stock-data/tests/golden_level_engine_real.rs (af, lead 46 2026-10-13).

Read-only from the canonical lake: per name the last D1_BARS completed daily bars (the highest
revision of each day), the completed weeks before the last day's own week (rolled from those days,
Monday-based local weeks), and the hourly bars of the last H1_SESSIONS sessions rolled from the lake's
M1 regular session (hours anchored at the open; the last hour may be short). A sample for comparing
the two band widths on real charts, not a parity fixture.
"""

import json
import sys
from collections import OrderedDict
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

ROOT = Path(r"C:\Users\ddolm\orca\stockbot-v3\data\lake\canonical\bars")
NAMES = [("KR", "005930"), ("KR", "000660"), ("KR", "247540"), ("US", "AAPL"), ("US", "TSLA")]
D1_BARS = 280
H1_SESSIONS = 15
TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
OPEN = {"KR": (9, 0), "US": (9, 30)}
LAST_START = {"KR": (15, 30), "US": (15, 59)}
COLS = ["instrument_id", "ts_ns", "open", "high", "low", "close", "volume", "price_scale", "revision"]


def latest(rows):
    best = {}
    for r in rows:
        k = r["ts_ns"]
        if k not in best or r["revision"] > best[k]["revision"]:
            best[k] = r
    return [best[k] for k in sorted(best)]


def read(part, tickers):
    gen = (part / "CURRENT").read_text().strip()
    t = pq.read_table(part / f"gen-{gen}", columns=COLS)
    t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(tickers)))
    return t.to_pylist()


def main(out):
    fixture = {"note": __doc__.strip(), "names": []}
    for market in ("KR", "US"):
        tickers = [t for m, t in NAMES if m == market]
        d1_dir = ROOT / f"market={market}/tf=D1"
        periods = sorted(p.name for p in d1_dir.iterdir() if (p / "CURRENT").exists())[-16:]
        d1_rows = [r for p in periods for r in read(d1_dir / p, tickers)]
        m1_dir = ROOT / f"market={market}/tf=M1"
        days = sorted(p.name for p in m1_dir.iterdir() if (p / "CURRENT").exists())[-H1_SESSIONS:]
        m1_rows = [r for d in days for r in read(m1_dir / d, tickers)]
        tz = TZ[market]
        for ticker in tickers:
            d1 = latest([r for r in d1_rows if r["instrument_id"] == ticker])[-D1_BARS:]
            scales = {r["price_scale"] for r in d1}
            assert len(scales) == 1, (ticker, scales)
            scale = scales.pop()
            jumps = max(abs(b["close"] / a["close"] - 1) for a, b in zip(d1, d1[1:]))
            local = lambda ns: datetime.fromtimestamp(ns / 1e9, tz)  # noqa: E731
            last_week = local(d1[-1]["ts_ns"]).isocalendar()[:2]
            weeks = OrderedDict()
            for r in d1:
                key = local(r["ts_ns"]).isocalendar()[:2]
                if key == last_week:
                    continue
                w = weeks.get(key)
                if w is None:
                    weeks[key] = [r["ts_ns"], r["open"], r["high"], r["low"], r["close"], r["volume"]]
                else:
                    w[2] = max(w[2], r["high"])
                    w[3] = min(w[3], r["low"])
                    w[4] = r["close"]
                    w[5] += r["volume"]
            minutes = latest([r for r in m1_rows if r["instrument_id"] == ticker])
            hours = OrderedDict()
            for r in minutes:
                if r["price_scale"] != scale:
                    continue
                t = local(r["ts_ns"])
                if not (OPEN[market] <= (t.hour, t.minute) <= LAST_START[market]):
                    continue
                open_at = t.replace(hour=OPEN[market][0], minute=OPEN[market][1], second=0, microsecond=0)
                k = int((t - open_at) // timedelta(hours=1))
                start = open_at + timedelta(hours=k)
                key = int(start.timestamp() * 1_000_000_000)
                h = hours.get(key)
                if h is None:
                    hours[key] = [key, r["open"], r["high"], r["low"], r["close"], r["volume"]]
                else:
                    h[2] = max(h[2], r["high"])
                    h[3] = min(h[3], r["low"])
                    h[4] = r["close"]
                    h[5] += r["volume"]
            fixture["names"].append({
                "ticker": ticker,
                "market": market,
                "price_scale": scale,
                "d1": [[r["ts_ns"], r["open"], r["high"], r["low"], r["close"], r["volume"]] for r in d1],
                "w1": list(weeks.values()),
                "h1": [hours[k] for k in sorted(hours)],
            })
            print(ticker, market, "d1", len(d1), local(d1[0]["ts_ns"]).date(), "~", local(d1[-1]["ts_ns"]).date(),
                  "w1", len(weeks), "h1", len(hours), f"max |close jump| {jumps:.3f}")
    Path(out).write_text(json.dumps(fixture, separators=(",", ":")) + "\n", encoding="utf-8")
    print("bytes", Path(out).stat().st_size)


if __name__ == "__main__":
    main(sys.argv[1])
