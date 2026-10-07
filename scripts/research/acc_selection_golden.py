"""Golden fixtures for the selection-quality producer (STR-30, `STRATEGY.md` §3-2a) from the research's own code.

    python scripts/research/acc_selection_golden.py [--date 2023-08-31]

Writes `rust/stock-analysis/tests/fixtures/selection/`:

* `golden_b_<date>.json` — the research panel's cross-section at one formation date (`panel_KR.parquet`, built by
  `acc_factor_search.py build` at 306ef0fe's rules): per eligible name the four rule factors, and the verdicts and
  score percentiles of rules a (`near_high + trend_tpl + cash_quality`) and b (`near_high + earn_yield`) from the
  research's `pct_rank` / `pick` (top 10 %). The Rust rule kernel must give the same verdicts.
* `golden_a_<date>.json` — a few names' view bars (`stockcore.bars_view_panel`, the panel's source) over the
  sessions the factors read, the market calendar (dates with >= 100 common lanes), and the panel's factor values
  for them; plus names outside the population with the condition that fails. The Rust factor kernel must give
  the same values.

The date is before 2024-03, so no `dartmulti` row (FY2023~) and no amendment (2026-09-28~) enters — the producer's
financial selector differs from the research reader only there (`plan/DAT.md` DAT-11).
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import sys
import time
from datetime import date, timedelta
from pathlib import Path

import numpy as np
import pandas as pd

REPO = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(REPO / "python"), str(REPO)]
import stockcore  # noqa: E402

_SPEC = importlib.util.spec_from_file_location("acc_factor_search", REPO / "scripts/research/acc_factor_search.py")
afs = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = afs
_SPEC.loader.exec_module(afs)

OUT = REPO / "rust" / "stock-analysis" / "tests" / "fixtures" / "selection"
LAKE = REPO / "data" / "lake" / "canonical"
TECH = ("mom_12_1", "mom_6", "near_high", "trend_tpl", "tight_base", "vol_contract", "turnover_surge", "low_vol")


def num(v) -> float | None:
    return None if v is None or (isinstance(v, float) and np.isnan(v)) else float(v)


def golden_b(x: pd.DataFrame, day: str) -> dict:
    out = []
    a_s = afs.pct_rank(x, ("near_high", "trend_tpl", "cash_quality"))
    b_s = afs.pct_rank(x, ("near_high", "earn_yield"))
    a_p, b_p = afs.pick(x, a_s, 0.10), afs.pick(x, b_s, 0.10)
    a_pct = a_s.dropna().rank(ascending=False, pct=True)
    b_pct = b_s.dropna().rank(ascending=False, pct=True)
    for i, r in x.iterrows():
        out.append({
            "id": r.instrument_id, "near_high": num(r.near_high), "trend_tpl": num(r.trend_tpl),
            "cash_quality": num(r.cash_quality), "earn_yield": num(r.earn_yield),
            "pctile_a": num(a_pct.get(i)), "rule_a": bool(a_p.get(i, False)) if i in a_p.index else None,
            "pctile_b": num(b_pct.get(i)), "rule_b": bool(b_p.get(i, False)) if i in b_p.index else None,
        })
    return {"schema": "selection_golden_b.v1", "date": day, "research_commit": "306ef0fe",
            "source": "data/research/acc_factor_search/panel_KR.parquet (acc_factor_search.py build)",
            "members": out}


def golden_a(x: pd.DataFrame, day: str) -> dict:
    d = date.fromisoformat(day)
    start = (d - timedelta(days=500)).isoformat()
    # The market calendar: dates where >= 100 common lanes have a bar (the producer's rule).
    raw = stockcore.bars_daily_panel(str(LAKE), "KR", start, day)
    count: dict[str, int] = {}
    for sym, b in raw["bars"].items():
        if afs.common_filter("KR", [sym]):
            for k in b["days"]:
                count[k] = count.get(k, 0) + 1
    cal = sorted(k for k, n in count.items() if n >= 100)
    picks = {
        "rule_a_pass": x[x.rule_a].iloc[0], "rule_b_pass": x[x.rule_b & ~x.rule_a].iloc[0],
        "trend_0": x[(x.trend_tpl == 0) & x.cash_quality.notna()].iloc[0],
        "no_fund": x[x.cash_quality.isna() & x.earn_yield.isna()].iloc[0],
        "cash_0": x[x.cash_quality == 0].iloc[-1], "plain": x.iloc[len(x) // 2],
    }
    eligible_ids = set(x.instrument_id)
    # Two names outside the population: a common lane with a bar at the date but not in the panel.
    outside = [s for s in sorted(raw["bars"]) if afs.common_filter("KR", [s]) and s not in eligible_ids
               and day.replace("-", "") in raw["bars"][s]["days"]][:2]
    ids = sorted({r.instrument_id for r in picks.values()} | set(outside))
    view = stockcore.bars_view_panel(str(LAKE), "KR", start, day, known_at_ns=time.time_ns(), symbols=ids)
    lanes = {}
    for s in ids:
        b = view["bars"].get(s)
        if b is None:
            continue
        lanes[s] = {"days": b["days"], "open": b["open"], "high": b["high"], "low": b["low"], "close": b["close"],
                    "volume": b["volume"], "turnover": b["turnover"], "cuts": b["cuts"]}
    expect = {}
    for role, r in picks.items():
        expect[r.instrument_id] = {"role": role, "eligible": True, **{k: num(r[k]) for k in TECH},
                                   "cash_quality": num(r.cash_quality), "earn_yield": num(r.earn_yield)}
    for s in outside:
        expect[s] = {"role": "outside_population", "eligible": False}
    return {"schema": "selection_golden_a.v1", "date": day, "research_commit": "306ef0fe",
            "note": "factor values from panel_KR.parquet (float32 research matrices: compare with tolerance)",
            "calendar": cal, "lanes": lanes, "expect": expect}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--date", default="2023-08-31")
    args = ap.parse_args()
    df = pd.read_parquet(afs.OUT / "panel_KR.parquet")
    df["date"] = pd.to_datetime(df["date"])
    x = df[df["date"] == pd.Timestamp(args.date)].reset_index(drop=True)
    if x.empty:
        raise SystemExit(f"no formation at {args.date}")
    x["rule_a"] = afs.pick(x, afs.pct_rank(x, ("near_high", "trend_tpl", "cash_quality")), 0.10).reindex(x.index)
    x["rule_b"] = afs.pick(x, afs.pct_rank(x, ("near_high", "earn_yield")), 0.10).reindex(x.index)
    x[["rule_a", "rule_b"]] = x[["rule_a", "rule_b"]].astype("boolean").fillna(False).astype(bool)
    OUT.mkdir(parents=True, exist_ok=True)
    b = golden_b(x, args.date)
    (OUT / f"golden_b_{args.date}.json").write_text(json.dumps(b, ensure_ascii=False), encoding="utf-8")
    a = golden_a(x, args.date)
    (OUT / f"golden_a_{args.date}.json").write_text(json.dumps(a, ensure_ascii=False), encoding="utf-8")
    print(f"golden_b members {len(b['members'])} · rule_a {sum(1 for m in b['members'] if m['rule_a'])} · "
          f"rule_b {sum(1 for m in b['members'] if m['rule_b'])}")
    print(f"golden_a lanes {len(a['lanes'])} · calendar {len(a['calendar'])} · expect {list(a['expect'])}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
