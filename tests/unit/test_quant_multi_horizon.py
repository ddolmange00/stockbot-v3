"""Multi-horizon forward-edge labeling (pure layer) — horizon-dependent edge + look-ahead safety.

Proves the core claims of engine/shared/quant/multi_horizon:
  - the SAME forward path labeled at different horizons gives horizon-DEPENDENT outcomes (the whole
    point: an edge that lives at hold=3 but not hold=1);
  - truncating to horizon h uses ONLY forward bars [0:h] (look-ahead-safe — shorter = less future);
  - each horizon equals a single-horizon run with forward_days=h (no second labeling convention);
  - honest-None / raise-on-bad-input house style.
"""
from __future__ import annotations

import pytest

from engine.shared.quant.backtest import SignalPath, label_signal
from engine.shared.quant.cost_model import KrCostModel
from engine.shared.quant.multi_horizon import (
    label_signal_multi_horizon,
    net_by_horizon,
)
from engine.shared.quant.triple_barrier import Barriers, TouchLabel

ZERO_COST = KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0)


def _b(upper=5.0, lower=-3.0, max_bars=10):
    return Barriers(upper_pct=upper, lower_pct=lower, max_bars=max_bars)


# ── KNOWN VALUE: +5% on day 3 but not day 1 → horizon 1 no-touch, horizon 3 UPPER ──────────────


def test_horizon_dependent_edge_upper_on_day3_not_day1():
    # entry 100; targets +5% (105) / -3% (97). Day1/2 stay inside; Day3 high=106 hits 105.
    path = SignalPath(
        100.0,
        highs=[102.0, 103.0, 106.0, 104.0, 104.0],
        lows=[99.0, 99.0, 99.0, 99.0, 99.0],
        closes=[101.0, 102.0, 105.0, 103.0, 103.0],
    )
    out = label_signal_multi_horizon(path, _b(), horizons=[1, 3, 5], cost=ZERO_COST)

    # horizon 1: only bar 0 seen → no UPPER touch → VERTICAL at close 101 (+1%)
    assert out[1].outcome.label is TouchLabel.VERTICAL
    assert out[1].net_return_pct == pytest.approx(1.0)
    assert out[1].win is True  # +1% gross, zero cost

    # horizon 3: bar 2 high 106 >= 105 → UPPER touch at index 2 (the edge lives at hold=3)
    assert out[3].outcome.label is TouchLabel.UPPER
    assert out[3].outcome.touch_index == 2
    assert out[3].net_return_pct == pytest.approx(5.0)

    # horizon 5: still UPPER (the touch already happened at bar 2; later bars can't undo it)
    assert out[5].outcome.label is TouchLabel.UPPER
    assert out[5].outcome.touch_index == 2


def test_horizon_dependent_edge_lower_appears_later():
    # Stop (-3% = 97) is only breached on day 4 — horizon 1..3 = VERTICAL, horizon 4+ = LOWER.
    path = SignalPath(
        100.0,
        highs=[101.0, 101.0, 101.0, 101.0, 101.0],
        lows=[99.0, 99.0, 99.0, 96.0, 96.0],
        closes=[100.0, 100.0, 100.0, 96.5, 96.5],
    )
    out = label_signal_multi_horizon(path, _b(), horizons=[1, 3, 4], cost=ZERO_COST)
    assert out[1].outcome.label is TouchLabel.VERTICAL
    assert out[3].outcome.label is TouchLabel.VERTICAL
    assert out[4].outcome.label is TouchLabel.LOWER
    assert out[4].outcome.touch_index == 3


# ── LOOK-AHEAD SAFETY: horizon h's outcome uses ONLY forward bars [0:h] ─────────────────────────


def test_truncation_uses_only_first_h_bars_future_bars_invisible():
    # A LOWER breach is planted at bar 5 (a FUTURE bar relative to horizon 3). If horizon 3 saw it,
    # it would mislabel LOWER. Proof it does NOT see future bars: horizon 3 = VERTICAL.
    path = SignalPath(
        100.0,
        highs=[101.0, 101.0, 101.0, 101.0, 101.0, 101.0],
        lows=[99.5, 99.5, 99.5, 99.5, 99.5, 80.0],   # bar 5 (index 5) is a deep stop breach
        closes=[100.0, 100.0, 100.0, 100.0, 100.0, 81.0],
    )
    out = label_signal_multi_horizon(path, _b(), horizons=[3, 6], cost=ZERO_COST)
    # horizon 3 cannot see the bar-5 breach → VERTICAL (no future leakage)
    assert out[3].outcome.label is TouchLabel.VERTICAL
    # horizon 6 DOES include bar 5 → LOWER (so the planted breach is real, not a no-op)
    assert out[6].outcome.label is TouchLabel.LOWER
    assert out[6].outcome.touch_index == 5


def test_horizon_h_equals_single_horizon_run_with_forward_days_h():
    # Each horizon's multi-horizon outcome must be byte-identical to a single label_signal call with
    # Barriers(max_bars=h) on the SAME bars (no second labeling convention; equivalence of truncation
    # vs max_bars cap).
    path = SignalPath(
        100.0,
        highs=[102.0, 103.0, 106.0, 104.0, 107.0],
        lows=[99.0, 98.0, 99.0, 99.0, 99.0],
        closes=[101.0, 102.0, 105.0, 103.0, 106.0],
    )
    multi = label_signal_multi_horizon(path, _b(), horizons=[1, 2, 3, 4, 5], cost=ZERO_COST)
    for h in (1, 2, 3, 4, 5):
        single = label_signal(path, _b(max_bars=h), cost=ZERO_COST)
        assert multi[h].outcome.label is single.outcome.label
        assert multi[h].outcome.touch_index == single.outcome.touch_index
        assert multi[h].net_return_pct == pytest.approx(single.net_return_pct)


# ── per-horizon Barriers mapping ───────────────────────────────────────────────────────────────


def test_per_horizon_barriers_mapping_selects_explicit_barriers():
    # A wider stop at the longer horizon: at h=2 stop is -3% (breached by low 96 -> 97 level),
    # at h=5 stop is -6% (level 94, NOT breached) so it rides to a +5% target at bar 4.
    path = SignalPath(
        100.0,
        highs=[101.0, 101.0, 102.0, 103.0, 106.0],
        lows=[99.0, 96.0, 99.0, 99.0, 99.0],
        closes=[100.0, 96.5, 100.0, 102.0, 105.0],
    )
    mapping = {
        2: Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=2),
        5: Barriers(upper_pct=5.0, lower_pct=-6.0, max_bars=5),
    }
    out = label_signal_multi_horizon(path, mapping, horizons=[2, 5], cost=ZERO_COST)
    assert out[2].outcome.label is TouchLabel.LOWER     # tight stop breached at bar 1
    assert out[5].outcome.label is TouchLabel.UPPER     # wide stop survives → +5% at bar 4


def test_per_horizon_mapping_missing_key_raises():
    path = SignalPath(100.0, highs=[101.0], lows=[99.0], closes=[100.0])
    mapping = {1: Barriers(upper_pct=5.0, lower_pct=-3.0, max_bars=1)}
    with pytest.raises(ValueError, match="no Barriers supplied for horizon 3"):
        label_signal_multi_horizon(path, mapping, horizons=[1, 3])


# ── honest-None / validation house style ───────────────────────────────────────────────────────


def test_non_evaluable_horizon_is_honest_not_a_loss():
    # No bars at all → every horizon non-evaluable, net 0.0 (flat), not counted as a loss.
    path = SignalPath(100.0, highs=[], lows=[], closes=[])
    out = net_by_horizon(path, _b(), horizons=[1, 3, 5], cost=ZERO_COST)
    for h in (1, 3, 5):
        assert out[h].evaluable is False
        assert out[h].net_return_pct == 0.0
        assert out[h].win is False
        assert out[h].label == "none"


def test_horizons_deduped_and_sorted():
    path = SignalPath(100.0, highs=[106.0, 106.0], lows=[99.0, 99.0], closes=[105.0, 105.0])
    out = label_signal_multi_horizon(path, _b(), horizons=[3, 1, 3, 1], cost=ZERO_COST)
    assert sorted(out.keys()) == [1, 3]


def test_empty_horizons_raises():
    path = SignalPath(100.0, highs=[101.0], lows=[99.0], closes=[100.0])
    with pytest.raises(ValueError, match="non-empty"):
        label_signal_multi_horizon(path, _b(), horizons=[])


@pytest.mark.parametrize("bad", [0, -1, 1.5, True])
def test_bad_horizon_value_raises(bad):
    path = SignalPath(100.0, highs=[101.0], lows=[99.0], closes=[100.0])
    with pytest.raises(ValueError, match="int >= 1"):
        label_signal_multi_horizon(path, _b(), horizons=[bad])
