"""information_coefficient — Spearman rank-IC + ICIR (Grinold-Kahn, pure)."""
from __future__ import annotations

import math

import pytest

from engine.shared.quant.information_coefficient import icir, spearman_ic

# ──────────────────────────────────────────────────────────────── spearman_ic


def test_ic_perfect_positive_rank_corr_is_one():
    # monotone increasing y vs x → Spearman = +1.0 exactly.
    assert spearman_ic([1, 2, 3, 4, 5], [10, 20, 30, 40, 50]) == pytest.approx(1.0)
    # nonlinear but monotone → still +1.0 (rank-based).
    assert spearman_ic([1, 2, 3, 4], [1, 4, 9, 16]) == pytest.approx(1.0)


def test_ic_perfect_negative_rank_corr_is_minus_one():
    assert spearman_ic([1, 2, 3, 4, 5], [50, 40, 30, 20, 10]) == pytest.approx(-1.0)


def test_ic_known_value_with_one_swap():
    # x=[1,2,3,4,5], y ranks = [1,2,4,3,5] (3rd and 4th swapped). Spearman = 1 - 6*Σd²/(n(n²-1)).
    # d = [0,0,1,-1,0] → Σd² = 2 ; n=5 → 1 - 6*2/(5*24) = 1 - 12/120 = 0.9.
    assert spearman_ic([1, 2, 3, 4, 5], [10, 20, 40, 30, 50]) == pytest.approx(0.9)


def test_ic_ties_use_average_ranks():
    # y has a tie at the two middle values; average-rank Spearman is the CORRECT coefficient.
    # x ranks [1,2,3,4]; y=[1,2,2,4] → avg ranks [1, 2.5, 2.5, 4]. Compute the textbook value.
    val = spearman_ic([10, 20, 30, 40], [1, 2, 2, 4])
    # Pearson of [1,2,3,4] and [1,2.5,2.5,4]: means 2.5 / 2.5 ; cov = (1.5*1.5 + .5*0 + ... )
    # numerically ~0.9486833 (1/sqrt(... )) — assert against a direct recomputation.
    xr = [1, 2, 3, 4]
    yr = [1.0, 2.5, 2.5, 4.0]
    mx = sum(xr) / 4
    my = sum(yr) / 4
    sxy = sum((a - mx) * (b - my) for a, b in zip(xr, yr, strict=True))
    sxx = sum((a - mx) ** 2 for a in xr)
    syy = sum((b - my) ** 2 for b in yr)
    expected = sxy / math.sqrt(sxx * syy)
    assert val == pytest.approx(expected)


def test_ic_is_symmetric():
    a = spearman_ic([3, 1, 2, 5, 4], [9, 1, 4, 25, 16])
    b = spearman_ic([9, 1, 4, 25, 16], [3, 1, 2, 5, 4])
    assert a == pytest.approx(b)


def test_ic_constant_input_returns_none():
    assert spearman_ic([5, 5, 5, 5], [1, 2, 3, 4]) is None  # zero score variance
    assert spearman_ic([1, 2, 3, 4], [7, 7, 7, 7]) is None  # zero forward variance


def test_ic_too_few_points_returns_none():
    assert spearman_ic([1], [2]) is None
    assert spearman_ic([], []) is None


def test_ic_two_points_defined():
    assert spearman_ic([1, 2], [10, 20]) == pytest.approx(1.0)
    assert spearman_ic([1, 2], [20, 10]) == pytest.approx(-1.0)


def test_ic_rejects_length_mismatch_and_nonfinite():
    with pytest.raises(ValueError):
        spearman_ic([1, 2, 3], [1, 2])
    for bad in (math.nan, math.inf, -math.inf):
        with pytest.raises(ValueError):
            spearman_ic([1, 2, 3], [1, 2, bad])


# ──────────────────────────────────────────────────────────────────── icir


def test_icir_known_value():
    # ICs = [0.1, 0.2, 0.3]. mean = 0.2, stdev (ddof=1) = 0.1 → IR = 2.0.
    assert icir([0.1, 0.2, 0.3]) == pytest.approx(2.0)


def test_icir_negative_mean():
    assert icir([-0.1, -0.2, -0.3]) == pytest.approx(-2.0)


def test_icir_annualized_scales_by_sqrt_periods():
    base = icir([0.1, 0.2, 0.3])
    ann = icir([0.1, 0.2, 0.3], annualize_periods=252)
    assert ann == pytest.approx(base * math.sqrt(252))


def test_icir_constant_series_returns_none():
    assert icir([0.15, 0.15, 0.15]) is None  # zero IC variance → no information RATIO


def test_icir_too_few_returns_none():
    assert icir([0.2]) is None
    assert icir([]) is None


def test_icir_rejects_bad_input():
    for bad in (math.nan, math.inf):
        with pytest.raises(ValueError):
            icir([0.1, 0.2, bad])
    with pytest.raises(ValueError):
        icir([0.1, 0.2, 0.3], annualize_periods=0)
    with pytest.raises(ValueError):
        icir([0.1, 0.2, 0.3], annualize_periods=-5)
