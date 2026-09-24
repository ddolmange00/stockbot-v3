"""Regenerate ``key_levels_parity.json`` — the legacy values that
``stock_data::structure::key_levels`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_key_levels_parity.py

Every legacy value comes from calling the real Python function:

* ``aggregate_weekly`` — stockbot/strategies/signals/specialists/weekly_bars.py:102-163
* ``compute_weekly_levels`` — stockbot/structure/producers/weekly_levels.py:79-123
* ``compute_ma_levels`` — stockbot/structure/producers/ma_levels.py:69-117
* ``compute_trendlines`` — stockbot/structure/trendline.py:189
* ``compute_limit_up_distance`` (the legacy ``prior_close``) — stockbot/markets/kr/signals/limit_up.py:79-125
* ``wilder_atr`` — stockbot/market_data/indicators/daily_indicators.py:41
* ``detect_52w_breakout`` / ``detect_rectangle_breakout`` — the detector stamps
* ``nearest_support_zone_below`` — stockbot/structure/level_map.py:316
* ``resolve_structure_stop_floor`` with the SWING_BREAKOUT spec — stockbot/scenario/trade_plan.py:225-262

The only arithmetic done here is the Rust port's documented rounding of an
averaged level onto the whole-won grid (a moving-average support down and
resistance up, a trendline and a rectangle top to the nearest won, a rectangle
bottom down), so the level map can be run by the legacy code on exactly the
integer levels the port builds (``grid``) as well as on the legacy floats
(``legacy``).

Sections:

* ``d1`` — a seeded regime-switching series (the first sweep series of
  ``gen_breakout_parity.py``) on dated sessions with holidays;
* ``w1_all`` — the legacy weekly aggregation of the whole series; a window's
  weeks (the port's ``w1`` input) are its first ``w1_len`` rows, which the
  generator asserts;
* ``points`` — the assembled sources at several window ends and both base-low
  resolutions;
* ``weekly`` / ``ma`` / ``base_low`` — boundary cases fed straight to the
  sources.

Floats are written as their ``repr`` strings (``gen_breakout_parity.dump``).
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import sys
from dataclasses import dataclass
from datetime import date, timedelta
from decimal import ROUND_HALF_UP, Decimal
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(HERE))

from gen_breakout_parity import dump, realistic  # noqa: E402

from stockbot.market_data.indicators.daily_indicators import wilder_atr  # noqa: E402
from stockbot.markets.kr.kr_tick import round_to_kr_tick  # noqa: E402
from stockbot.markets.kr.signals.limit_up import compute_limit_up_distance  # noqa: E402
from stockbot.scenario.trade_plan import resolve_structure_stop_floor  # noqa: E402
from stockbot.shared.contracts.candidate_schema import KeyLevels  # noqa: E402
from stockbot.strategies.signals.specialists.momentum import detect_52w_breakout  # noqa: E402
from stockbot.strategies.signals.specialists.rectangle_breakout import (  # noqa: E402
    detect_rectangle_breakout,
)
from stockbot.strategies.signals.specialists.weekly_bars import aggregate_weekly  # noqa: E402
from stockbot.strategies.strategy_spec import resolve_strategy  # noqa: E402
from stockbot.structure.level_map import nearest_support_zone_below  # noqa: E402
from stockbot.structure.producers.ma_levels import compute_ma_levels  # noqa: E402
from stockbot.structure.producers.weekly_levels import compute_weekly_levels  # noqa: E402
from stockbot.structure.trendline import compute_trendlines  # noqa: E402

OUT = HERE / "key_levels_parity.json"
SPEC = resolve_strategy("SWING_BREAKOUT")
SEED = 20_260_924
# Window ends: none / rectangle / rectangle / none / rectangle / both / 52-week only /
# rectangle / none / both (the detection ends of this series were listed with the two
# legacy detectors before the points were fixed).
POINTS = [150, 184, 230, 261, 290, 311, 313, 348, 360, 385]


@dataclass(frozen=True)
class DailyBar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def sessions(n: int) -> list[str]:
    """Weekdays from 2024-01-02, every 23rd weekday a holiday (short weeks)."""
    out: list[str] = []
    d = date(2024, 1, 2)
    k = 0
    while len(out) < n:
        if d.weekday() < 5:
            k += 1
            if k % 23:
                out.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    return out


def to_bars(rows: list[list[int]]) -> list[DailyBar]:
    dates = sessions(len(rows))
    return [
        DailyBar(dates[i], float(o), float(h), float(lo), float(c), float(v))
        for i, (o, h, lo, c, v) in enumerate(rows)
    ]


def half_up(x: float) -> int:
    return int(Decimal(x).quantize(Decimal(1), rounding=ROUND_HALF_UP))


def exact_mean_nearest(mean: float, count: int) -> int:
    """The whole-won nearest of a rail mean (half away from zero), from its exact
    ratio: the float is the correctly rounded ``sum / count`` of whole wons."""
    total = round(mean * count)
    q, r = divmod(total, count)
    return q + (1 if 2 * r >= count else 0)


def exact_mean_floor(mean: float, count: int) -> int:
    return round(mean * count) // count


def ma_grid(closes: list[float], value: float | None, up: bool) -> int | None:
    """The port rounds the exact SMA: find the period whose float SMA is ``value``."""
    if value is None:
        return None
    for w in (5, 20, 60, 120, 224):
        if len(closes) >= w:
            total = int(sum(closes[-w:]))
            if total / w == value:
                return -((-total) // w) if up else total // w
    raise AssertionError(f"no period reproduces MA {value}")


def zone_of(kl: KeyLevels, anchor: float | None, atr: float | None) -> list[float] | None:
    if anchor is None or atr is None:
        return None
    zone = nearest_support_zone_below(kl, price=anchor, daily_atr=atr)
    return None if zone is None else [zone[0], zone[1]]


def resolve(kl: KeyLevels, anchor: float | None, atr: float | None) -> dict:
    floor, source = resolve_structure_stop_floor(SPEC, kl, entry_anchor=anchor, daily_atr=atr)
    return {"floor": floor, "source": source, "zone": zone_of(kl, anchor, atr)}


def point(bars: list[DailyBar], end: int) -> dict:
    hist = bars[:end]
    price = hist[-1].close
    atr = wilder_atr(hist, 14)
    weekly_bars = aggregate_weekly(hist) or []
    weekly = compute_weekly_levels(hist, price=price)
    ma = compute_ma_levels(hist, price=price, atr=atr) if atr is not None else None
    lines = compute_trendlines(hist, price=price, atr=atr) if atr is not None else None
    limit_up = compute_limit_up_distance(hist, price=price)

    detections = []
    m = detect_52w_breakout(hist)
    if m is not None and m.is_breakout:
        detections.append({"detector": "MOMENTUM_52W", "resistance": m.high_52w, "support": None,
                           "grid_resistance": int(m.high_52w), "grid_support": None})
    r = detect_rectangle_breakout(hist)
    if r is not None and r.is_rectangle_breakout:
        detections.append({
            "detector": "RECTANGLE", "resistance": r.box_top, "support": r.box_bottom,
            "grid_resistance": exact_mean_nearest(r.box_top, r.top_touches),
            "grid_support": exact_mean_floor(r.box_bottom, r.bottom_touches),
        })
    resistance = max((d["resistance"] for d in detections), default=None)
    supports = [d["support"] for d in detections if d["support"] is not None]
    support = min(supports) if supports else None
    grid_resistance = max((d["grid_resistance"] for d in detections), default=None)
    grid_supports = [d["grid_support"] for d in detections if d["grid_support"] is not None]
    grid_support = min(grid_supports) if grid_supports else None

    prior = hist[-2]
    legacy = {
        "prior_high": prior.high,
        "prior_low": prior.low,
        "prior_close": limit_up.prior_close if limit_up is not None else None,
        "weekly_support": weekly.support if weekly else None,
        "weekly_resistance": weekly.resistance if weekly else None,
        "ma_support": ma.support if ma else None,
        "ma_resistance": ma.resistance if ma else None,
        "trendline_support": lines.support if lines else None,
        "trendline_resistance": lines.resistance if lines else None,
        "support": support,
        "resistance": resistance,
    }
    closes = [b.close for b in hist]
    grid = {
        "prior_high": int(prior.high),
        "prior_low": int(prior.low),
        "prior_close": int(prior.close),
        "weekly_support": None if legacy["weekly_support"] is None else int(legacy["weekly_support"]),
        "weekly_resistance": None if legacy["weekly_resistance"] is None
        else int(legacy["weekly_resistance"]),
        "ma_support": ma_grid(closes, legacy["ma_support"], up=False),
        "ma_resistance": ma_grid(closes, legacy["ma_resistance"], up=True),
        "trendline_support": None if legacy["trendline_support"] is None
        else half_up(legacy["trendline_support"]),
        "trendline_resistance": None if legacy["trendline_resistance"] is None
        else half_up(legacy["trendline_resistance"]),
        "support": grid_support,
        "resistance": grid_resistance,
    }
    # The S04 anchor is the planned entry: the trigger (the merged resistance)
    # rounded to the nearest valid KRX price (trade_plan.py:790,830). Without a
    # detection there is no trigger; the resolution is then exercised at the
    # latest close instead, which is still the same function of (levels, anchor).
    trigger = legacy["resistance"]
    anchor = float(round_to_kr_tick(trigger if trigger is not None else price, "nearest"))
    grid_anchor = (
        float(round_to_kr_tick(grid["resistance"], "nearest"))
        if grid["resistance"] is not None else None
    )
    grid_kl = KeyLevels(**{k: (None if v is None else float(v)) for k, v in grid.items()})
    w1 = [[int(w.open), int(w.high), int(w.low), int(w.close), int(w.volume)] for w in weekly_bars]
    assert w1 == W1_ALL[: len(w1)], end  # every window's weeks are a prefix of the full list
    return {
        "end": end,
        "price": int(price),
        "atr": atr,
        "w1_len": len(w1),
        "weekly_n": weekly.n_weeks if weekly else None,
        "ma_near_periods": list(ma.near_periods) if ma else None,
        "detections": detections,
        "legacy": legacy,
        "grid": grid,
        "anchor": anchor,
        "anchor_is_trigger": trigger is not None,
        "grid_anchor": grid_anchor,
        "legacy_base_low": resolve(KeyLevels(**legacy), anchor, atr),
        "grid_base_low": resolve(grid_kl, anchor, atr),
    }


def weekly_cases() -> list[dict]:
    """Twenty and nineteen completed weeks of a weekly zigzag (the aggregation
    drops the last, in-progress week), and a price sitting exactly on a swing."""
    out = []
    week_closes = [10_000, 10_600, 11_200, 10_500, 9_800, 9_300, 9_900, 10_500, 11_100, 11_700,
                   11_000, 10_300, 9_700, 10_300, 10_900, 11_500, 12_100, 11_400, 10_700, 11_300,
                   11_900]
    rows: list[list[int]] = []
    prev_close = week_closes[0]
    for close in week_closes:
        for day in range(1, 6):
            c = prev_close + (close - prev_close) * day // 5
            o = rows[-1][3] if rows else prev_close
            rows.append([o, max(o, c) + 20, min(o, c) - 20, c, 100_000])
        prev_close = close
    for case_id, weeks, price, note in [
        ("weeks_20", 21, 11_000.0, "20 completed weeks: evaluated"),
        ("weeks_19", 20, 11_000.0, "19 completed weeks: not evaluated"),
        ("price_on_swing_low", 21, None, "price exactly on the highest weekly swing low"),
    ]:
        bars = weekly_bars_input(rows[: weeks * 5])
        agg = aggregate_weekly(bars) or []
        if price is None:
            lows = [w.low for w in agg]
            result = compute_weekly_levels(bars, price=11_000.0)
            price = result.support if result and result.support else min(lows)
        result = compute_weekly_levels(bars, price=price)
        out.append({
            "id": case_id,
            "note": note,
            "w1": [[int(w.open), int(w.high), int(w.low), int(w.close), int(w.volume)] for w in agg],
            "d1_len": len(bars),
            "price": int(price),
            "legacy": None if result is None else {
                "support": result.support, "resistance": result.resistance,
                "n_weeks": result.n_weeks,
            },
        })
    return out


def weekly_bars_input(rows: list[list[int]]) -> list[DailyBar]:
    """Daily bars on Monday-Friday weeks (no holidays), so each week is five bars."""
    start = date(2024, 1, 1)  # a Monday
    out = []
    d = start
    for o, h, lo, c, v in rows:
        while d.weekday() >= 5:
            d += timedelta(days=1)
        out.append(DailyBar(d.strftime("%Y%m%d"), float(o), float(h), float(lo), float(c),
                            float(v)))
        d += timedelta(days=1)
    return out


def ma_cases() -> list[dict]:
    """Closes only: each bar is ``[c, c + 10, c - 10, c, 1000]``."""
    flat = [10_000] * 224
    mixed = [10_000] * 219 + [10_010, 10_020, 10_030, 10_040, 10_055]
    cases = [
        ("gate_at_boundary", flat, 10_200, 100.0, "every MA exactly 2 ATR under price: kept"),
        ("gate_just_outside", flat, 10_200, 99.5, "2 x 99.5 = 199 < 200: all dropped"),
        ("ma_equals_price", flat, 10_000, 100.0, "an MA exactly at price is neither side"),
        ("mixed_sides", mixed, 10_020, 100.0, "MA5 above price, the rest below"),
        ("short_history", mixed[-30:], 10_020, 100.0, "only MA5 and MA20 exist"),
    ]
    out = []
    for case_id, closes, price, atr, note in cases:
        bars = to_bars([[c, c + 10, c - 10, c, 1_000] for c in closes])
        result = compute_ma_levels(bars, price=float(price), atr=atr)
        out.append({
            "id": case_id,
            "note": note,
            "closes": closes,
            "price": price,
            "atr": atr,
            "legacy": None if result is None else {
                "support": result.support, "resistance": result.resistance,
                "near_periods": list(result.near_periods),
            },
        })
    return out


def base_low_cases() -> list[dict]:
    """Key levels given directly; the declared stop source is ``resistance``."""
    cases = [
        ("found_at_cap", {"support": 9_700, "weekly_support": 9_750, "resistance": 10_000},
         10_000, 100.0, "zone [9,700, 9,750], depth 300 = 3.0 ATR: found"),
        ("too_deep_by_one", {"support": 9_699, "weekly_support": 9_749, "resistance": 10_000},
         10_000, 100.0, "depth 301 > 3.0 ATR: declared"),
        ("absent", {"resistance": 10_000, "weekly_resistance": 10_500},
         10_000, 100.0, "nothing below the anchor: declared"),
        ("no_anchor", {"support": 9_800, "resistance": 10_000}, None, 100.0, "no anchor"),
        ("no_atr", {"support": 9_800, "resistance": 10_000}, 10_000, None, "no ATR"),
        ("straddle_skipped", {"support": 9_990, "ma_support": 9_800, "resistance": 10_050},
         10_000, 100.0, "the zone around 9,990 straddles the anchor; 9,800 is taken"),
        ("padded_single_level", {"support": 9_800, "resistance": 10_000}, 10_000, 100.0,
         "one level padded to 0.25 ATR: [9,787.5, 9,812.5]"),
        ("nonpositive_low", {"support": 10, "resistance": 100}, 40, 100.0,
         "padding pushes the low under zero: absent"),
    ]
    out = []
    for case_id, fields, anchor, atr, note in cases:
        kl = KeyLevels(**{k: float(v) for k, v in fields.items()})
        a = None if anchor is None else float(anchor)
        out.append({
            "id": case_id,
            "note": note,
            "levels": fields,
            "anchor": anchor,
            "atr": atr,
            "legacy": resolve(kl, a, atr),
        })
    return out


ROWS = realistic(SEED)
BARS = to_bars(ROWS)
W1_ALL = [
    [int(w.open), int(w.high), int(w.low), int(w.close), int(w.volume)]
    for w in aggregate_weekly(BARS) or []
]


def main() -> None:
    payload = {
        "generated_by": "rust/stock-data/tests/fixtures/gen_key_levels_parity.py",
        "spec": {"strategy_id": SPEC.strategy_id, "stop_source": SPEC.stop_source,
                 "stop_structure": SPEC.stop_structure},
        "seed": SEED,
        "d1": ROWS,
        "w1_all": W1_ALL,
        "points": [point(BARS, end) for end in POINTS],
        "weekly": weekly_cases(),
        "ma": ma_cases(),
        "base_low": base_low_cases(),
    }
    OUT.write_text(dump(payload) + "\n", encoding="utf-8")
    for p in payload["points"]:
        print(p["end"], [d["detector"] for d in p["detections"]], p["legacy_base_low"]["source"],
              p["grid_base_low"]["source"], p["legacy_base_low"]["floor"], p["grid_base_low"]["floor"])
    print(f"wrote {OUT.name}")


if __name__ == "__main__":
    main()
