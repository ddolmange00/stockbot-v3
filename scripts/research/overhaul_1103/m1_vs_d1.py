"""Can an evening KR D1 be built from the lake's M1 (20:05 ingest) instead of waiting for KRX at 08:15?

For each session: aggregate the current-generation M1 rows per instrument over the regular session
(09:00–15:30 KST bar starts) to O/H/L/C/V and compare with that session's krx_openapi D1 row.
Read-only on the lake.
"""
import collections
import datetime
import sys

import pyarrow.compute as pc
import pyarrow.parquet as pq

sys.stdout.reconfigure(encoding="utf-8")
BASE = r"C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical/bars/market=KR"
KST = datetime.timezone(datetime.timedelta(hours=9))


def current(path):
    g = open(f"{path}/CURRENT").read().strip()
    return f"{path}/gen-{g}/part-0000.parquet"


d1 = pq.read_table(current(f"{BASE}/tf=D1/period=2026-10")).to_pylist()
by_day = collections.defaultdict(dict)
for r in d1:
    day = datetime.datetime.fromtimestamp(r["ts_ns"] / 1e9, KST).date()
    if "krx" in r["source_id"].lower():
        by_day[day][r["instrument_id"]] = r
print("D1 sources:", collections.Counter(r["source_id"] for r in d1).most_common(4))

for day in (datetime.date(2026, 10, 27), datetime.date(2026, 10, 28), datetime.date(2026, 10, 29),
            datetime.date(2026, 10, 30)):
    t = pq.read_table(current(f"{BASE}/tf=M1/date={day}"),
                      columns=["instrument_id", "ts_ns", "open", "high", "low", "close", "volume",
                               "price_scale", "source_id", "quality"])
    if day == datetime.date(2026, 10, 27):
        print("M1 sources:", collections.Counter(t.column("source_id").to_pylist()).most_common(4),
              "quality:", collections.Counter(t.column("quality").to_pylist()).most_common(4))
    start = int(datetime.datetime.combine(day, datetime.time(9, 0), KST).timestamp() * 1e9)
    end = int(datetime.datetime.combine(day, datetime.time(15, 30), KST).timestamp() * 1e9)
    t = t.filter(pc.and_(pc.greater_equal(t["ts_ns"], start), pc.less_equal(t["ts_ns"], end)))
    rows = sorted(t.to_pylist(), key=lambda r: (r["instrument_id"], r["ts_ns"]))
    agg = {}
    for r in rows:
        a = agg.get(r["instrument_id"])
        if a is None:
            agg[r["instrument_id"]] = dict(o=r["open"], h=r["high"], l=r["low"], c=r["close"], v=r["volume"],
                                           s=r["price_scale"], n=1)
        else:
            a["h"] = max(a["h"], r["high"]); a["l"] = min(a["l"], r["low"]); a["c"] = r["close"]
            a["v"] += r["volume"]; a["n"] += 1
    off = by_day[day]
    both = [i for i in agg if i in off]
    m = collections.Counter()
    worst = []
    for i in both:
        a, k = agg[i], off[i]
        if a["s"] != k["price_scale"]:
            m["scale_differs"] += 1
            continue
        m["close_eq"] += a["c"] == k["close"]
        m["high_eq"] += a["h"] == k["high"]
        m["low_eq"] += a["l"] == k["low"]
        m["open_eq"] += a["o"] == k["open"]
        m["all4_eq"] += (a["c"], a["h"], a["l"], a["o"]) == (k["close"], k["high"], k["low"], k["open"])
        vr = a["v"] / k["volume"] if k["volume"] else None
        m["vol_within_2pct"] += vr is not None and abs(vr - 1) <= 0.02
        if a["c"] != k["close"]:
            worst.append((i, a["c"], k["close"], a["n"]))
    n = len(both)
    print(f"{day}: M1 names {len(agg)} · KRX names {len(off)} · both {n} · "
          + " · ".join(f"{k} {v / n * 100:.1f}%" for k, v in sorted(m.items())))
    print("   close mismatches (id, M1 close, KRX close, M1 bars):", worst[:6])
