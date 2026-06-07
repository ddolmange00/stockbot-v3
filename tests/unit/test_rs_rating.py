"""IBD RS Rating 1-99 — per-stock cross-sectional momentum (T4/AB-0002)."""
from __future__ import annotations

import math

import pytest

from v3_discord.scanner.rs_rating import (
    RsRatingParams,
    _percentile_rank,
    compute_rs_ratings,
    compute_weighted_return,
)


def _rising(n=252, start=100.0, step=0.2):
    return [start + i * step for i in range(n)]


def _flat(n=252, v=100.0):
    return [v] * n


# ------------------------------------------------ weighted return


def test_insufficient_history_is_none():
    assert compute_weighted_return(_rising(n=251)) is None  # < q4_lb=252


def test_rising_series_positive_score():
    sc = compute_weighted_return(_rising())
    assert sc is not None and sc > 0


def test_flat_series_zero_score():
    assert compute_weighted_return(_flat()) == pytest.approx(0.0)


def test_weighted_formula_matches_v2():
    closes = _rising(n=252, start=100.0, step=1.0)  # last=351, deterministic
    p = RsRatingParams()
    last = closes[-1]
    expect = (
        2.0 * (last / closes[-63] - 1)
        + (last / closes[-126] - 1)
        + (last / closes[-189] - 1)
        + (last / closes[-252] - 1)
    )
    assert compute_weighted_return(closes, p) == pytest.approx(expect)


def test_nonfinite_last_is_none():
    closes = _rising()
    closes[-1] = math.nan
    assert compute_weighted_return(closes) is None


def test_nonpositive_base_contributes_zero_quarter():
    # base at q4_lb is 0 → that quarter contributes 0, not a crash/inf.
    closes = _rising()
    closes[-252] = 0.0
    sc = compute_weighted_return(closes)
    assert sc is not None and math.isfinite(sc)


# ------------------------------------------------ percentile rank


def test_percentile_rank_bounds():
    dist = [float(i) for i in range(100)]
    assert _percentile_rank(-999, dist) == 1     # below all → clamped to 1
    assert _percentile_rank(999, dist) == 99     # above all → 99
    assert 1 <= _percentile_rank(50.0, dist) <= 99


def test_percentile_rank_empty_is_neutral():
    assert _percentile_rank(5.0, []) == 50


def test_percentile_self_inclusive():
    # value equal to the max → below count includes itself → top rating.
    dist = [1.0, 2.0, 3.0]
    assert _percentile_rank(3.0, dist) == 99


# ------------------------------------------------ cross-sectional ratings


def _universe(n_symbols=30):
    # n symbols with monotonically increasing momentum (sym00 weakest ... symNN strongest).
    out = {}
    for i in range(n_symbols):
        out[f"S{i:02d}"] = _rising(n=252, start=100.0, step=0.05 * (i + 1))
    return out


def test_ratings_rank_cross_sectionally():
    ratings = compute_rs_ratings(_universe(30))
    assert len(ratings) == 30
    weakest = ratings["S00"].rating
    strongest = ratings["S29"].rating
    assert strongest > weakest
    assert strongest >= 80 and ratings["S29"].is_leader
    assert weakest <= 20 and ratings["S00"].is_laggard


def test_insufficient_universe_sample_is_empty():
    # fewer than min_symbols valid scores → no ranking (honest, no fabricated percentile).
    small = {f"S{i}": _rising() for i in range(5)}  # 5 < min_symbols=20
    assert compute_rs_ratings(small) == {}


def test_short_history_symbols_excluded_from_distribution():
    uni = _universe(25)
    uni["SHORT"] = _rising(n=100)  # insufficient → excluded, not None-injected
    ratings = compute_rs_ratings(uni)
    assert "SHORT" not in ratings
    assert len(ratings) == 25


def test_zero_dispersion_universe_is_empty():
    # All symbols identical (flat) → zero relative-strength dispersion → no fabricated leadership.
    flat_uni = {f"S{i:02d}": _flat() for i in range(30)}
    assert compute_rs_ratings(flat_uni) == {}


def test_params_validation():
    with pytest.raises(ValueError):
        RsRatingParams(q1_lb=200, q2_lb=100)            # must be increasing
    with pytest.raises(ValueError):
        RsRatingParams(leader_pct=20, laggard_pct=80)   # laggard < leader
    with pytest.raises(ValueError):
        RsRatingParams(q1_weight=0.0)
