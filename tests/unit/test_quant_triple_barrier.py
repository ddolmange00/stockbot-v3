"""triple_barrier first-touch labeling (T3/AB-0001 measurement primitive)."""
from __future__ import annotations

import math

import pytest

from engine.shared.quant.triple_barrier import (
    BarrierOutcome,
    Barriers,
    TouchLabel,
    first_touch,
)

# entry 100; upper +5% = 105, lower -3% = 97.


def _b(upper=5.0, lower=-3.0, max_bars=10):
    return Barriers(upper_pct=upper, lower_pct=lower, max_bars=max_bars)


def test_upper_first():
    # bar0 ranges below both; bar1 hits 105.
    out = first_touch(100.0, highs=[103, 106], lows=[99, 104], closes=[102, 105], barriers=_b())
    assert out == BarrierOutcome(TouchLabel.UPPER, 5.0, 1)


def test_lower_first():
    out = first_touch(100.0, highs=[101, 102], lows=[99, 96], closes=[100, 97], barriers=_b())
    assert out == BarrierOutcome(TouchLabel.LOWER, -3.0, 1)


def test_intrabar_both_is_conservative_lower():
    # bar0 spans 95..106 — touches BOTH barriers in one bar → conservative LOWER.
    out = first_touch(100.0, highs=[106], lows=[95], closes=[101], barriers=_b())
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == -3.0
    assert out.touch_index == 0


def test_vertical_no_touch_uses_last_close():
    # never reaches 105 or 97 → vertical at last close 102.5 → +2.5%.
    out = first_touch(100.0, highs=[103, 104], lows=[98, 99], closes=[101, 102.5], barriers=_b(max_bars=10))
    assert out.label is TouchLabel.VERTICAL
    assert out.return_pct == pytest.approx(2.5)
    assert out.touch_index == 1


def test_vertical_capped_by_max_bars():
    # upper would hit at bar2, but max_bars=2 cuts horizon to bars 0,1 → vertical at bar1 close.
    out = first_touch(
        100.0,
        highs=[101, 102, 106],
        lows=[99, 99, 104],
        closes=[100, 101, 105],
        barriers=_b(max_bars=2),
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.return_pct == pytest.approx(1.0)
    assert out.touch_index == 1


def test_earliest_bar_wins():
    # upper hit at bar0 already; later lower must not override.
    out = first_touch(100.0, highs=[106, 102], lows=[99, 96], closes=[105, 97], barriers=_b())
    assert out.label is TouchLabel.UPPER
    assert out.touch_index == 0


def test_no_bars_is_none():
    out = first_touch(100.0, highs=[], lows=[], closes=[], barriers=_b())
    assert out == BarrierOutcome(TouchLabel.NONE, 0.0, -1)


def test_upper_only_barrier():
    b = Barriers(upper_pct=5.0, lower_pct=None, max_bars=10)
    out = first_touch(100.0, highs=[106], lows=[80], closes=[105], barriers=b)
    assert out.label is TouchLabel.UPPER  # no lower barrier → deep low ignored


def test_lower_only_barrier():
    b = Barriers(upper_pct=None, lower_pct=-3.0, max_bars=10)
    out = first_touch(100.0, highs=[200], lows=[96], closes=[97], barriers=b)
    assert out.label is TouchLabel.LOWER  # no upper barrier → high spike ignored


def test_broken_bar_skipped_but_time_advances():
    # bar0 is NaN (skip evaluation), bar1 hits upper. touch_index reflects real bar 1.
    out = first_touch(
        100.0,
        highs=[math.nan, 106],
        lows=[math.nan, 104],
        closes=[math.nan, 105],
        barriers=_b(),
    )
    assert out.label is TouchLabel.UPPER
    assert out.touch_index == 1


def test_all_bars_broken_is_none():
    out = first_touch(100.0, highs=[math.nan], lows=[math.nan], closes=[math.nan], barriers=_b())
    assert out.label is TouchLabel.NONE


def test_return_is_gross_caller_applies_cost():
    # The primitive returns the GROSS barrier return; cost subtraction is the caller's job.
    out = first_touch(100.0, highs=[106], lows=[104], closes=[105], barriers=_b())
    assert out.return_pct == 5.0  # not 5.0 - round_trip


# ---- Codex-found broken-bar / vertical edge cases ----


def test_known_stop_honored_when_high_broken():
    # high=NaN but low=96 confirms the stop touch → LOWER (must not be skipped/optimistic).
    out = first_touch(100.0, highs=[math.nan], lows=[96], closes=[97], barriers=_b())
    assert out.label is TouchLabel.LOWER
    assert out.touch_index == 0


def test_valid_close_counts_when_high_low_broken():
    # bar1 has NaN high/low but a valid close=102 → vertical prices off it.
    out = first_touch(
        100.0, highs=[101, math.nan], lows=[99, math.nan], closes=[100, 102], barriers=_b(max_bars=2)
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.return_pct == pytest.approx(2.0)
    assert out.touch_index == 1  # horizon-1 (time barrier)


def test_upper_suppressed_when_low_unknown_and_stop_exists():
    # high=106 hits upper, but low=NaN → cannot rule out an intrabar stop → NOT labeled UPPER.
    out = first_touch(100.0, highs=[106], lows=[math.nan], closes=[105], barriers=_b())
    assert out.label is TouchLabel.VERTICAL  # conservative: falls through to vertical
    assert out.touch_index == 0


def test_upper_allowed_when_no_lower_barrier_even_if_low_broken():
    b = Barriers(upper_pct=5.0, lower_pct=None, max_bars=10)
    out = first_touch(100.0, highs=[106], lows=[math.nan], closes=[105], barriers=b)
    assert out.label is TouchLabel.UPPER  # no stop to rule out → confirmed upper stands


def test_vertical_index_is_horizon_minus_one_with_trailing_nan_close():
    # last valid close is bar0, but the vertical time barrier elapsed at horizon-1=1.
    out = first_touch(
        100.0, highs=[103, math.nan], lows=[98, math.nan], closes=[102, math.nan], barriers=_b(max_bars=2)
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.return_pct == pytest.approx(2.0)  # priced at last valid close (bar0)
    assert out.touch_index == 1                  # but time barrier index = horizon-1


# ---- validation guards ----


def test_entry_price_guard():
    with pytest.raises(ValueError):
        first_touch(0.0, highs=[1], lows=[1], closes=[1], barriers=_b())
    with pytest.raises(ValueError):
        first_touch(math.inf, highs=[1], lows=[1], closes=[1], barriers=_b())


def test_unequal_lengths_guard():
    with pytest.raises(ValueError):
        first_touch(100.0, highs=[1, 2], lows=[1], closes=[1, 2], barriers=_b())


def test_barriers_validation():
    with pytest.raises(ValueError):
        Barriers(upper_pct=-1.0, lower_pct=-3.0, max_bars=5)   # upper must be positive
    with pytest.raises(ValueError):
        Barriers(upper_pct=5.0, lower_pct=3.0, max_bars=5)     # lower must be negative
    with pytest.raises(ValueError):
        Barriers(upper_pct=None, lower_pct=None, max_bars=5)   # need at least one
    with pytest.raises(ValueError):
        Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=0)    # max_bars >= 1
    with pytest.raises(ValueError):
        Barriers(upper_pct=5.0, lower_pct=-100.0, max_bars=5)  # lower_pct <= -100 = impossible stop
    with pytest.raises(ValueError):
        Barriers(upper_pct=5.0, lower_pct=-150.0, max_bars=5)


# ── gap-through stop fill honesty (deep-review 2026-06-10 MAJOR) ──────────────────────


def test_lower_gap_through_open_reprices_loss_at_open():
    # entry 100, stop -3% (level 97). Next bar OPENS at 88 (gap-down through the stop):
    # the realizable exit is the open, not the stop level -> -12%, never -3%.
    out = first_touch(
        100.0, highs=[89.0], lows=[85.0], closes=[86.0],
        barriers=Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=5),
        opens=[88.0],
    )
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == -12.0


def test_lower_intrabar_touch_keeps_stop_level_price():
    # Open ABOVE the stop (no gap): an intrabar stop hit fills ~at the stop level -> lower_pct.
    out = first_touch(
        100.0, highs=[101.0], lows=[96.0], closes=[98.0],
        barriers=Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=5),
        opens=[100.0],
    )
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == -3.0


def test_lower_without_opens_keeps_legacy_stop_level():
    # opens omitted -> prior behavior (stop-level credit), documented bar-level limitation.
    out = first_touch(
        100.0, highs=[89.0], lows=[85.0], closes=[86.0],
        barriers=Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=5),
    )
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == -3.0


def test_upper_gap_up_stays_at_target_conservative():
    # Gap-up THROUGH the target fills BETTER than the target; crediting the target is the
    # conservative side -> intentionally unchanged (asymmetry documented).
    out = first_touch(
        100.0, highs=[110.0], lows=[107.5], closes=[109.0],
        barriers=Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=5),
        opens=[108.0],
    )
    assert out.label is TouchLabel.UPPER
    assert out.return_pct == 5.0


def test_opens_length_mismatch_raises():
    with pytest.raises(ValueError):
        first_touch(
            100.0, highs=[101.0], lows=[99.0], closes=[100.0],
            barriers=Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=5),
            opens=[100.0, 100.0],
        )
