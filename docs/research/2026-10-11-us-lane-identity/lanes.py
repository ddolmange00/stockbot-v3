"""How many US D1 raw-ticker lanes mix companies (read-only).

Each bar of a lane (raw ticker) is matched to the symbol master's `kis` LISTING windows of that
alias (instrument_id, [valid_from, valid_to)). Counts, per lane: instruments its bars fall in, bars in
no window (2016+ only — the master's history floor is 2016-01-01), and yfinance-migrated bars that
fall in a window of an instrument other than the lane's current one (today's company's history
placed in another company's years). usage: python -I lanes.py <repo> <out dir>"""
import json
import os
import sys
from collections import Counter
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

repo, out = Path(sys.argv[1]), Path(sys.argv[2])
lake = repo / "data" / "lake" / "canonical"
NS_DAY = 86_400_000_000_000
FLOOR = pd.Timestamp("2016-01-01", tz="UTC").value


def current(d: Path) -> Path:
    return d / f"gen-{(d / 'CURRENT').read_text().strip()}"


# bars: one row per (ticker, day, source) — revisions do not matter for coverage
tables = []
d1 = lake / "bars" / "market=US" / "tf=D1"
for period in sorted(os.listdir(d1)):
    if period.startswith("period="):
        g = current(d1 / period)
        for f in os.listdir(g):
            if f.endswith(".parquet"):
                tables.append(pq.read_table(g / f, columns=["instrument_id", "ts_ns", "source_id"]))
bars = pa.concat_tables(tables).to_pandas()
bars = bars.drop_duplicates(["instrument_id", "ts_ns"]).rename(columns={"instrument_id": "ticker"})
bars = bars[bars.ts_ns >= FLOOR].reset_index(drop=True)

# master LISTING windows of the kis provider, by alias
ev = []
sm = lake / "symbol_master" / "market=US"
for period in sorted(os.listdir(sm)):
    if period.startswith("period="):
        g = current(sm / period)
        for f in os.listdir(g):
            if f.endswith(".parquet"):
                ev.append(pq.read_table(g / f, columns=["kind", "record_kind", "instrument_id", "provider_id", "alias", "valid_from_ns", "valid_to_ns"]))
ev = pa.concat_tables(ev).to_pandas()
win = ev[(ev.record_kind == "LISTING") & (ev.provider_id == "kis") & ev.alias.notna()].copy()
win["valid_to_ns"] = win.valid_to_ns.fillna(np.iinfo(np.int64).max).astype("int64")
win = win.rename(columns={"alias": "ticker"})[["ticker", "instrument_id", "valid_from_ns", "valid_to_ns"]]

# the lane's current instrument = the window open now (or the latest-starting one)
latest = win.sort_values("valid_from_ns").groupby("ticker").tail(1).set_index("ticker").instrument_id

# match each bar to the windows covering it
m = bars.merge(win, on="ticker", how="left")
cover = m[(m.ts_ns >= m.valid_from_ns) & (m.ts_ns < m.valid_to_ns)]
per_bar = cover.groupby(["ticker", "ts_ns"]).instrument_id.agg(lambda s: tuple(sorted(set(s)))).rename("instruments")
bars = bars.merge(per_bar, on=["ticker", "ts_ns"], how="left")
bars["n"] = bars.instruments.map(lambda t: len(t) if isinstance(t, tuple) else 0)
bars["inst"] = bars.instruments.map(lambda t: t[0] if isinstance(t, tuple) and len(t) == 1 else None)
bars["current"] = bars.ticker.map(latest)
bars["yf"] = bars.source_id == "yfinance_adjusted_history"
bars["foreign_yf"] = bars.yf & bars.inst.notna() & (bars.inst != bars.current)
first_from = win.groupby("ticker").valid_from_ns.min()
bars["first_from"] = bars.ticker.map(first_from)
bars["before_first"] = (bars.n == 0) & (bars.ts_ns < bars.first_from)
bars["between"] = (bars.n == 0) & (bars.ts_ns >= bars.first_from)

uni = json.loads((repo / "data" / "state" / "us_universe" / "US_LIQUIDITY_FLOOR@2026-10-06.json").read_text(encoding="utf-8"))
members = {m_["symbol"] for m_ in uni["members"]}

lanes = bars.groupby("ticker").agg(
    bars=("ts_ns", "size"),
    instruments=("inst", lambda s: len(set(x for x in s if x))),
    no_window=("n", lambda s: int((s == 0).sum())),
    before_first=("before_first", "sum"),
    between=("between", "sum"),
    multi_window=("n", lambda s: int((s > 1).sum())),
    foreign_yf=("foreign_yf", "sum"),
    first=("ts_ns", "min"),
    last=("ts_ns", "max"),
).reset_index()
lanes["has_window"] = lanes.ticker.isin(set(win.ticker))
lanes["runner"] = lanes.ticker.isin(members)
mixed = lanes[lanes.instruments >= 2]
foreign = lanes[lanes.foreign_yf > 0]
orphan_lanes = lanes[(lanes.no_window > 0) & lanes.has_window]
gap_lanes = lanes[lanes.between > 0]
early_lanes = lanes[lanes.before_first > 0]
never = lanes[~lanes.has_window]


def summary(df, label):
    return {
        "label": label, "lanes": int(len(df)), "bars": int(df.bars.sum()),
        "runner_lanes": int(df.runner.sum()),
    }


report = {
    "lanes_total": int(len(lanes)), "bars_total_2016+": int(lanes.bars.sum()),
    "runner_universe": len(members), "runner_lanes_present": int(lanes.runner.sum()),
    "mixed_lanes(>=2 instruments)": summary(mixed, "mixed"),
    "mixed_bars_outside_current": int(bars[bars.inst.notna() & (bars.inst != bars.current) & bars.ticker.isin(mixed.ticker)].shape[0]),
    "yfinance_bars_in_another_instruments_window": {**summary(foreign, "foreign yf"), "bars_affected": int(foreign.foreign_yf.sum())},
    "lanes_with_bars_in_no_window(have windows)": {**summary(orphan_lanes, "orphan"), "bars_affected": int(orphan_lanes.no_window.sum())},
    "lanes_with_no_kis_window_at_all": summary(never, "never"),
    "bars_before_first_window(master history missing)": {**summary(early_lanes, "early"), "bars_affected": int(early_lanes.before_first.sum()), "by_source": dict(Counter(bars[bars.before_first].source_id))},
    "bars_between_windows(ticker held by nobody known)": {**summary(gap_lanes, "gap"), "bars_affected": int(gap_lanes.between.sum()), "by_source": dict(Counter(bars[bars.between].source_id))},
    "gap_runner_examples": gap_lanes[gap_lanes.runner].sort_values("between", ascending=False).head(25)[["ticker", "bars", "instruments", "between", "foreign_yf"]].to_dict("records"),
    "multi_window_bars": int(lanes.multi_window.sum()),
    "orphan_bars_by_source": dict(Counter(bars[bars.n == 0].source_id)),
    "foreign_yf_runner_examples": foreign[foreign.runner].sort_values("foreign_yf", ascending=False).head(25)[["ticker", "bars", "instruments", "foreign_yf", "no_window"]].to_dict("records"),
    "mixed_runner_examples": mixed[mixed.runner].sort_values("bars", ascending=False).head(25)[["ticker", "bars", "instruments", "foreign_yf", "no_window"]].to_dict("records"),
}
known = ["ARIS", "B", "SPWR", "STRR", "TRON", "RMSG", "YDES", "QNME", "OBX", "SHOT", "RNA", "CYCN"]
report["known_cases"] = lanes[lanes.ticker.isin(known)][["ticker", "bars", "instruments", "before_first", "between", "foreign_yf", "runner"]].to_dict("records")
(out / "lanes_report.json").write_text(json.dumps(report, indent=1, default=int), encoding="utf-8")
lanes.to_csv(out / "lanes.csv", index=False)
print(json.dumps({k: v for k, v in report.items() if not k.endswith("examples") and k != "known_cases"}, indent=1, default=int))
print("known", json.dumps(report["known_cases"], default=int))
