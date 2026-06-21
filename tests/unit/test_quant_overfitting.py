"""Overfitting-control statistics — DSR + PBO + norm helpers (López de Prado, pure)."""
from __future__ import annotations

import itertools
import math
import random
import statistics

import pytest

from engine.shared.quant.overfitting import (
    PboResult,
    _norm_cdf,
    _norm_ppf,
    deflated_sharpe_ratio,
    expected_max_sharpe,
    probabilistic_sharpe_ratio,
    probability_backtest_overfitting,
    sample_sharpe,
    sample_skew_kurt,
)

_EM = 0.5772156649015329


# ── _norm_cdf / _norm_ppf ────────────────────────────────────────────────────────────


def test_norm_cdf_known_values():
    assert _norm_cdf(0.0) == pytest.approx(0.5)
    assert _norm_cdf(1.959963984540054) == pytest.approx(0.975, abs=1e-9)
    assert _norm_cdf(-1.959963984540054) == pytest.approx(0.025, abs=1e-9)
    assert _norm_cdf(1.2815515655446004) == pytest.approx(0.9, abs=1e-9)


def test_norm_cdf_rejects_nonfinite():
    for bad in (math.nan, math.inf, -math.inf, "x", None, True):
        with pytest.raises(ValueError):
            _norm_cdf(bad)


def test_norm_ppf_known_values():
    assert _norm_ppf(0.5) == pytest.approx(0.0, abs=1e-12)
    assert _norm_ppf(0.975) == pytest.approx(1.959963984540054, abs=1e-9)
    assert _norm_ppf(0.025) == pytest.approx(-1.959963984540054, abs=1e-9)
    assert _norm_ppf(0.9) == pytest.approx(1.2815515655446004, abs=1e-9)


def test_norm_ppf_extreme_tail_no_overflow():
    # Halley refinement is skipped for |x|>~37 where exp(x²/2) overflows math range
    # (Codex 종합감사 MINOR). Must return a finite value, not raise OverflowError.
    for p in (5e-324, 1e-300, 1e-200, 1.0 - 1e-15):
        x = _norm_ppf(p)
        assert math.isfinite(x), p


def test_norm_ppf_inverts_cdf_to_high_precision():
    for p in (1e-9, 1e-3, 0.01, 0.2, 0.5, 0.8, 0.99, 1 - 1e-9):
        assert _norm_cdf(_norm_ppf(p)) == pytest.approx(p, abs=1e-12)


def test_norm_ppf_rejects_out_of_open_interval():
    for bad in (0.0, 1.0, -0.1, 1.1, math.nan, math.inf):
        with pytest.raises(ValueError):
            _norm_ppf(bad)


# ── sample_sharpe ────────────────────────────────────────────────────────────────────


def test_sample_sharpe_matches_manual():
    r = [0.1, 0.2, -0.1, 0.3, 0.0]
    expected = statistics.fmean(r) / statistics.stdev(r)
    assert sample_sharpe(r) == pytest.approx(expected)


def test_sample_sharpe_degenerate_returns_none():
    assert sample_sharpe([0.1]) is None          # n < 2
    assert sample_sharpe([]) is None
    assert sample_sharpe([0.2, 0.2, 0.2]) is None  # zero variance


def test_sample_sharpe_rejects_nonfinite():
    with pytest.raises(ValueError):
        sample_sharpe([0.1, math.nan])


# ── sample_skew_kurt ─────────────────────────────────────────────────────────────────


def test_sample_skew_kurt_symmetric_is_zero_skew():
    # symmetric sample → skew ~0
    sym = [-2.0, -1.0, 0.0, 1.0, 2.0]
    skew, kurt = sample_skew_kurt(sym)
    assert skew == pytest.approx(0.0, abs=1e-12)
    # full kurtosis of this uniform-ish 5-point set
    mean = statistics.fmean(sym)
    m2 = statistics.fmean([(x - mean) ** 2 for x in sym])
    m4 = statistics.fmean([(x - mean) ** 4 for x in sym])
    assert kurt == pytest.approx(m4 / (m2 * m2))


def test_sample_skew_kurt_full_kurtosis_is_three_ish_for_normal():
    random.seed(7)
    big = [random.gauss(0.0, 1.0) for _ in range(20000)]
    skew, kurt = sample_skew_kurt(big)
    assert abs(skew) < 0.1
    assert kurt == pytest.approx(3.0, abs=0.2)  # FULL kurtosis (3 for normal, not excess)


def test_sample_skew_kurt_needs_four_and_rejects_constant():
    with pytest.raises(ValueError):
        sample_skew_kurt([1.0, 2.0, 3.0])  # n < 4
    with pytest.raises(ValueError):
        sample_skew_kurt([2.0, 2.0, 2.0, 2.0])  # zero variance


# ── expected_max_sharpe ──────────────────────────────────────────────────────────────


def test_expected_max_sharpe_formula():
    n, v = 10, 1.0
    expected = math.sqrt(v) * (
        (1 - _EM) * _norm_ppf(1 - 1.0 / n) + _EM * _norm_ppf(1 - 1.0 / (n * math.e))
    )
    assert expected_max_sharpe(n, v) == pytest.approx(expected)


def test_expected_max_sharpe_monotone_in_trials():
    # more trials → larger expected maximum under the null
    vals = [expected_max_sharpe(n, 1.0) for n in (2, 5, 20, 100, 1000)]
    assert all(b > a for a, b in itertools.pairwise(vals))


def test_expected_max_sharpe_edge_cases():
    assert expected_max_sharpe(1, 0.5) == 0.0   # single trial → no selection inflation
    assert expected_max_sharpe(50, 0.0) == 0.0  # zero variance → no dispersion
    for bad in (0, -1, 1.5):
        with pytest.raises((ValueError, TypeError)):
            expected_max_sharpe(bad, 1.0)
    with pytest.raises(ValueError):
        expected_max_sharpe(10, -1.0)


# ── probabilistic_sharpe_ratio ───────────────────────────────────────────────────────


def test_psr_formula_normal_case():
    sr, bm, n, sk, ku = 0.5, 0.0, 100, 0.0, 3.0
    radicand = 1 - sk * sr + ((ku - 1) / 4) * sr * sr
    z = ((sr - bm) * math.sqrt(n - 1)) / math.sqrt(radicand)
    assert probabilistic_sharpe_ratio(sr, bm, n, sk, ku) == pytest.approx(_norm_cdf(z))


def test_psr_equal_sr_is_half():
    # observed == benchmark → z=0 → PSR=0.5
    assert probabilistic_sharpe_ratio(0.3, 0.3, 50, 0.0, 3.0) == pytest.approx(0.5)


def test_psr_higher_sr_more_significant():
    low = probabilistic_sharpe_ratio(0.2, 0.0, 100, 0.0, 3.0)
    high = probabilistic_sharpe_ratio(0.8, 0.0, 100, 0.0, 3.0)
    assert high > low > 0.5


def test_psr_nonpositive_radicand_returns_none():
    # extreme skew drives the SR-variance radicand 1 - skew*SR + ((kurt-1)/4)*SR^2 <= 0
    # (SR=1, skew=5, kurt=3 → 1 - 5 + 0.5 = -3.5)
    assert probabilistic_sharpe_ratio(1.0, 0.0, 100, 5.0, 3.0) is None


def test_psr_requires_n_obs_ge_2():
    with pytest.raises(ValueError):
        probabilistic_sharpe_ratio(0.5, 0.0, 1, 0.0, 3.0)


# ── deflated_sharpe_ratio ────────────────────────────────────────────────────────────


def test_dsr_significant_for_clearly_skilled_single_trial():
    # high Sharpe, many obs, ONE trial (benchmark=0) → DSR ~1
    dsr = deflated_sharpe_ratio(
        1.0, n_obs=250, skew=0.0, kurt=3.0, n_trials=1, sharpe_variance=0.0
    )
    assert dsr is not None and dsr > 0.95


def test_dsr_deflates_below_psr_under_many_trials():
    # SAME observed Sharpe; deflating by many trials lowers the probability vs the raw PSR(bm=0).
    obs, n_obs = 0.4, 120
    raw = probabilistic_sharpe_ratio(obs, 0.0, n_obs, 0.0, 3.0)
    deflated = deflated_sharpe_ratio(
        obs, n_obs=n_obs, skew=0.0, kurt=3.0, n_trials=200, sharpe_variance=0.05
    )
    assert deflated is not None
    assert deflated < raw  # the deflation moved the benchmark up → lower significance


def test_dsr_overfit_case_not_significant():
    # a marginal Sharpe selected from many noisy trials → DSR should NOT clear 0.95
    dsr = deflated_sharpe_ratio(
        0.25, n_obs=60, skew=0.0, kurt=3.0, n_trials=500, sharpe_variance=0.08
    )
    assert dsr is not None and dsr < 0.95


# ── probability_backtest_overfitting (CSCV) ──────────────────────────────────────────


def _robust_matrix(seed: int, t: int, n: int, leader: int = 0) -> list[list[float]]:
    rng = random.Random(seed)
    return [
        [(0.5 if c == leader else 0.0) + rng.gauss(0.0, 0.03) for c in range(n)]
        for _ in range(t)
    ]


def _noise_matrix(seed: int, t: int, n: int) -> list[list[float]]:
    rng = random.Random(seed)
    return [[rng.gauss(0.0, 1.0) for _ in range(n)] for _ in range(t)]


def test_pbo_zero_for_genuinely_robust_strategy():
    # one config always dominates IS and OS → it generalizes every split → PBO == 0
    res = probability_backtest_overfitting(_robust_matrix(1, 48, 6), n_partitions=8)
    assert isinstance(res, PboResult)
    assert res.pbo == 0.0
    assert res.n_combinations == math.comb(8, 4)
    assert res.n_skipped == 0


def test_pbo_high_for_pure_noise_on_average():
    # IS-winner is random under pure noise → OS rank ~uniform → mean PBO ~0.5
    pbos = [probability_backtest_overfitting(_noise_matrix(s, 64, 10), n_partitions=8).pbo
            for s in range(20)]
    assert statistics.fmean(pbos) > 0.4


def test_pbo_trims_remainder_to_multiple_of_partitions():
    res = probability_backtest_overfitting(_noise_matrix(3, 43, 6), n_partitions=8)
    assert res.n_obs_used == 40  # 43 trimmed to 5*8
    assert res.n_partitions == 8


def test_pbo_skips_degenerate_combos_honestly():
    # constant columns everywhere → every sub-sample Sharpe is None → all combos skipped → pbo None
    const = [[1.0, 2.0, 3.0, 4.0] for _ in range(16)]
    res = probability_backtest_overfitting(const, n_partitions=4)
    assert res.pbo is None
    assert res.n_combinations == 0
    assert res.n_skipped == math.comb(4, 2)


def test_pbo_rejects_bad_partitions_and_shapes():
    m = _noise_matrix(5, 20, 4)
    for bad_s in (0, 1, 3, 5, -2):  # must be even >= 2
        with pytest.raises(ValueError):
            probability_backtest_overfitting(m, n_partitions=bad_s)
    with pytest.raises(ValueError):  # T < S
        probability_backtest_overfitting(_noise_matrix(6, 4, 4), n_partitions=8)
    with pytest.raises(ValueError):  # < 2 configs
        probability_backtest_overfitting([[1.0] for _ in range(10)], n_partitions=4)
    with pytest.raises(ValueError):  # ragged
        probability_backtest_overfitting([[1.0, 2.0], [3.0]], n_partitions=2)
    with pytest.raises(ValueError):  # nonfinite
        probability_backtest_overfitting([[1.0, math.nan]] * 4, n_partitions=2)


def test_pbo_result_to_dict_summarizes_logits():
    res = probability_backtest_overfitting(_robust_matrix(9, 48, 6), n_partitions=8)
    d = res.to_dict()
    assert d["pbo"] == 0.0
    assert d["logit_count"] == res.n_combinations
    assert d["n_configs"] == 6
    assert "logit_mean" in d
