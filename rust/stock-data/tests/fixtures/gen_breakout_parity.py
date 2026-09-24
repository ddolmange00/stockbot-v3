"""Regenerate ``breakout_parity.json`` — the legacy verdicts that
``stock_data::structure::breakout`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_breakout_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``detect_52w_breakout`` — stockbot/strategies/signals/specialists/momentum.py:78-116
* ``detect_rectangle_breakout`` — stockbot/strategies/signals/specialists/rectangle_breakout.py:157-283
* ``is_stale_breakout`` — stockbot/scenario/scenario_template.py:292-311

Inputs are whole-won KR prices (scale 0): Python receives them as floats, which is
exactly what the legacy code computes on. The file holds

* ``series`` — named bar arrays ``[open, high, low, close, volume]``, oldest first;
* ``momentum`` / ``rectangle`` — boundary cases: a series slice ``[start, end)``,
  bar ``patches`` ``[index, open, high, low, close, volume]`` applied before
  slicing, optional parameter overrides, and the legacy result (``null`` = the
  legacy ``None``, i.e. not evaluated);
* ``sweeps`` — two seeded, regime-switching "realistic" series judged at every
  window end (compact rows, columns in ``sweep_columns``), so the detectors meet
  swings and rails nobody placed by hand;
* ``stale`` — curated ``is_stale_breakout`` cases;
* ``boundary_scan`` — every exact decimal boundary in a price range for the three
  price thresholds, with the legacy float verdict where it disagrees with the
  exact one. The rectangle confirm is expected to disagree: ``1.0 + 0.005`` is
  ``1.00499999999999989...`` in binary, so a close equal to ``box_top x 1.005``
  passes the legacy ``close <= confirm_level`` test as a breakout.

Floats are written as their ``repr`` strings (see ``dump``). Deterministic:
re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import math
import random
import sys
from dataclasses import dataclass
from datetime import date, timedelta
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.markets.kr.kr_tick import round_to_kr_tick  # noqa: E402
from stockbot.scenario.scenario_template import (  # noqa: E402
    STALE_BREAKOUT_PCT_SWING,
    is_stale_breakout,
)
from stockbot.strategies.signals.specialists.momentum import (  # noqa: E402
    MomentumParams,
    detect_52w_breakout,
)
from stockbot.strategies.signals.specialists.rectangle_breakout import (  # noqa: E402
    RectangleParams,
    detect_rectangle_breakout,
)

OUT = HERE / "breakout_parity.json"


@dataclass(frozen=True)
class DailyBar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def weekdays(n: int, start: date = date(2024, 1, 2)) -> list[str]:
    out: list[str] = []
    d = start
    while len(out) < n:
        if d.weekday() < 5:
            out.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    return out


def to_bars(rows: list[list[int]]) -> list[DailyBar]:
    dates = weekdays(len(rows))
    return [
        DailyBar(dates[i], float(o), float(h), float(lo), float(c), float(v))
        for i, (o, h, lo, c, v) in enumerate(rows)
    ]


def bar_row(o: int, c: int, wick: int, v: int) -> list[int]:
    return [o, max(o, c) + wick, min(o, c) - wick, c, v]


def check_rows(rows: list[list[int]]) -> None:
    for o, h, lo, c, v in rows:
        assert 0 < lo <= min(o, c) and h >= max(o, c) and v >= 0, (o, h, lo, c, v)


def apply(rows: list[list[int]], patches: list[list[int]]) -> list[list[int]]:
    out = [list(r) for r in rows]
    for idx, o, h, lo, c, v in patches:
        out[idx] = [o, h, lo, c, v]
    check_rows(out)
    return out


# ── hand-built series ────────────────────────────────────────────────────────


def momentum_base() -> list[list[int]]:
    """260 bars: a rise 7,000 -> 9,300 (bars 0-228) with one 10,000 spike high on
    bar 150, a tight 30-bar base around 9,800 (bars 229-258) and a bullish
    3x-volume close of 9,950 on bar 259 — a 52-week breakout on every axis."""
    rows: list[list[int]] = []
    prev = 7_000
    for i in range(229):
        close = 7_000 + (i * 2_300) // 228
        close -= close % 10
        rows.append(bar_row(prev, close, 30, 100_000 + (i % 5) * 2_000))
        prev = close
    rows[150][1] = 10_000
    base = [9_760, 9_800, 9_840, 9_820, 9_780, 9_800]
    for k in range(30):
        i = 229 + k
        close = base[k % len(base)]
        rows.append(bar_row(prev, close, 20, 100_000 + (i % 5) * 2_000))
        prev = close
    rows.append([9_800, 9_960, 9_790, 9_950, 300_000])
    check_rows(rows)
    assert len(rows) == 260
    return rows


def momentum_cv() -> list[list[int]]:
    """260 bars whose 30-close base has a sample CV of exactly 0.06: mean 5,000,
    deviations {+-300 x 12, +-450, +-150, 0, 0} (squares sum 2,610,000 = 29 x 300^2).
    The base bars are flat (O = H = L = C), so the 52-week high is the base's 5,450."""
    rows: list[list[int]] = []
    prev = 4_000
    for i in range(229):
        close = 4_000 + (i * 900) // 228
        close -= close % 10
        rows.append(bar_row(prev, close, 20, 100_000 + (i % 5) * 2_000))
        prev = close
    base = [5_300, 4_700] * 12 + [5_450, 4_550, 5_150, 4_850, 5_000, 5_000]
    for k, close in enumerate(base):
        rows.append([close, close, close, close, 100_000 + ((229 + k) % 5) * 2_000])
    rows.append([5_300, 5_410, 5_290, 5_400, 300_000])
    check_rows(rows)
    assert len(rows) == 260
    return rows


# Every box series has the same layout: 49 lead bars (0-48) rising into the box,
# the box's first swing low on bar 49, fifteen five-bar legs (bars 50-124: a swing
# high on bars 54, 64, ..., 124 and a swing low on 59, 69, ..., 119), three bars off
# the last high (125-127) and the judged bar 128. The last 80 bars (49-128) are the
# base window, so the zigzag starts exactly on the first swing low.
BOX_LEN = 129
BOX_HIGHS = [54 + 10 * k for k in range(8)]
BOX_LOWS = [49 + 10 * k for k in range(8)]


def box_series(
    lead_from: int,
    lows: list[int],
    highs: list[int],
    wick: int,
    after: list[int],
    judged: list[int],
) -> list[list[int]]:
    """The layout above: lead closes rise from ``lead_from`` to ``lows[0] + 50``;
    swing low ``k`` prints ``lows[k]`` and swing high ``k`` prints ``highs[k]``."""
    volume = 150_000
    rows: list[list[int]] = []
    prev = lead_from
    target = lows[0] + 50
    for i in range(49):
        close = lead_from + (i * (target - lead_from)) // 48
        rows.append(bar_row(prev, close, wick, volume))
        prev = close
    close = lows[0] + 2 * wick
    rows.append([prev, max(prev, close) + wick, lows[0], close, volume])
    prev = close
    pivots: list[tuple[int, bool]] = []
    for k in range(8):
        pivots.append((highs[k], True))
        if k < 7:
            pivots.append((lows[k + 1], False))
    start = lows[0]
    for value, is_high in pivots:
        for j in range(1, 6):
            if j < 5:
                close = start + (value - start) * j // 5
                rows.append(bar_row(prev, close, wick, volume))
            elif is_high:
                close = value - 2 * wick
                rows.append([prev, value, min(prev, close) - wick, close, volume])
            else:
                close = value + 2 * wick
                rows.append([prev, max(prev, close) + wick, value, close, volume])
            prev = close
        start = value
    for close in after:
        rows.append(bar_row(prev, close, wick, volume))
        prev = close
    rows.append(judged)
    check_rows(rows)
    assert len(rows) == BOX_LEN, len(rows)
    for k, i in enumerate(BOX_HIGHS):
        assert rows[i][1] == highs[k], (i, rows[i])
    for k, i in enumerate(BOX_LOWS):
        assert rows[i][2] == lows[k], (i, rows[i])
    return rows


def rectangle_base() -> list[list[int]]:
    """A 9,000/10,000 box; the judged bar closes 10,100 (> 10,000 x 1.005)."""
    return box_series(
        7_000, [9_000] * 8, [10_000] * 8, 5, [9_800, 9_600, 9_400],
        [9_400, 10_110, 9_390, 10_100, 450_000],
    )


def rectangle_alternation() -> list[list[int]]:
    """The base box with its fourth swing low (bar 79) at 9,500 — 5.6 % above the
    9,000 rail, so two top-rail highs meet with no rail low between them."""
    lows = [9_000] * 8
    lows[3] = 9_500
    return box_series(
        7_000, lows, [10_000] * 8, 5, [9_800, 9_600, 9_400],
        [9_400, 10_110, 9_390, 10_100, 450_000],
    )


def rectangle_refine() -> list[list[int]]:
    """Swing highs 9,600, 10,000 and six at 10,400. Seeded at 10,000 all eight lie
    within 4 % of the seed, but 9,600 is 6.3 % under their 10,250 mean, so the
    re-filter drops it: the top rail is the other seven (mean 10,342.857...)."""
    return box_series(
        7_000, [9_000] * 8, [9_600, 10_000] + [10_400] * 6, 5, [10_200, 10_000, 9_800],
        [9_800, 10_510, 9_790, 10_500, 450_000],
    )


def rectangle_narrow() -> list[list[int]]:
    """A 10,000/10,400 box (width exactly 0.04); read with a 1 % zigzag."""
    return box_series(
        9_000, [10_000] * 8, [10_400] * 8, 2, [10_320, 10_240, 10_160],
        [10_160, 10_520, 10_150, 10_500, 450_000],
    )


def rectangle_wide() -> list[list[int]]:
    """A 10,000/13,500 box (width exactly 0.35) with the default zigzag."""
    return box_series(
        8_000, [10_000] * 8, [13_500] * 8, 10, [12_800, 12_100, 11_400],
        [11_400, 13_700, 11_390, 13_600, 450_000],
    )


def rectangle_staircase() -> list[list[int]]:
    """Swing highs stepping up 6 % a cycle: no two within 4 % of each other, so
    the top rail is a single swing."""
    highs = [10_000]
    for _ in range(7):
        highs.append(highs[-1] * 106 // 100)
    top = highs[-1]
    return box_series(
        7_000, [9_000] * 8, highs, 5, [top - 200, top - 400, top - 600],
        [top - 600, top + 410, top - 610, top + 400, 450_000],
    )


# ── seeded "realistic" series ────────────────────────────────────────────────


def realistic(seed: int) -> list[list[int]]:
    """A seeded, regime-switching KR-style path on the tick grid: trends, boxes
    that oscillate between two levels, a tight base under the high, breakouts on
    heavy volume, a pullback."""
    rng = random.Random(seed)
    regimes = [
        ("trend", 120, 0.0015, 0.014),
        ("box", 60, 0.0, 0.0),
        ("breakout", 3, 0.03, 0.01),
        ("trend", 45, 0.0012, 0.013),
        ("pullback", 20, -0.004, 0.012),
        ("trend", 30, 0.004, 0.01),
        ("base", 32, 0.0, 0.004),
        ("breakout", 3, 0.035, 0.008),
        ("trend", 20, 0.001, 0.015),
        ("box", 50, 0.0, 0.0),
        ("breakout", 2, 0.03, 0.01),
    ]
    rows: list[list[int]] = []
    price = 8_000.0 + rng.randrange(0, 4_000)
    prev_close = int(round_to_kr_tick(price, "nearest"))
    for kind, length, drift, vol in regimes:
        center = price
        amp = price * 0.05
        for k in range(length):
            if kind == "box":
                phase = 2 * math.pi * k / 11.0
                price = max(1_000.0, center + amp * math.sin(phase) + rng.gauss(0, center * 0.004))
                volume = int(rng.lognormvariate(math.log(180_000), 0.25))
            else:
                price = max(1_000.0, price * (1.0 + rng.gauss(drift, vol)))
                mean_volume = 560_000 if kind == "breakout" else 180_000
                volume = int(rng.lognormvariate(math.log(mean_volume), 0.25))
            close = int(round_to_kr_tick(price, "nearest"))
            open_ = int(round_to_kr_tick(max(1_000.0, prev_close * (1.0 + rng.gauss(0, 0.004))), "nearest"))
            span = abs(rng.gauss(0, 0.008)) * close
            high = int(round_to_kr_tick(max(open_, close) + span, "up"))
            low = int(round_to_kr_tick(max(1_000.0, min(open_, close) - span), "down"))
            rows.append([open_, high, low, close, volume])
            prev_close = close
    check_rows(rows)
    return rows


# ── legacy results ───────────────────────────────────────────────────────────


def momentum_result(bars: list[DailyBar], params: MomentumParams | None) -> dict | None:
    r = detect_52w_breakout(bars, params)
    if r is None:
        return None
    return {
        "is_breakout": r.is_breakout,
        "close": int(r.close),
        "high_52w": int(r.high_52w),
        "base_cv": r.base_cv,
        "vrat": r.vrat,
        "reasons": list(r.reasons),
    }


def rectangle_result(bars: list[DailyBar], params: RectangleParams | None) -> dict | None:
    r = detect_rectangle_breakout(bars, params)
    if r is None:
        return None
    return {
        "is_rectangle_breakout": r.is_rectangle_breakout,
        "near_breakout": r.near_breakout,
        "state": r.state,
        "box_top": r.box_top,
        "box_bottom": r.box_bottom,
        "box_width_pct": r.box_width_pct,
        "box_length_bars": r.box_length_bars,
        "top_touches": r.top_touches,
        "bottom_touches": r.bottom_touches,
        "top_dispersion_pct": r.top_dispersion_pct,
        "bottom_dispersion_pct": r.bottom_dispersion_pct,
        "alternation_ok": r.alternation_ok,
        "close": int(r.close),
        "close_vs_top_pct": r.close_vs_top_pct,
        "breakout_margin_pct": r.breakout_margin_pct,
        "ma_trend": r.ma_trend,
        "reasons": list(r.reasons),
    }


SERIES = {
    "momentum_base": momentum_base(),
    "momentum_cv": momentum_cv(),
    "rectangle_base": rectangle_base(),
    "rectangle_alternation": rectangle_alternation(),
    "rectangle_refine": rectangle_refine(),
    "rectangle_narrow": rectangle_narrow(),
    "rectangle_wide": rectangle_wide(),
    "rectangle_staircase": rectangle_staircase(),
}


def case_bars(case: dict) -> list[DailyBar]:
    rows = apply(SERIES[case["series"]], case["patches"])
    return to_bars(rows[case["start"] : case["end"]])


def momentum_cases() -> list[dict]:
    m = SERIES["momentum_base"]
    v20 = sum(r[4] for r in m[239:259])
    assert v20 % 10 == 0
    cv = SERIES["momentum_cv"]
    hi, lo = 229 + 24, 229 + 25  # the 5,450 and 4,550 base closes
    cases = [
        ("detected", "momentum_base", 0, 260, [], "every axis passes"),
        ("proximity_at_boundary", "momentum_base", 0, 260,
         [[259, 9_800, 9_910, 9_790, 9_900, 300_000]], "close = 10,000 x 0.99 exactly: passes"),
        ("proximity_one_below", "momentum_base", 0, 260,
         [[259, 9_800, 9_910, 9_790, 9_899, 300_000]], "one won under 9,900: fails"),
        ("close_equals_open", "momentum_base", 0, 260,
         [[259, 9_950, 9_960, 9_790, 9_950, 300_000]], "close = open is not bullish"),
        ("close_one_above_open", "momentum_base", 0, 260,
         [[259, 9_949, 9_960, 9_790, 9_950, 300_000]], "close = open + 1 is bullish"),
        ("vrat_at_boundary", "momentum_base", 0, 260,
         [[259, 9_800, 9_960, 9_790, 9_950, v20 // 10]], "volume = 2 x mean(prior 20): passes"),
        ("vrat_one_below", "momentum_base", 0, 260,
         [[259, 9_800, 9_960, 9_790, 9_950, v20 // 10 - 1]], "one share under: fails"),
        ("zero_volume_baseline", "momentum_base", 0, 260,
         [[i, *m[i][:4], 0] for i in range(239, 259)], "no positive baseline: not evaluated"),
        ("judged_bar_high_excluded", "momentum_base", 0, 260,
         [[259, 9_800, 12_000, 9_790, 9_950, 300_000]],
         "the judged bar's own high is not its 52-week high"),
        ("warmup_252", "momentum_base", 8, 260, [], "exactly min_bars: evaluated"),
        ("warmup_251", "momentum_base", 9, 260, [], "one bar short: not evaluated"),
        ("cv_at_boundary", "momentum_cv", 0, 260, [], "base CV = 0.06 exactly: not tight"),
        ("cv_just_inside", "momentum_cv", 0, 260,
         [[hi, 5_440, 5_440, 5_440, 5_440, cv[hi][4]], [lo, 4_560, 4_560, 4_560, 4_560, cv[lo][4]]],
         "deviations +-450 -> +-440: CV 0.0598, tight"),
    ]
    out = []
    for case_id, series, start, end, patches, note in cases:
        case = {"id": case_id, "series": series, "start": start, "end": end,
                "patches": patches, "note": note}
        case["legacy"] = momentum_result(case_bars(case), None)
        out.append(case)
    return out


NARROW = {"reversal_min_pct": 0.01, "reversal_atr_mult": 0.0}


def rectangle_cases() -> list[dict]:
    j = BOX_LEN - 1
    base = SERIES["rectangle_base"]
    narrow = SERIES["rectangle_narrow"]
    wide = SERIES["rectangle_wide"]
    h2, h4, l2 = BOX_HIGHS[1], BOX_HIGHS[3], BOX_LOWS[2]
    cases = [
        ("breakout", "rectangle_base", [], None, "close 10,100 > 10,050"),
        ("confirm_exact", "rectangle_base",
         [[j, 9_400, 10_060, 9_390, 10_050, 450_000]], None,
         "close = 10,000 x 1.005 exactly: the exact rule says no breakout, the legacy float yes"),
        ("confirm_one_above", "rectangle_base",
         [[j, 9_400, 10_060, 9_390, 10_051, 450_000]], None, "one won above the confirm level"),
        ("confirm_one_below", "rectangle_base",
         [[j, 9_400, 10_060, 9_390, 10_049, 450_000]], None, "one won below the confirm level"),
        ("above_box", "rectangle_base",
         [[j, 9_400, 10_040, 9_390, 10_030, 450_000]], None, "over the top, not confirmed"),
        ("near_top_boundary", "rectangle_base",
         [[j, 9_400, 9_710, 9_390, 9_700, 450_000]], None, "close = top x 0.97 exactly: near_top"),
        ("in_box", "rectangle_base",
         [[j, 9_400, 9_710, 9_390, 9_699, 450_000]], None, "one won under the near band"),
        ("below_box", "rectangle_base",
         [[j, 9_400, 9_410, 8_990, 8_999, 450_000]], None, "under the bottom rail and the MA"),
        ("trend_filter_off", "rectangle_base",
         [[j, 9_400, 9_410, 8_990, 8_999, 450_000]], {"use_trend_filter": False},
         "the same bar with the stage filter off"),
        ("uneven_top_rail", "rectangle_base",
         [[h2, base[h2][0], 10_010, base[h2][2], base[h2][3], base[h2][4]],
          [h4, base[h4][0], 10_005, base[h4][2], base[h4][3], base[h4][4]],
          [j, 9_400, 10_060, 9_390, 10_052, 450_000]], None,
         "top rail mean 10,001.875: confirm 10,051.884, close 10,052 breaks"),
        ("uneven_top_rail_short", "rectangle_base",
         [[h2, base[h2][0], 10_010, base[h2][2], base[h2][3], base[h2][4]],
          [h4, base[h4][0], 10_005, base[h4][2], base[h4][3], base[h4][4]],
          [j, 9_400, 10_060, 9_390, 10_051, 450_000]], None,
         "the same rails, close 10,051 does not"),
        ("half_tick_top_rail", "rectangle_base",
         [[h2, base[h2][0], 10_001, base[h2][2], base[h2][3], base[h2][4]]], None,
         "top rail mean 10,000.125: the breakout level rounds to 10,000"),
        ("uneven_bottom_rail", "rectangle_base",
         [[l2, base[l2][0], base[l2][1], 9_005, base[l2][3], base[l2][4]]], None,
         "bottom rail mean 9,000.625: the base low rounds down to 9,000"),
        ("broken_alternation", "rectangle_alternation", [], None,
         "one swing low lifted out of the bottom rail"),
        ("refined_rail", "rectangle_refine", [], None,
         "the mean re-filter drops a swing the seed admitted"),
        ("narrow_at_boundary", "rectangle_narrow", [], NARROW,
         "width = 400 / 10,000 = 0.04 exactly: not too narrow"),
        ("narrow_one_below", "rectangle_narrow",
         [[i, narrow[i][0], 10_399, narrow[i][2], narrow[i][3], narrow[i][4]] for i in BOX_HIGHS],
         NARROW, "top 10,399: too narrow"),
        ("wide_at_boundary", "rectangle_wide", [], None,
         "width = 3,500 / 10,000 = 0.35 exactly: not too wide"),
        ("wide_one_above", "rectangle_wide",
         [[i, wide[i][0], 13_501, wide[i][2], wide[i][3], wide[i][4]] for i in BOX_HIGHS],
         None, "top 13,501: too wide"),
        ("staircase", "rectangle_staircase", [], None,
         "no two highs within 4 %: a one-swing top rail"),
    ]
    out = []
    for case_id, series, patches, params, note in cases:
        case = {"id": case_id, "series": series, "start": 0, "end": BOX_LEN,
                "patches": patches, "params": params, "note": note}
        rp = RectangleParams(**params) if params else None
        case["legacy"] = rectangle_result(case_bars(case), rp)
        out.append(case)
    for case_id, start, patches, note in [
        ("warmup_60", BOX_LEN - 60, [], "exactly min_bars: evaluated"),
        ("warmup_59", BOX_LEN - 59, [], "one bar short: not evaluated"),
        ("flat_no_swings", 0, [[i, 9_000, 9_010, 8_990, 9_000, 1_000] for i in range(BOX_LEN)],
         "no reversal anywhere: no rail, not evaluated"),
    ]:
        case = {"id": case_id, "series": "rectangle_base", "start": start, "end": BOX_LEN,
                "patches": patches, "params": None, "note": note}
        case["legacy"] = rectangle_result(case_bars(case), None)
        out.append(case)
    return out


SWEEP_COLUMNS = {
    "momentum": ["end", "is_breakout", "high_52w", "base_cv", "vrat", "reasons"],
    "rectangle": ["end", "is_rectangle_breakout", "state", "box_top", "box_bottom",
                  "top_touches", "bottom_touches", "box_length_bars", "reasons"],
}


def sweeps() -> list[dict]:
    out = []
    for seed in (20_260_924, 7_331):
        rows = realistic(seed)
        bars = to_bars(rows)
        momentum = []
        for end in range(MomentumParams().breakout_min_bars - 1, len(bars) + 1):
            r = detect_52w_breakout(bars[:end])
            momentum.append([end] if r is None else [
                end, r.is_breakout, int(r.high_52w), r.base_cv, r.vrat, ",".join(r.reasons)])
        rectangle = []
        for end in range(RectangleParams().min_bars - 1, len(bars) + 1):
            r = detect_rectangle_breakout(bars[:end])
            rectangle.append([end] if r is None else [
                end, r.is_rectangle_breakout, r.state, r.box_top, r.box_bottom, r.top_touches,
                r.bottom_touches, r.box_length_bars, ",".join(r.reasons)])
        out.append({"seed": seed, "rows": rows, "momentum": momentum, "rectangle": rectangle})
    return out


STALE = Fraction(str(STALE_BREAKOUT_PCT_SWING))
PROXIMITY = Fraction(str(MomentumParams().breakout_proximity))
CONFIRM = Fraction(1) + Fraction(str(RectangleParams().confirm_pct))


def exact_stale(last: Fraction, level: Fraction) -> bool:
    return last > level and (last - level) / last > STALE


def stale_rows() -> list[dict]:
    cases = [
        (10_000, 9_000, 0, "excess = 10 % exactly: not stale"),
        (10_001, 9_000, 0, "just past 10 %: stale"),
        (9_000, 9_000, 0, "at the entry"),
        (8_000, 9_000, 0, "below the entry: still waiting"),
        (20_000, 9_000, 0, "far above"),
        (1_000_000, 900_000, 2, "10,000.00 over 9,000.00 exactly: not stale"),
        (1_000_001, 900_000, 2, "one cent past: stale"),
    ]
    out = []
    for last_raw, level_raw, scale, note in cases:
        legacy = is_stale_breakout(last_raw / 10**scale, level_raw / 10**scale)
        exact = exact_stale(Fraction(last_raw, 10**scale), Fraction(level_raw, 10**scale))
        assert legacy == exact, (last_raw, level_raw, scale)
        out.append({"last": {"raw": last_raw, "scale": scale},
                    "level": {"raw": level_raw, "scale": scale},
                    "legacy": legacy, "note": note})
    return out


SAMPLE = 12


def record(tally: dict, row: dict) -> None:
    tally["divergent"] += 1
    if len(tally["sample"]) < SAMPLE:
        tally["sample"].append(row)


def boundary_scan() -> dict:
    """Exact decimal boundaries of the three price thresholds, and the legacy
    float verdict wherever it disagrees (legacy expressions verbatim). Each tally
    keeps the count and the first few disagreements."""
    proximity = MomentumParams().breakout_proximity
    prox = {"checked": 0, "divergent": 0, "sample": []}
    for high in range(1, 400_001):
        close = Fraction(high) * PROXIMITY
        if close.denominator != 1:
            continue
        prox["checked"] += 1
        if not float(close) >= float(high) * proximity:  # momentum.py:99
            record(prox, {"high": high, "close": int(close)})
    confirm_pct = RectangleParams().confirm_pct
    confirm = {"checked": 0, "divergent": 0, "sample": []}
    for count in (1, 2, 3):
        for total in range(count, 1_200_001):
            close = Fraction(total, count) * CONFIRM
            if close.denominator != 1:
                continue
            confirm["checked"] += 1
            box_top = total / count  # statistics.mean of whole-won floats: correctly rounded
            if not float(close) <= box_top * (1.0 + confirm_pct):  # :223,244 — a breakout
                record(confirm, {"sum": total, "count": count, "close": int(close)})
    stale = {}
    for scale in (0, 2):
        tally = {"checked": 0, "divergent": 0, "sample": []}
        for level in range(1, 400_001):
            raw = Fraction(level) / (1 - STALE)
            if raw.denominator != 1:
                continue
            tally["checked"] += 1
            last = Fraction(int(raw), 10**scale)
            legacy = is_stale_breakout(int(raw) / 10**scale, level / 10**scale)
            if legacy != exact_stale(last, Fraction(level, 10**scale)):
                record(tally, {"last": int(raw), "level": level, "legacy": legacy})
        stale[f"scale_{scale}"] = tally
    return {
        "ranges": "proximity: high 1..=400000 (scale 0); confirm: rail sums 1..=1200000 of "
        "1-3 swings (scale 0); stale: level raw 1..=400000 at scales 0 and 2",
        "proximity": prox,
        "rectangle_confirm": confirm,
        "stale": stale,
    }


# ── output ───────────────────────────────────────────────────────────────────


def dump(value, indent: int = 0) -> str:
    """JSON with one bar / one sweep row per line, so diffs stay readable.

    Every float is written as its ``repr`` **string**: the Rust goldens compare
    statistics bit for bit, and ``serde_json``'s default number parser is not
    correctly rounded (it can land one ulp off), while ``str::parse::<f64>`` is.
    """
    pad = "  " * indent
    if isinstance(value, float):
        return json.dumps(repr(value))
    if isinstance(value, dict):
        if not value:
            return "{}"
        items = [f"{pad}  {json.dumps(k)}: {dump(v, indent + 1)}" for k, v in value.items()]
        return "{\n" + ",\n".join(items) + f"\n{pad}}}"
    if isinstance(value, list):
        if not value:
            return "[]"
        if all(not isinstance(v, (dict, list)) for v in value):
            return "[" + ", ".join(dump(v) for v in value) + "]"
        if all(
            isinstance(v, list) and all(not isinstance(x, (dict, list)) for x in v)
            for v in value
        ):
            rows = [f"{pad}  {dump(v)}" for v in value]
            return "[\n" + ",\n".join(rows) + f"\n{pad}]"
        items = [f"{pad}  {dump(v, indent + 1)}" for v in value]
        return "[\n" + ",\n".join(items) + f"\n{pad}]"
    return json.dumps(value)


def main() -> None:
    sweep = sweeps()
    payload = {
        "generated_by": "rust/stock-data/tests/fixtures/gen_breakout_parity.py",
        "python_source": [
            "stockbot/strategies/signals/specialists/momentum.py::detect_52w_breakout",
            "stockbot/strategies/signals/specialists/rectangle_breakout.py::detect_rectangle_breakout",
            "stockbot/scenario/scenario_template.py::is_stale_breakout",
        ],
        "momentum_params": vars(MomentumParams()),
        "rectangle_params": vars(RectangleParams()),
        "stale_breakout_pct_swing": STALE_BREAKOUT_PCT_SWING,
        "series": SERIES,
        "momentum": momentum_cases(),
        "rectangle": rectangle_cases(),
        "sweep_columns": SWEEP_COLUMNS,
        "sweeps": sweep,
        "stale": stale_rows(),
        "boundary_scan": boundary_scan(),
    }
    OUT.write_text(dump(payload) + "\n", encoding="utf-8")
    scan = payload["boundary_scan"]
    for s in sweep:
        m_hits = sum(1 for r in s["momentum"] if len(r) > 1 and r[1])
        m_eval = sum(1 for r in s["momentum"] if len(r) > 1)
        r_hits = sum(1 for r in s["rectangle"] if len(r) > 1 and r[1])
        r_eval = sum(1 for r in s["rectangle"] if len(r) > 1)
        print(f"seed {s['seed']}: {len(s['rows'])} bars; momentum {m_hits}/{m_eval} evaluated "
              f"windows break out; rectangle {r_hits}/{r_eval}")
    print(
        f"wrote {OUT.name}: proximity {scan['proximity']['checked']} "
        f"(divergent {scan['proximity']['divergent']}), rectangle confirm "
        f"{scan['rectangle_confirm']['checked']} (divergent {scan['rectangle_confirm']['divergent']}), "
        + ", ".join(
            f"stale {k} {v['checked']} (divergent {v['divergent']})"
            for k, v in scan["stale"].items()
        )
    )


if __name__ == "__main__":
    main()
