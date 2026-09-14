"""SUE-PEAD YoY earnings-surprise (T6/AB-0004)."""
from __future__ import annotations

import math

import pytest

from stockbot.strategies.signals.fundamentals.sue_pead import SueParams, compute_sue


def test_insufficient_quarters_is_none():
    assert compute_sue([1.0, 1.1]) is None  # < min_quarters=3


def test_strong_premium_big_surprise_low_vol():
    # same-quarter EPS newest-first. Stable history (~+0.1/yr), then a big jump.
    # series: 3.0, 1.5, 1.4, 1.3, 1.2 → yoy: +1.5, +0.1, +0.1, +0.1
    # actual=1.5, historical=[0.1,0.1,0.1] std=0 → fallback (all-equal historical).
    # Use slightly varied history for a real std.
    series = [3.0, 1.5, 1.38, 1.30, 1.18]
    r = compute_sue(series)
    assert r is not None
    assert r.is_fallback is False
    assert r.sue_value is not None and r.sue_value > 2.0
    assert r.sue_grade == "strong_premium"
    assert r.yoy_proxy is True


def test_noise_small_surprise_high_vol():
    # small latest change relative to historical volatility → SUE near 0 → noise.
    series = [1.05, 1.0, 1.5, 0.5, 1.4]   # actual=+0.05, historical big swings
    r = compute_sue(series)
    assert r is not None
    assert r.sue_grade == "noise"
    assert abs(r.sue_value) <= 1.0


def test_strong_drift_big_negative_surprise():
    series = [0.2, 1.5, 1.45, 1.40, 1.38]  # actual=-1.3 vs small historical
    r = compute_sue(series)
    assert r is not None
    assert r.sue_value is not None and r.sue_value < -2.0
    assert r.sue_grade == "strong_drift"


def test_std_zero_falls_back_to_pct():
    # historical YoY all identical → std=0 → fallback on surprise %.
    series = [2.0, 1.0, 0.5, 0.0]   # yoy: +1.0, +0.5, +0.5 → historical [0.5,0.5] std=0
    r = compute_sue(series)
    assert r is not None
    assert r.is_fallback is True
    assert r.sue_value is None
    assert r.surprise_std is None
    # actual_eps 2.0 vs yoy_eps 1.0 → +100% → > 20 → moderate_premium_fallback
    assert r.sue_grade == "moderate_premium_fallback"


def test_surprise_pct_computed():
    r = compute_sue([2.0, 1.0, 0.9, 0.7])
    assert r is not None
    assert r.surprise_pct == pytest.approx(100.0)  # (2.0-1.0)/|1.0|*100


def test_surprise_pct_none_when_yoy_eps_zero():
    r = compute_sue([1.0, 0.0, -0.5, 0.3])
    assert r is not None
    assert r.surprise_pct is None  # division by ~0 guarded


def test_nonfinite_eps_filtered():
    # NaN entries dropped; if remaining < min_quarters → None.
    assert compute_sue([math.nan, math.inf, 1.0]) is None
    # enough finite ones survive
    r = compute_sue([2.0, math.nan, 1.0, 0.9, 0.7])
    assert r is not None
    assert r.n_quarters == 4   # NaN dropped


def test_score_bonus_not_exposed():
    # V3 drops V2's magic-number score_bonus; result exposes value+grade only.
    r = compute_sue([3.0, 1.5, 1.38, 1.30, 1.18])
    assert not hasattr(r, "score_bonus")
    assert not hasattr(r, "pead_alpha_60d_pct")


def test_params_validation():
    with pytest.raises(ValueError):
        SueParams(min_quarters=2)
    with pytest.raises(ValueError):
        SueParams(strong_premium_sue=1.0, moderate_premium_sue=1.5)  # not decreasing
    with pytest.raises(ValueError):
        SueParams(weak_drift_sue=-2.5, moderate_drift_sue=-2.0)      # not decreasing negatives
