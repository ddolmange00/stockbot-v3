"""US D1 lanes: runs of zero-volume bars that repeat the previous close (read-only).

Candidate rule (lead 97 asked for the list before any rule): "after the last real session, a
zero-volume bar repeating the previous close is not a session". This script only LISTS the runs and
changes nothing. One pass over the monthly partitions (CURRENT generation), latest revision per
(lane, session), previous/next bar carried across months, memory = one month.
usage: python -I stale_runs.py <repo> <out dir> [min_run=3]
HEAVY: reads every US D1 partition (~2.3 GB) - run only in the lead's heavy-work slot."""
import json
import os
import sys
from collections import Counter
from pathlib import Path

import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

repo, out = Path(sys.argv[1]), Path(sys.argv[2])
min_run = int(sys.argv[3]) if len(sys.argv) > 3 else 3
d1 = repo / "data" / "lake" / "canonical" / "bars" / "market=US" / "tf=D1"
cols = ["instrument_id", "ts_ns", "high", "low", "close", "price_scale", "volume", "source_id", "revision"]
uni = json.loads((repo / "data" / "state" / "us_universe" / "US_LIQUIDITY_FLOOR@2026-10-06.json").read_text(encoding="utf-8"))
members = {m["symbol"] for m in uni["members"]}
BAR = ["ts_ns", "px", "volume", "source_id"]
PREV = ["prev_" + c for c in BAR]

carry = None          # lane -> its last bar so far (PREV columns)
firsts, zeros = [], []
for period in sorted(p for p in os.listdir(d1) if p.startswith("period=")):
    g = d1 / period / f"gen-{(d1 / period / 'CURRENT').read_text().strip()}"
    t = pa.concat_tables([pq.read_table(g / f, columns=cols) for f in sorted(os.listdir(g)) if f.endswith(".parquet")])
    df = t.to_pandas()
    del t
    df = (df.sort_values(["instrument_id", "ts_ns", "revision"])
            .drop_duplicates(["instrument_id", "ts_ns"], keep="last").reset_index(drop=True))
    df["px"] = df.close / (10.0 ** df.price_scale.astype("float64"))
    df["flat"] = (df.high == df.close) & (df.low == df.close)
    by = df.groupby("instrument_id", sort=False)
    for c in BAR:
        df["prev_" + c] = by[c].shift(1)
        df["next_" + c] = by[c].shift(-1)
    head = ~df.instrument_id.duplicated()
    if carry is not None:
        h = df.loc[head, ["instrument_id"]].join(carry, on="instrument_id")
        for c in PREV:
            df.loc[head, c] = h[c].to_numpy()
    firsts.append(df.loc[head, ["instrument_id"] + BAR])
    tail = df.loc[~df.instrument_id.duplicated(keep="last"), ["instrument_id"] + BAR].set_index("instrument_id")
    tail.columns = PREV
    carry = tail if carry is None else pd.concat([carry[~carry.index.isin(tail.index)], tail])
    zeros.append(df.loc[df.volume == 0, ["instrument_id", "ts_ns", "px", "flat", "source_id"] + PREV
                        + ["next_" + c for c in BAR]])
    del df

zero = pd.concat(zeros, ignore_index=True)
# a month's last bar: its next bar is the lane's first bar in a later month
first = pd.concat(firsts, ignore_index=True).rename(columns={c: "nx_" + c for c in BAR})
need = zero.next_ts_ns.isna()
if need.any():
    q = zero.loc[need, ["instrument_id", "ts_ns"]].reset_index().sort_values("ts_ns")
    f = first.sort_values("nx_ts_ns")
    f["key_ts"] = f.nx_ts_ns
    m = pd.merge_asof(q, f, left_on="ts_ns", right_on="key_ts", by="instrument_id", direction="forward",
                      allow_exact_matches=False).set_index("index")
    for c in BAR:
        zero.loc[m.index, "next_" + c] = m["nx_" + c].to_numpy()

zero = zero.sort_values(["instrument_id", "ts_ns"]).reset_index(drop=True)
rep = zero[zero.prev_px.notna() & (zero.px == zero.prev_px)].copy()
rep["run"] = (~((rep.instrument_id == rep.instrument_id.shift()) & (rep.prev_ts_ns == rep.ts_ns.shift()))).cumsum()
runs = rep.groupby("run", sort=False).agg(
    ticker=("instrument_id", "first"), source=("source_id", "first"), from_ns=("ts_ns", "first"),
    to_ns=("ts_ns", "last"), bars=("ts_ns", "size"), price=("px", "first"), all_flat=("flat", "all"),
    anchor_ns=("prev_ts_ns", "first"), anchor_volume=("prev_volume", "first"), anchor_source=("prev_source_id", "first"),
)
# the bar after a run = the next bar of its LAST bar (groupby "last" would skip a lane end's missing next)
ends = rep.drop_duplicates("run", keep="last").set_index("run")[["next_ts_ns", "next_px", "next_volume", "next_source_id"]]
ends.columns = ["next_ns", "next_price", "next_volume", "next_source"]
runs = runs.join(ends).reset_index(drop=True)
NS_DAY = 86_400_000_000_000


def day(s):
    return pd.to_datetime(s, utc=True).dt.tz_convert("America/New_York").dt.strftime("%Y-%m-%d")


long_ = runs[runs.bars >= min_run].copy()
long_["gap_days_after"] = ((long_.next_ns - long_.to_ns) // NS_DAY).astype("Int64")
long_["kind"] = "INTERIOR"
long_.loc[long_.gap_days_after > 10, "kind"] = "TAIL_GAP"
long_.loc[long_.next_ns.isna(), "kind"] = "TAIL_END"
long_["next_ratio"] = (long_.next_price / long_.price).round(4)
long_["runner_universe"] = long_.ticker.isin(members)
for c, src in (("run_from", "from_ns"), ("run_to", "to_ns"), ("anchor_day", "anchor_ns"), ("next_day", "next_ns")):
    long_[c] = day(long_[src])
long_ = long_[["ticker", "runner_universe", "kind", "source", "run_from", "run_to", "bars", "price", "all_flat",
               "anchor_day", "anchor_volume", "anchor_source", "next_day", "next_price", "next_volume", "next_source",
               "gap_days_after", "next_ratio"]].sort_values(["runner_universe", "run_to"], ascending=[False, False])
out.mkdir(parents=True, exist_ok=True)
long_.to_csv(out / "stale_runs.csv", index=False)
recent = long_.run_to >= "2024-09-02"
summary = {
    "zero_volume_bars": int(len(zero)), "repeat_bars": int(len(rep)), "runs": int(len(runs)),
    "runs_by_length": {"1": int((runs.bars == 1).sum()), "2": int((runs.bars == 2).sum()), f">={min_run}": int(len(long_))},
    "bars_in_long_runs": int(long_.bars.sum()),
    "long_runs_by_kind": dict(Counter(long_.kind)),
    "long_runs_by_source": dict(Counter(long_.source)),
    "long_runs_runner_universe": int(long_.runner_universe.sum()),
    "long_runs_runner_universe_since_2024-09-02": dict(Counter(long_[long_.runner_universe & recent].kind)),
}
(out / "stale_runs_summary.json").write_text(json.dumps(summary, indent=1), encoding="utf-8")
print(json.dumps(summary, indent=1))
