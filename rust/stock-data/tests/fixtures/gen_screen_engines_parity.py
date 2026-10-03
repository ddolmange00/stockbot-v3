"""Regenerate ``screen_engines_parity.json`` — the legacy daily engine layer
that ``stock_data::screen::engines`` (and the confluence / scan-bar helpers it
feeds) must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_screen_engines_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* the engine adapters of ``stockbot/strategies/signals/specialists/adapters/``
  (``vcp_engine`` … ``limit_up_engine``) on a duck-typed candidate carrying
  ``completed_daily_history`` — their ``votes`` and ``key_levels``
  ``support`` / ``resistance``;
* ``compute_level_confluence`` — stockbot/structure/producers/level_confluence.py
  over the engines' ``support`` (and ``resistance``) levels at the scan bar's
  close and ATR, as ``candidate_ranker._tag_confluence_cohorts`` calls it;
* the scan bar of ``krx_bar_provider._build_bar`` (the last 25 sessions:
  ``wilder_atr(series, 14)``, RVOL over the 20 before the last) and
  ``classify`` (candidate_type_classifier.py) on the ``ScoutResult`` whose
  ``level_proximity_score`` is ``round(_level_proximity_score(bar), 2)``;
* ``compute_close_strength`` (flow_signals/close_strength.py).

Series are seeded regime-switching paths, KR whole-won (scale 0) and a
US-style four-decimal set (scale 4, Python receives ``raw / 10_000``), judged
at many as-of bars so the detectors meet patterns nobody placed by hand.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import math
import random
import sys
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.market_data.indicators.daily_indicators import (  # noqa: E402
    avg_volume,
    wilder_atr,
)
from stockbot.markets.kr.kr_tick import round_to_kr_tick  # noqa: E402
from stockbot.shared.contracts.scanner_models import BarData, ScoutResult  # noqa: E402
from stockbot.strategies.classify.candidate_type_classifier import classify  # noqa: E402
from stockbot.strategies.signals.flow_signals.close_strength import (  # noqa: E402
    compute_close_strength,
)
from stockbot.strategies.signals.route.cheap_scout_runner import (  # noqa: E402
    _level_proximity_score,
)
from stockbot.strategies.signals.specialists import adapters as A  # noqa: E402
from stockbot.structure.producers.level_confluence import (  # noqa: E402
    compute_level_confluence,
)

OUT = HERE / "screen_engines_parity.json"

# The Rust engine order (`stock_data::screen::engines::run_engines`).
ENGINES = [
    ("vcp_engine", A.vcp_engine),
    ("cup_handle_engine", A.cup_handle_engine),
    ("rectangle_breakout_engine", A.rectangle_breakout_engine),
    ("ascending_triangle_engine", A.ascending_triangle_engine),
    ("bull_flag_engine", A.bull_flag_engine),
    ("falling_wedge_engine", A.falling_wedge_engine),
    ("double_bottom_engine", A.double_bottom_engine),
    ("symmetrical_triangle_engine", A.symmetrical_triangle_engine),
    ("bull_pennant_engine", A.bull_pennant_engine),
    ("inverse_head_shoulders_engine", A.inverse_head_shoulders_engine),
    ("triple_bottom_engine", A.triple_bottom_engine),
    ("rounding_bottom_engine", A.rounding_bottom_engine),
    ("descending_triangle_engine", A.descending_triangle_engine),
    ("double_top_engine", A.double_top_engine),
    ("head_shoulders_top_engine", A.head_shoulders_top_engine),
    ("price_channel_engine", A.price_channel_engine),
    ("island_bottom_engine", A.island_bottom_engine),
    ("oversold_reversal_engine", A.oversold_reversal_engine),
    ("gapdown_reclaim_engine", A.gapdown_reclaim_engine),
    ("momentum_breakout_engine", A.momentum_breakout_engine),
    ("bb_squeeze_engine", A.bb_squeeze_engine),
    ("ttm_squeeze_engine", A.ttm_squeeze_engine),
    ("volume_money_surge_engine", A.volume_money_surge_engine),
    ("volume_dryup_engine", A.volume_dryup_engine),
    ("pullback_52w_engine", A.pullback_52w_engine),
    ("momentum_pullback_engine", A.momentum_pullback_engine),
    ("wyckoff_spring_engine", A.wyckoff_spring_engine),
    ("crr_engine", A.crr_engine),
    ("anchored_vwap_engine", A.anchored_vwap_engine),
    ("reversal_confirmation_engine", A.reversal_confirmation_engine),
    ("overhead_supply_engine", A.overhead_supply_engine),
    ("limit_up_engine", A.limit_up_engine),
]


@dataclass(frozen=True)
class DailyBar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def tick(price: float, scale: int, mode: str) -> int:
    """A raw integer price on the series' grid."""
    if scale == 0:
        return int(round_to_kr_tick(max(price, 1.0), mode))
    f = 10 ** scale
    v = price * f
    return max(1, int(math.floor(v) if mode == "down" else math.ceil(v) if mode == "up" else round(v)))


REGIMES = {
    # name: (length range, drift, vol, volume multiple)
    "trend": ((30, 120), 0.0015, 0.014, 1.0),
    "steep": ((10, 30), 0.006, 0.012, 1.4),
    "decline": ((30, 90), -0.0025, 0.015, 1.0),
    "pullback": ((8, 25), -0.006, 0.012, 0.6),
    "base": ((15, 40), 0.0, 0.004, 0.5),
    "breakout": ((1, 3), 0.035, 0.01, 3.5),
}


def realistic(seed: int, scale: int) -> tuple[list[list[int]], list[int]]:
    """A seeded regime-switching path: trends, boxes, U-shaped bases, poles with
    tight flags, converging coils, islands, surge days, springs, squeezes,
    gap-down reclaims, dry-up pullbacks and capitulation reclaims. Returns the
    rows and the bar counts at which an event bar is the latest (judged there
    too)."""
    rng = random.Random(seed)
    rows: list[list[int]] = []
    events: list[int] = []
    if scale == 0:
        price = 6_000.0 + rng.randrange(0, 30_000)
        base_volume = 400_000.0
    else:
        price = 20.0 + rng.random() * 180.0
        base_volume = 2_000_000.0
    prev_close = tick(price, scale, "nearest")

    def push(close_f: float, vol_mult: float, gap: float = 0.0, span_mult: float = 1.0) -> None:
        nonlocal prev_close, price
        price = max(close_f, 1.0 if scale == 0 else 1.5)
        close = tick(price, scale, "nearest")
        open_ = tick(max(prev_close * (1.0 + gap + rng.gauss(0, 0.004)), 1.0), scale, "nearest")
        span = abs(rng.gauss(0, 0.008)) * close * span_mult
        high = tick(max(open_, close) + span, scale, "up")
        low = tick(max(min(open_, close) - span, 1.0), scale, "down")
        low = min(low, open_, close)
        high = max(high, open_, close)
        volume = int(rng.lognormvariate(math.log(base_volume * vol_mult), 0.25))
        rows.append([open_, high, low, close, volume])
        prev_close = close

    def mark() -> None:
        events.extend([len(rows), len(rows) + 1, len(rows) + 2])

    total = 0
    while total < 520:
        kind = rng.choice(
            ["trend", "trend", "steep", "decline", "pullback", "base", "breakout",
             "box", "cup", "flag", "coil", "island", "surge", "spring", "wedge",
             "squeeze", "gapdown", "dryup", "climax", "high_base", "top"]
        )
        if kind in REGIMES:
            (lo, hi), drift, vol, vm = REGIMES[kind]
            for _ in range(rng.randrange(lo, hi + 1)):
                push(price * (1.0 + rng.gauss(drift, vol)), vm * (0.7 + rng.random() * 0.6))
        elif kind == "box":
            center, amp = price, price * (0.03 + rng.random() * 0.05)
            period = 8 + rng.randrange(0, 8)
            for k in range(rng.randrange(40, 80)):
                push(center + amp * math.sin(2 * math.pi * k / period) + rng.gauss(0, center * 0.003), 0.8)
        elif kind == "cup":
            rim, depth = price, 0.15 + rng.random() * 0.2
            length = rng.randrange(40, 90)
            for k in range(length):
                push(rim * (1.0 - depth * math.sin(math.pi * k / length)) * (1 + rng.gauss(0, 0.004)), 0.8)
            for k in range(rng.randrange(4, 10)):  # handle
                push(price * (1.0 - 0.006 + rng.gauss(0, 0.003)), 0.5)
        elif kind == "flag":
            for _ in range(15):  # pole
                push(price * (1.0 + 0.012 + rng.gauss(0, 0.006)), 2.0)
            for _ in range(10):  # flag
                push(price * (1.0 - 0.003 + rng.gauss(0, 0.003)), 0.6, span_mult=0.5)
        elif kind == "coil":
            center = price
            for k in range(rng.randrange(40, 70)):
                amp = center * 0.08 * (1.0 - k / 70.0)
                push(center + amp * math.sin(2 * math.pi * k / 10.0), 0.8)
        elif kind == "wedge":
            center = price
            for k in range(rng.randrange(40, 70)):
                amp = center * 0.07 * (1.0 - k / 80.0)
                push(center * (1.0 - 0.002 * k) + amp * math.sin(2 * math.pi * k / 9.0), 0.8)
        elif kind == "island":
            push(price * 0.95, 1.5, gap=-0.06, span_mult=0.3)
            for _ in range(rng.randrange(1, 4)):
                push(price * (1.0 + rng.gauss(0, 0.004)), 1.0, span_mult=0.3)
            push(price * 1.07, 2.5, gap=0.07, span_mult=0.3)
        elif kind == "surge":
            push(price * 1.2, 9.0 if scale else 12.0, gap=0.02)
            mark()
        elif kind == "spring":
            for _ in range(22):
                push(price * (1.0 + rng.gauss(0, 0.006)), 0.8)
            push(price * 0.95, 2.5)
            mark()
            push(price * 1.06, 1.6)
        elif kind == "squeeze":
            for _ in range(rng.randrange(22, 35)):
                push(price * (1.0 + rng.gauss(0, 0.0015)), 0.6, span_mult=0.2)
            push(price * (1.0 + 0.03 + rng.random() * 0.03), 4.0)
            mark()
        elif kind == "gapdown":
            for _ in range(rng.randrange(10, 30)):
                push(price * (1.0 + rng.gauss(0.002, 0.01)), 1.0)
            push(price * (0.99 + rng.random() * 0.02), 3.5, gap=-0.05, span_mult=0.4)
            mark()
        elif kind == "dryup":
            for _ in range(4):
                push(price * (1.0 + 0.03 + rng.random() * 0.01), 1.3)
            push(price * (0.95 + rng.random() * 0.02), 0.35, span_mult=0.4)
            mark()
        elif kind == "climax":
            for _ in range(rng.randrange(30, 60)):
                push(price * (1.0 + rng.gauss(-0.004, 0.012)), 1.0)
            push(price * 0.9, 4.0)
            for _ in range(rng.randrange(2, 6)):
                push(price * (1.0 + rng.gauss(0, 0.006)), 0.5)
            push(price * 1.08, 2.5)
            mark()
        elif kind == "high_base":
            for _ in range(30):
                push(price * (1.0 + rng.gauss(0, 0.003)), 0.7, span_mult=0.4)
            push(price * 1.03, 3.0)
            mark()
        elif kind == "top":
            for _ in range(20):
                push(price * (1.0 + rng.gauss(0.004, 0.006)), 1.0)
            for k in range(rng.randrange(40, 70)):
                push(price * (1.0 + 0.02 * math.sin(2 * math.pi * k / 14.0) - 0.001), 0.9)
            for _ in range(15):
                push(price * (1.0 + rng.gauss(-0.006, 0.01)), 1.2)
        total = len(rows)
    rows = rows[:520]
    for o, h, lo, c, v in rows:
        assert 0 < lo <= min(o, c) and h >= max(o, c) and v >= 0, (o, h, lo, c, v)
    return rows, sorted({e for e in events if 200 <= e <= len(rows)})


def bars_of(rows: list[list[int]], scale: int) -> list[DailyBar]:
    f = 10 ** scale
    return [
        DailyBar(f"D{i:05d}", o / f, h / f, lo / f, c / f, float(v))
        for i, (o, h, lo, c, v) in enumerate(rows)
    ]


def engine_row(name: str, fn, hist: tuple[DailyBar, ...]) -> list:
    vote = fn(SimpleNamespace(completed_daily_history=hist))
    votes = list(vote.votes)
    if any("_NOT_EVALUATED:" in v for v in votes):
        return ["NE"]
    if any(v.endswith("_EVALUATED_FALSE") for v in votes):
        return ["EF"]
    s = vote.key_levels.get("support")
    r = vote.key_levels.get("resistance")
    return ["V", votes, None if s is None else repr(float(s)), None if r is None else repr(float(r))]


def scan_bar(hist: tuple[DailyBar, ...]) -> BarData | None:
    series = list(hist[-25:])
    atr = wilder_atr(series, 14)
    avg = avg_volume(series[:-1], 20)
    if atr is None or atr <= 0 or avg is None or avg <= 0:
        return None
    latest, prior = series[-1], series[-2]
    return BarData(
        symbol="X", trading_date="", open=latest.open, high=latest.high, low=latest.low,
        close=latest.close, volume=int(latest.volume), market_cap_krw=1e12,
        avg_volume_20=avg, atr_14=atr, rvol=latest.volume / avg,
        prior_high=prior.high, prior_low=prior.low, prior_close=prior.close,
    )


def zone(z) -> list | None:
    return None if z is None else [repr(z.lo), repr(z.hi), repr(z.center), z.count]


def main() -> None:
    series = []
    cases = []
    fired: Counter[str] = Counter()
    # Seeds a search found a CRR reclaim in (and the bar it fires on): the
    # random paths rarely line up a downtrend, a volume reclaim and two soft
    # signals.
    extra = {63: [466], 90: [359], 122: [472]}
    plan = (
        [(s, 0) for s in range(1, 25)]
        + [(100 + s, 4) for s in range(1, 7)]
        + [(s, 0) for s in extra]
    )
    for seed, scale in plan:
        rows, events = realistic(seed, scale)
        series.append({"seed": seed, "scale": scale, "bars": rows})
        bars = bars_of(rows, scale)
        ends = sorted(
            set(range(200, len(rows) + 1, 23)) | set(events) | set(extra.get(seed, []))
        )
        for end in ends:
            hist = tuple(bars[:end])
            eng = [engine_row(name, fn, hist) for name, fn in ENGINES]
            for (name, _), row in zip(ENGINES, eng, strict=True):
                if row[0] == "V":
                    fired[name] += 1
            sb = scan_bar(hist)
            case = {"series": len(series) - 1, "end": end, "engines": eng}
            if sb is not None:
                supports = [float(r[2]) for r in eng if r[0] == "V" and r[2] is not None]
                resistances = [float(r[3]) for r in eng if r[0] == "V" and r[3] is not None]
                sc = compute_level_confluence(supports, price=sb.close, atr=sb.atr_14)
                rc = compute_level_confluence(resistances, price=sb.close, atr=sb.atr_14)
                scout = ScoutResult(
                    symbol="X", bar=sb, scout_score=0.0, rvol_score=0.0,
                    level_proximity_score=round(_level_proximity_score(sb), 2),
                )
                cs = compute_close_strength(sb)
                case["scan"] = {
                    "atr": repr(sb.atr_14),
                    "rvol": repr(sb.rvol),
                    "level_proximity": repr(scout.level_proximity_score),
                    "types": list(classify(scout).candidate_types),
                    "support_zone": zone(sc.nearest_support_zone),
                    "resistance_zone": zone(rc.nearest_resistance_zone),
                    "close_strength": None if cs is None else [
                        cs.is_strong_close, cs.is_weak_close, cs.is_range_expansion
                    ],
                }
            cases.append(case)
    doc = {"engines": [n for n, _ in ENGINES], "series": series, "cases": cases}
    lines = ["{", f'"engines":{json.dumps(doc["engines"])},', '"series":[']
    lines.append(",\n".join(json.dumps(s, separators=(",", ":")) for s in series))
    lines.append('],"cases":[')
    lines.append(",\n".join(json.dumps(c, separators=(",", ":")) for c in cases))
    lines.append("]}")
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"cases={len(cases)}")
    for name, _ in ENGINES:
        print(f"{name:32s} voted {fired[name]}")


if __name__ == "__main__":
    main()
