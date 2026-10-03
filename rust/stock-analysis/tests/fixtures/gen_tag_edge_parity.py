"""Golden for `stock_analysis::tag_edge` — the legacy tag-edge measurement's own outputs on synthetic inputs.

    <repo-venv python> rust/stock-analysis/tests/fixtures/gen_tag_edge_parity.py

Writes ``tag_edge_parity.json`` beside this file. Every value comes from calling the Python original;
nothing is re-implemented here:

* ``binomial`` — ``stockbot.learning.multiple_testing.binomial_sf_ge(k, n, p)`` over a grid (bounds,
  degenerate p, n up to 400).
* ``fdr`` — ``bh_qvalues`` / ``bhy_qvalues`` on p-value vectors (ties, ones, zeros, unsorted).
* ``stratified`` — ``stockbot.learning.stratified_test.stratified_2x2_test`` on stratum lists (empty,
  drop reasons, sub-floor, large strata) with its ``to_dict()``.
* ``round_trip`` — ``VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT).round_trip_for(t)`` for
  turnovers across the spread tiers and the unknown fallback, plus ``resolve_turnover_krw``.
* ``verdict`` — one synthetic KR cohort: 15 sessions (a holiday gap inside), 100 filler instruments per
  session (the reference probe's floor), candidate records with tags →
  ``tag_verdict.run_tag_verdicts`` (hit / miss / unknown per record, with the reference the legacy
  resolved), ``tag_verdict.build_tag_report`` and ``tag_edge_report.measure_tag_edges`` over an
  explicit tag list (the Rust registry's names; the family column is the Python registry's and is
  not compared).

`tests/tag_edge_parity.rs` replays all of it against the Rust kernels.
"""
from __future__ import annotations

import json
import math
import random
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO))

from stockbot.learning.measurement.reject_tracker.models import (  # noqa: E402
    VerdictParams,
    resolve_turnover_krw,
)
from stockbot.learning.measurement.reject_tracker.tag_edge_report import measure_tag_edges  # noqa: E402
from stockbot.learning.measurement.reject_tracker.tag_verdict import (  # noqa: E402
    CandidateTagRecord,
    build_tag_report,
    run_tag_verdicts,
)
from stockbot.learning.multiple_testing import bh_qvalues, bhy_qvalues, binomial_sf_ge  # noqa: E402
from stockbot.learning.stratified_test import stratified_2x2_test  # noqa: E402
from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT  # noqa: E402
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow  # noqa: E402

OUT = Path(__file__).resolve().parent / "tag_edge_parity.json"


def _num(x: float | None) -> float | None:
    if x is None:
        return None
    return x if math.isfinite(x) else None


def binomial_cases() -> list[dict]:
    out = []
    grid = [(0, 0, 0.5), (0, 5, 0.3), (1, 0, 0.5), (6, 5, 0.5), (3, 5, 0.0), (0, 5, 0.0), (5, 5, 1.0),
            (6, 5, 1.0), (1, 1, 0.5), (2, 10, 0.1), (7, 10, 0.3), (10, 10, 0.3), (15, 40, 0.25),
            (30, 40, 0.25), (1, 400, 0.01), (60, 400, 0.1), (200, 400, 0.45), (399, 400, 0.99),
            (13, 57, 0.183), (44, 120, 0.3333333333333333)]
    for k, n, p in grid:
        out.append({"k": k, "n": n, "p": p, "sf": binomial_sf_ge(k, n, p)})
    return out


def fdr_cases() -> list[dict]:
    vectors = [
        [],
        [0.5],
        [0.01, 0.02, 0.03, 0.04, 0.05],
        [0.05, 0.01, 0.2, 0.01, 1.0, 0.0],
        [0.9, 0.8, 0.7, 0.001],
        [0.03] * 7,
        [0.0012, 0.044, 0.31, 0.0049, 0.5, 0.72, 0.0151, 0.99, 0.2, 0.03, 0.08, 0.6],
    ]
    return [{"p": v, "bh": bh_qvalues(v), "bhy": bhy_qvalues(v)} for v in vectors]


def stratified_cases() -> list[dict]:
    rng = random.Random(20261004)
    lists: list[tuple[list[tuple[int, int, int, int]], int]] = [
        ([], 2),
        ([(0, 0, 0, 0)], 2),
        ([(3, 0, 0, 0), (0, 0, 2, 3), (1, 1, 0, 0), (2, 0, 3, 0), (0, 4, 0, 5)], 2),
        ([(2, 1, 1, 3)], 2),
        ([(2, 1, 1, 3)], 1),
        ([(2, 1, 1, 3), (1, 2, 2, 2), (3, 0, 1, 4)], 2),
        ([(0, 3, 4, 1), (1, 2, 3, 3)], 2),
    ]
    for _ in range(6):
        strata = []
        for _ in range(rng.randint(3, 12)):
            strata.append(tuple(rng.randint(0, 9) for _ in range(4)))
        lists.append((strata, 2))
    big = [tuple(rng.randint(5, 40) for _ in range(4)) for _ in range(20)]
    lists.append((big, 2))
    out = []
    for strata, floor in lists:
        res = stratified_2x2_test(strata, min_informative_strata=floor)
        out.append({"strata": [list(s) for s in strata], "min_informative_strata": floor,
                    "result": res.to_dict()})
    return out


def round_trip_cases(params: VerdictParams) -> dict:
    turnovers = [None, 0.0, -5.0, math.nan, 1.0, 1e6, 4.99e9, 5e9, 7.5e9, 1e10, 3e10, 5e10, 5e11, 3.7e12]
    rows = []
    for t in turnovers:
        rows.append({"turnover": _num(t) if t is None or math.isfinite(t) else "nan",
                     "pct": params.round_trip_for(t)})
    resolve = []
    for official, close, volume in [(None, 1000.0, 2000.0), (3e9, 1000.0, 2000.0), (math.nan, 500.0, 0.0),
                                    (0.0, 1000.0, 10.0), (-1.0, math.nan, 10.0), (None, 0.0, 0.0)]:
        resolve.append({"official": "nan" if official is not None and not math.isfinite(official) else official,
                        "close": "nan" if not math.isfinite(close) else close, "volume": volume,
                        "turnover": resolve_turnover_krw(official, close, volume)})
    return {"default_round_trip_pct": DEFAULT_ROUND_TRIP_PCT, "rows": rows, "resolve": resolve}


# The Rust registry names the cohort uses (any string measures the same way; family is not compared).
TAGS = [
    "VCP_DETECTED", "CUP_HANDLE_DETECTED", "MOMENTUM_52W_BREAKOUT_DETECTED", "RS_LEADER",
    "COUNTER_TREND_LEADER", "SECTOR_LEADING", "TREND_TEMPLATE_PASS", "TREND_TEMPLATE_NEAR",
    "SCREENER_SWING_QUALITY", "CLOSE_STRONG", "SWING_BREAKOUT", "LEADERSHIP",
]
EDGE_REGISTRY = TAGS + ["MPL_T1_DETECTED", "LIMIT_UP_NEAR"]  # the last two never fire
# Filler instruments per session (`F000`..): the legacy reference probe needs >= 100 valid closes.
FILLERS = 100


def verdict_case(params: VerdictParams) -> dict:
    rng = random.Random(4417)
    # 15 sessions over three weeks with a holiday (2026-09-08) and the weekends missing.
    days = ["20260901", "20260902", "20260903", "20260904", "20260907", "20260909", "20260910",
            "20260911", "20260914", "20260915", "20260916", "20260917", "20260918", "20260921", "20260922"]
    symbols = [f"{i:06d}" for i in range(100001, 100041)]
    snapshots: dict[str, dict[str, dict]] = {d: {} for d in days}
    filler = {"open": 1000.0, "high": 1010.0, "low": 990.0, "close": 1000.0, "volume": 1000.0,
              "turnover_krw": None}
    base = {s: float(rng.randint(20, 900) * 100) for s in symbols}
    turnover_choices = [None, 3e9, 7e9, 2e10, 1e11, 0.0]
    records: list[dict] = []
    for di, d in enumerate(days):
        for s in symbols:
            close = base[s] * (1.0 + rng.uniform(-0.03, 0.03))
            close = float(round(close))
            base[s] = close
            snapshots[d][s] = {"open": close, "high": close * 1.01, "low": close * 0.99, "close": close,
                               "volume": float(rng.randint(1000, 200000)),
                               "turnover_krw": rng.choice(turnover_choices)}
        if di == 0:
            continue
        # candidates of this forward session: 14 symbols, tags drawn with a lift on two of them
        chosen = rng.sample(symbols, 14)
        for s in chosen:
            tags = sorted({t for t in TAGS if rng.random() < 0.3})
            ref_close = snapshots[days[di - 1]][s]["close"]
            boost = 0.06 if "VCP_DETECTED" in tags else 0.0
            boost += 0.04 if "RS_LEADER" in tags else 0.0
            up = rng.uniform(-0.02, 0.10) + boost
            high = float(round(ref_close * (1.0 + max(up, 0.0)) + 0.4))
            low = float(round(ref_close * (1.0 - rng.uniform(0.0, 0.05))))
            snapshots[d][s]["high"] = max(high, snapshots[d][s]["close"])
            snapshots[d][s]["low"] = min(low, snapshots[d][s]["close"])
            records.append({"symbol": s, "tags": tags, "forward_date": d})
    # dedup collision: the same (date, symbol) twice with different tags
    first = records[3]
    records.append({"symbol": first["symbol"], "tags": ["SECTOR_LEADING"], "forward_date": first["forward_date"]})
    # unknowns: forward row missing, reference row missing, inverted bar, NaN high
    miss_fwd = {"symbol": "999901", "tags": ["VCP_DETECTED"], "forward_date": days[6]}
    snapshots[days[5]]["999901"] = {"open": 5000.0, "high": 5050.0, "low": 4950.0, "close": 5000.0,
                                    "volume": 10000.0, "turnover_krw": None}
    miss_ref = {"symbol": "999902", "tags": ["RS_LEADER"], "forward_date": days[7]}
    snapshots[days[7]]["999902"] = {"open": 5000.0, "high": 5600.0, "low": 4950.0, "close": 5500.0,
                                    "volume": 10000.0, "turnover_krw": None}
    inverted = {"symbol": "999903", "tags": ["CLOSE_STRONG"], "forward_date": days[8]}
    snapshots[days[7]]["999903"] = {"open": 5000.0, "high": 5050.0, "low": 4950.0, "close": 5000.0,
                                    "volume": 10000.0, "turnover_krw": 9e9}
    snapshots[days[8]]["999903"] = {"open": 5000.0, "high": 4900.0, "low": 5100.0, "close": 5000.0,
                                    "volume": 10000.0, "turnover_krw": 9e9}
    nan_high = {"symbol": "999904", "tags": ["CLOSE_STRONG"], "forward_date": days[9]}
    snapshots[days[8]]["999904"] = {"open": 5000.0, "high": 5050.0, "low": 4950.0, "close": 5000.0,
                                    "volume": 10000.0, "turnover_krw": 9e9}
    snapshots[days[9]]["999904"] = {"open": 5000.0, "high": None, "low": 4950.0, "close": 5000.0,
                                    "volume": 10000.0, "turnover_krw": 9e9}
    # thin and proxy turnover hits around the threshold
    edge_cases = []
    for k, (turnover, volume, up) in enumerate([(None, 0.0, 0.0535), (None, 0.0, 0.0560), (2e9, 1.0, 0.0560),
                                                (6e11, 1.0, 0.0534), (6e11, 1.0, 0.0532)]):
        sym = f"99991{k}"
        snapshots[days[10]][sym] = {"open": 10000.0, "high": 10000.0, "low": 10000.0, "close": 10000.0,
                                    "volume": volume, "turnover_krw": turnover}
        snapshots[days[11]][sym] = {"open": 10000.0, "high": float(round(10000.0 * (1 + up))),
                                    "low": 9900.0, "close": 10100.0, "volume": 1000.0, "turnover_krw": None}
        edge_cases.append({"symbol": sym, "tags": ["SWING_BREAKOUT"], "forward_date": days[11]})
    records.extend([miss_fwd, miss_ref, inverted, nan_high, *edge_cases])

    def provider(date: str) -> dict[str, OhlcvSnapshotRow]:
        if date not in snapshots:
            return {}
        rows = {f"F{j:03d}": filler for j in range(FILLERS)} | snapshots[date]
        out = {}
        for sym, r in rows.items():
            out[sym] = OhlcvSnapshotRow(
                ticker=sym, open=r["open"], high=math.nan if r["high"] is None else r["high"],
                low=r["low"], close=r["close"], volume=r["volume"], market_cap_krw=math.nan,
                turnover_krw=math.nan if r["turnover_krw"] is None else r["turnover_krw"],
            )
        return out

    recs = [CandidateTagRecord(symbol=r["symbol"], tags=tuple(r["tags"]), forward_date=r["forward_date"],
                               git_sha=None) for r in records]
    pairs = run_tag_verdicts(recs, params, snapshot_provider=provider)
    # run_tag_verdicts groups by forward date; map each output back to its record index.
    order = sorted(range(len(recs)), key=lambda i: recs[i].forward_date)  # stable — the groups' order
    outcomes = [None] * len(recs)
    for i, (rec, hit) in zip(order, pairs, strict=True):
        assert rec is recs[i]
        outcomes[i] = hit
    report = build_tag_report("KR_tag_verdict", pairs)
    edges = measure_tag_edges(pairs, tags=EDGE_REGISTRY)
    return {
        "sessions": days,
        "fillers": {"count": FILLERS, "prefix": "F", "row": filler},
        "snapshots": snapshots,
        "records": records,
        "outcomes": outcomes,
        "pair_order": order,
        "tag_report": report.to_dict(),
        "edge_registry": EDGE_REGISTRY,
        "tag_edges": edges.to_dict(),
    }


def main() -> int:
    params = VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT)
    golden = {
        "generator": "rust/stock-analysis/tests/fixtures/gen_tag_edge_parity.py",
        "params": {
            "missed_upside_pct": params.missed_upside_pct,
            "assumed_notional_krw": params.assumed_notional_krw,
            "measurement_sigma_daily_bps": params.measurement_sigma_daily_bps,
            "measurement_spread_bps": params.measurement_spread_bps,
            "spread_tiers_bps": [list(t) for t in params.spread_tiers_bps],
            "fallback_thin_turnover_krw": params.fallback_thin_turnover_krw,
            "round_trip_cost_pct": params.round_trip_cost_pct,
        },
        "binomial": binomial_cases(),
        "fdr": fdr_cases(),
        "stratified": stratified_cases(),
        "round_trip": round_trip_cases(params),
        "verdict": verdict_case(params),
    }
    text = json.dumps(golden, ensure_ascii=False, indent=1, allow_nan=False) + "\n"
    OUT.write_text(text, encoding="utf-8")
    print(f"wrote {OUT} ({len(text)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
