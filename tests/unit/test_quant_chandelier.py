"""Chandelier ATR trailing-stop exit (pure forward labeler) — V2 chandelier_exit port."""
from __future__ import annotations

import pytest

from engine.shared.quant.chandelier import (
    TIER_ATR_MULT,
    ChandelierOutcome,
    ChandelierParams,
    chandelier_exit_outcome,
    chandelier_stop,
    tier_atr_mult,
)
from engine.shared.quant.triple_barrier import TouchLabel

# ── tier multipliers (V2 verbatim) ───────────────────────────────────────────────────


def test_tier_mults_match_v2():
    assert TIER_ATR_MULT == {
        "mega": 3.0, "large": 2.7, "mid": 2.5, "small": 2.0, "micro": 1.7, "unknown": 2.5,
    }


def test_tier_atr_mult_none_and_unknown_default_to_mid():
    assert tier_atr_mult(None) == 2.5
    assert tier_atr_mult("nonexistent") == 2.5
    assert tier_atr_mult("micro") == 1.7


def test_tier_overrides_manual_mult():
    p = ChandelierParams(period=3, atr_mult=99.0, tier="micro")
    assert p.effective_mult() == 1.7  # tier wins over the manual 99.0 (V2 rule)


def test_params_validation():
    with pytest.raises(ValueError):
        ChandelierParams(period=0)
    with pytest.raises(ValueError):
        ChandelierParams(atr_mult=0.0)
    with pytest.raises(ValueError):
        ChandelierParams(atr_mult=float("nan"))


# ── chandelier_stop (single-point, hand-computed) ────────────────────────────────────


def test_chandelier_stop_known_value():
    # period=3, mult=2.0. 4 bars; each true range = 1.0 → ATR seed = 1.0.
    # HH over last 3 = 13. stop = 13 - 2.0*1.0 = 11.0.
    H = [10, 11, 12, 13]
    L = [9, 10, 11, 12]
    C = [10, 11, 12, 13]
    assert chandelier_stop(H, L, C, ChandelierParams(period=3, atr_mult=2.0)) == pytest.approx(11.0)


def test_chandelier_stop_insufficient_bars_is_none():
    # need period+1 = 4 bars; 3 given → None (honest, not fabricated).
    assert chandelier_stop([10, 11, 12], [9, 10, 11], [10, 11, 12], ChandelierParams(period=3)) is None


def test_chandelier_stop_non_finite_is_none():
    H = [10, 11, float("nan"), 13]
    L = [9, 10, 11, 12]
    C = [10, 11, 12, 13]
    assert chandelier_stop(H, L, C, ChandelierParams(period=3, atr_mult=2.0)) is None


def test_chandelier_stop_unequal_length_raises():
    with pytest.raises(ValueError):
        chandelier_stop([10, 11], [9], [10, 11], ChandelierParams(period=1))


# ── chandelier_exit_outcome (forward trailing simulation) ────────────────────────────

# Reusable warmup: 4 bars, each TR=1.0 → ATR seed 1.0 at entry (period=3).
_WARM = [(10.0, 9.0, 10.0), (11.0, 10.0, 11.0), (12.0, 11.0, 12.0), (13.0, 12.0, 13.0)]
_P = ChandelierParams(period=3, atr_mult=2.0)


def test_trail_ratchets_up_and_exits_on_touch():
    # Rising path 14→16 lifts the stop; bar3 low 10 breaks the trailing stop.
    # After bar2 (HH=16, ATR≈1) stop ≈ 16 - 2 = 14. bar3 low 10 <= 14 → LOWER at idx 3, exit @ 14.
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16, 16], lows=[13, 14, 15, 10], closes=[14, 15, 16, 11],
        params=_P, warmup_bars=_WARM,
    )
    assert out.label is TouchLabel.LOWER
    assert out.touch_index == 3
    assert out.stop_at_exit == pytest.approx(14.0)
    # GROSS return = (14 - 100)/100*100 = -86% (entry 100 is arbitrary vs the price scale; the test
    # asserts the stop arithmetic, not a realistic entry).
    assert out.return_pct == pytest.approx((14.0 - 100.0) / 100.0 * 100.0)


def test_trail_never_loosens():
    # Price rises (stop lifts), then a lower-ATR/lower-high bar would mathematically suggest a LOWER
    # stop — the trail must NOT move down. We assert the held stop stays at its peak by making the
    # last bar's low break only the EARLIER (higher) stop.
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16, 14], lows=[13, 14, 15, 13], closes=[14, 15, 16, 13.5],
        params=_P, warmup_bars=_WARM,
    )
    # After bar2 stop ≈ 14 (from HH=16). bar3 low 13 <= 14 → LOWER at the ratcheted-up 14, not a
    # loosened lower stop.
    assert out.label is TouchLabel.LOWER
    assert out.stop_at_exit == pytest.approx(14.0)


# ── opens gap-through honesty (2026-06-14 cross-validation audit: symmetry with first_touch) ──

def test_gap_down_open_through_stop_books_at_open_not_stop():
    # Same path as test_trail_ratchets_up_and_exits_on_touch: stop ratchets to 14, bar3 low 10 breaks
    # it. But bar3 OPENS at 8 — a gap DOWN through the resting stop 14. A real stop order cannot fill
    # at 14; it fills at the (worse) open 8. The labeler must book 8, not 14 (else it flatters the
    # trailing exit on gap days vs the fixed-barrier labeler, which already prices gap-through).
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16, 16], lows=[13, 14, 15, 10], closes=[14, 15, 16, 11],
        params=_P, warmup_bars=_WARM, opens=[14, 15, 16, 8],
    )
    assert out.label is TouchLabel.LOWER
    assert out.touch_index == 3
    assert out.stop_at_exit == pytest.approx(14.0)  # the stop that triggered is unchanged
    # Fill booked at the gap-down open 8, not the stop 14.
    assert out.return_pct == pytest.approx((8.0 - 100.0) / 100.0 * 100.0)


def test_open_at_or_above_stop_is_not_gap_through_books_at_stop():
    # bar3 opens at 14.5 (ABOVE the stop 14) then trades down to low 10 — a normal intrabar stop-out,
    # NOT a gap-through. The fill stays at the stop level 14 (open 14.5 > stop → no adjustment).
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16, 16], lows=[13, 14, 15, 10], closes=[14, 15, 16, 11],
        params=_P, warmup_bars=_WARM, opens=[14, 15, 16, 14.5],
    )
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == pytest.approx((14.0 - 100.0) / 100.0 * 100.0)


def test_non_finite_open_falls_back_to_stop_level():
    # A corrupt (NaN) open on the stop-out bar is ignored → fill at the stop level (existing behavior).
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16, 16], lows=[13, 14, 15, 10], closes=[14, 15, 16, 11],
        params=_P, warmup_bars=_WARM, opens=[14, 15, 16, float("nan")],
    )
    assert out.label is TouchLabel.LOWER
    assert out.return_pct == pytest.approx((14.0 - 100.0) / 100.0 * 100.0)


def test_opens_length_mismatch_raises():
    with pytest.raises(ValueError, match="opens must match"):
        chandelier_exit_outcome(
            100.0, highs=[14, 15], lows=[13, 14], closes=[14, 15], params=_P, opens=[14],
        )


def test_vertical_when_no_stop_break():
    # Monotone rise, never breaks the trailing stop → VERTICAL at the last close.
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15, 16], lows=[13, 14, 15], closes=[14, 15, 16],
        params=_P, warmup_bars=_WARM,
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.touch_index == 2
    assert out.return_pct == pytest.approx((16.0 - 100.0) / 100.0 * 100.0)


def test_no_warmup_short_window_cannot_arm_is_vertical():
    # Without warmup, the stop needs period+1=4 FORWARD bars to arm; a 2-bar window never arms → the
    # whole path is held to the horizon (VERTICAL), no fabricated early stop.
    out = chandelier_exit_outcome(
        100.0, highs=[14, 15], lows=[13, 14], closes=[14, 15], params=_P,
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.stop_at_exit is None


def test_empty_path_is_none():
    out = chandelier_exit_outcome(100.0, [], [], [], _P)
    assert out == ChandelierOutcome(TouchLabel.NONE, 0.0, -1, None)


def test_entry_price_validation():
    with pytest.raises(ValueError):
        chandelier_exit_outcome(0.0, [14], [13], [14], _P)
    with pytest.raises(ValueError):
        chandelier_exit_outcome(float("nan"), [14], [13], [14], _P)


def test_unequal_forward_length_raises():
    with pytest.raises(ValueError):
        chandelier_exit_outcome(100.0, [14, 15], [13], [14, 15], _P)


def test_malformed_warmup_raises():
    with pytest.raises(ValueError):
        chandelier_exit_outcome(100.0, [14], [13], [14], _P, warmup_bars=[(1.0, 2.0)])
    with pytest.raises(ValueError):
        chandelier_exit_outcome(100.0, [14], [13], [14], _P, warmup_bars=[(1.0, 2.0, float("inf"))])


# ── LOOK-AHEAD CAUSALITY (the load-bearing property) ─────────────────────────────────


def test_causality_future_bar_does_not_change_earlier_exit():
    """A bar appended to the END of the forward path must NOT alter any exit decision made on an
    earlier bar — the trail at bar t uses only bars <= t. Proven by: a 3-bar path that resolves
    VERTICAL, extended with a 4th crash bar, still has the SAME first-3-bars behavior (the crash only
    adds a LATER exit; it never reaches back to change bars 0..2).
    """
    base_h, base_l, base_c = [14, 15, 16], [13, 14, 15], [14, 15, 16]
    short = chandelier_exit_outcome(100.0, base_h, base_l, base_c, _P, warmup_bars=_WARM)
    extended = chandelier_exit_outcome(
        100.0, [*base_h, 16], [*base_l, 5], [*base_c, 6], _P, warmup_bars=_WARM,
    )
    # The short path never broke its stop → VERTICAL at bar 2.
    assert short.label is TouchLabel.VERTICAL
    assert short.touch_index == 2
    # The extended path's NEW crash bar (idx 3) is the first break — bars 0..2 behaved identically
    # (no break), proving the future bar did not retroactively trigger an earlier exit.
    assert extended.label is TouchLabel.LOWER
    assert extended.touch_index == 3


def test_causality_bar_does_not_trigger_its_own_stop():
    """A bar can never trigger a stop that did NOT exist before it. With NO warmup the first forward
    bar arms the very first stop (from the prefix ending at it) — that stop guards the NEXT bar, never
    bar 0's own low. So a single forward bar (no warmup) with an arbitrarily low low cannot exit LOWER
    on bar 0 (no prior stop existed) → VERTICAL. This isolates the "set ≠ trigger on the same bar"
    property from the (separate) warmup-arming behavior.
    """
    out = chandelier_exit_outcome(
        100.0, highs=[14], lows=[0.01], closes=[14], params=_P,  # no warmup → no pre-armed stop
    )
    assert out.label is TouchLabel.VERTICAL
    assert out.touch_index == 0


def test_warmup_stop_guards_forward_bar_zero():
    """The warmup bars arm a stop that IS resting at entry, so forward bar 0 (the entry-date session)
    can gap down through it → LOWER at bar 0. (Regression for the off-by-one where bar 0 was left
    unguarded; not checking it would understate stop-outs = optimism bias.) _WARM (ATR seed 1.0,
    HH 13, mult 2.0) → warmup stop = 13 - 2*1 = 11; bar 0 low 0.01 <= 11 → LOWER @ 11.
    """
    out = chandelier_exit_outcome(
        100.0, highs=[14], lows=[0.01], closes=[14], params=_P, warmup_bars=_WARM,
    )
    assert out.label is TouchLabel.LOWER
    assert out.touch_index == 0
    assert out.stop_at_exit == pytest.approx(11.0)
