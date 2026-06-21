"""Exact stratified 2x2 test (day-clustering-correct edge measurement) — 검증.

참조 진실: 단일 stratum exact stratified test == Fisher's exact (one-sided upper tail).
[3,1,1,3] → Hypergeom(8,4,4): P(X>=3) = (16+1)/70 = 0.242857… (the lady-tasting-tea value).
"""
from __future__ import annotations

import pytest

from engine.shared.quant.stratified_test import (
    StratifiedResult,
    stratified_2x2_test,
)


def test_single_stratum_equals_fisher_exact():
    # [a=3,b=1,c=1,d=3]: Hypergeom(N=8, K=4 hits, n=4 treat). P(X>=3) = 17/70 = 0.242857...
    r = stratified_2x2_test([(3, 1, 1, 3)], min_informative_strata=1)
    assert isinstance(r, StratifiedResult)
    assert r.n_strata == 1
    assert r.n_informative == 1
    assert r.p_value == pytest.approx(17 / 70)
    # MH OR = (a*d/n)/(b*c/n) = (3*3/8)/(1*1/8) = 9/1 = 9.0
    assert r.odds_ratio_mh == pytest.approx(9.0)
    assert r.pooled_treat_rate == pytest.approx(3 / 4)
    assert r.pooled_control_rate == pytest.approx(1 / 4)


def test_risk_diff_mh_perfect_separation_is_unit():
    # [5,0,0,5]: treatment all hit, control all miss → MH risk difference = +1.0.
    r = stratified_2x2_test([(5, 0, 0, 5)], min_informative_strata=1)
    assert r.risk_diff_mh == pytest.approx(1.0)
    # bearish mirror: treatment all miss, control all hit → -1.0.
    r2 = stratified_2x2_test([(0, 5, 5, 0)], min_informative_strata=1)
    assert r2.risk_diff_mh == pytest.approx(-1.0)


def test_risk_diff_mh_sign_consistent_under_simpson():
    # Codex /codex-quant C counterexample: each stratum favors treatment (OR=2.25), but the NAIVE pooled
    # risk difference reverses to negative (Simpson). The MH risk difference stays POSITIVE and agrees
    # with the (favorable) test direction — its numerator IS the test's centered statistic.
    r = stratified_2x2_test([(40, 160, 2, 18), (18, 2, 160, 40)], min_informative_strata=2)
    assert r.odds_ratio_mh == pytest.approx(2.25)
    assert r.risk_diff_mh == pytest.approx(0.10)          # MH-weighted: POSITIVE (treatment favored)
    # the naive pooled risk difference reverses (the trap the MH RD avoids):
    naive = r.pooled_treat_rate - r.pooled_control_rate
    assert naive < 0                                      # ≈ -0.4727, opposite sign to the real effect
    # and the test agrees with the MH RD direction, not the naive pool
    assert r.p_value is not None and r.p_value < 0.10


def test_risk_diff_mh_none_when_no_informative_stratum():
    r = stratified_2x2_test([(0, 0, 3, 2)], min_informative_strata=1)  # no_treatment only
    assert r.n_informative == 0
    assert r.risk_diff_mh is None


def test_perfect_within_day_separation_is_significant():
    # treatment all hit, control all miss SAME DAY → real per-stock edge (not market move).
    # Hypergeom(10, 5, 5): P(X>=5) = C(5,5)C(5,0)/C(10,5) = 1/252.
    r = stratified_2x2_test([(5, 0, 0, 5)], min_informative_strata=1)
    assert r.n_informative == 1
    assert r.p_value == pytest.approx(1 / 252)


def test_two_strata_convolution_combines_evidence():
    # Two [3,1,1,3] strata. T_obs = 3+3 = 6. Convolve two Hypergeom(8,4,4).
    # P(T>=6) = (328 + 32 + 1)/70^2 = 361/4900 = 0.073673...
    r = stratified_2x2_test([(3, 1, 1, 3), (3, 1, 1, 3)], min_informative_strata=2)
    assert r.n_informative == 2
    assert r.p_value == pytest.approx(361 / 4900)
    # two pieces of moderate evidence → stronger than one (0.24 → 0.074)
    assert r.p_value < 17 / 70


def test_strong_day_no_within_contrast_dropped_not_significant():
    # A flat all-hit day (everyone rose) carries NO treatment-vs-control information → zero_variance
    # drop. This is the day-clustering correction: a strong correlated day cannot inflate significance.
    r = stratified_2x2_test([(8, 0, 8, 0)], min_informative_strata=1)
    assert r.n_strata == 1
    assert r.n_informative == 0
    assert r.n_dropped_zero_variance == 1
    assert r.p_value is None  # un-identifiable (no within-day contrast)


# ── drop classification (surfaced, never silent) ─────────────────────────────────────

def test_no_treatment_day_dropped():
    r = stratified_2x2_test([(0, 0, 3, 2)], min_informative_strata=1)
    assert r.n_strata == 1
    assert r.n_dropped_no_treatment == 1
    assert r.n_informative == 0
    assert r.p_value is None


def test_no_control_day_dropped():
    r = stratified_2x2_test([(3, 2, 0, 0)], min_informative_strata=1)
    assert r.n_dropped_no_control == 1
    assert r.n_informative == 0


def test_zero_variance_all_miss_dropped():
    r = stratified_2x2_test([(0, 3, 0, 2)], min_informative_strata=1)
    assert r.n_dropped_zero_variance == 1
    assert r.n_informative == 0


def test_empty_stratum_ignored_not_counted():
    r = stratified_2x2_test([(0, 0, 0, 0), (3, 1, 1, 3)], min_informative_strata=1)
    assert r.n_strata == 1  # empty stratum not counted
    assert r.n_informative == 1


# ── identifiability floor (no conclusion from too few days) ──────────────────────────

def test_below_floor_p_is_none_but_descriptives_kept():
    # one informative stratum, floor=2 → p=None (un-identifiable), but n/OR/rates still reported.
    r = stratified_2x2_test([(3, 1, 1, 3)], min_informative_strata=2)
    assert r.n_informative == 1
    assert r.p_value is None
    assert r.odds_ratio_mh == pytest.approx(9.0)       # descriptive OR still available
    assert r.pooled_treat_rate == pytest.approx(0.75)


def test_default_floor_is_two():
    # default min_informative_strata=2: a single informative stratum gives no p.
    assert stratified_2x2_test([(3, 1, 1, 3)]).p_value is None
    assert stratified_2x2_test([(3, 1, 1, 3), (4, 1, 1, 4)]).p_value is not None


# ── Mantel-Haenszel OR ───────────────────────────────────────────────────────────────

def test_mantel_haenszel_or_undefined_returns_none():
    # b*c == 0 in every stratum → MH denominator 0 → None (do not fabricate +inf).
    r = stratified_2x2_test([(5, 0, 0, 5)], min_informative_strata=1)
    assert r.odds_ratio_mh is None


def test_mantel_haenszel_or_pools_across_strata():
    # stratum1 [3,1,1,3] n=8: num=9/8, den=1/8. stratum2 [2,2,2,2] n=8: num=4/8, den=4/8.
    # OR = (9/8 + 4/8)/(1/8 + 4/8) = 13/5 = 2.6
    r = stratified_2x2_test([(3, 1, 1, 3), (2, 2, 2, 2)], min_informative_strata=1)
    assert r.odds_ratio_mh == pytest.approx(13 / 5)


# ── invariants & malformed input ─────────────────────────────────────────────────────

def test_p_value_in_unit_interval():
    r = stratified_2x2_test([(7, 1, 2, 6), (5, 2, 3, 4), (6, 1, 1, 5)], min_informative_strata=2)
    assert r.p_value is not None
    assert 0.0 <= r.p_value <= 1.0


def test_all_empty_gives_no_strata():
    r = stratified_2x2_test([], min_informative_strata=1)
    assert r.n_strata == 0 and r.n_informative == 0 and r.p_value is None
    assert r.pooled_treat_rate is None and r.odds_ratio_mh is None


def test_malformed_raises():
    with pytest.raises(ValueError, match="4-tuple"):
        stratified_2x2_test([(1, 2, 3)], min_informative_strata=1)
    with pytest.raises(ValueError, match="non-negative int"):
        stratified_2x2_test([(1, -2, 3, 4)], min_informative_strata=1)
    with pytest.raises(ValueError, match="non-negative int"):
        stratified_2x2_test([(1, 2.0, 3, 4)], min_informative_strata=1)  # float not int
    with pytest.raises(ValueError, match="min_informative_strata"):
        stratified_2x2_test([(3, 1, 1, 3)], min_informative_strata=0)
    with pytest.raises(ValueError, match="min_informative_strata"):
        # bool is int subclass — True must NOT become floor=1 (Codex /codex-quant false-positive 경로)
        stratified_2x2_test([(3, 1, 1, 3)], min_informative_strata=True)


def test_bool_cells_rejected():
    # bool is a subclass of int — must be rejected (a True cell is a data bug, not count 1).
    with pytest.raises(ValueError, match="non-negative int"):
        stratified_2x2_test([(True, 1, 1, 3)], min_informative_strata=1)
