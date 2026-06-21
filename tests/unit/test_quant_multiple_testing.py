"""multiple_testing — exact binomial tail + BH/BHY FDR (T1 measurement primitive)."""
from __future__ import annotations

import math

import pytest

from engine.shared.quant.multiple_testing import (
    bh_qvalues,
    bhy_qvalues,
    binomial_sf_ge,
    fdr_reject,
)

# ---------------------------------------------------------------- binomial_sf_ge


def test_sf_ge_known_value():
    # P(X >= 1 | n=2, p=0.5) = 1 - P(X=0) = 1 - 0.25 = 0.75
    assert binomial_sf_ge(1, 2, 0.5) == pytest.approx(0.75)
    # P(X >= 2 | n=2, p=0.5) = 0.25
    assert binomial_sf_ge(2, 2, 0.5) == pytest.approx(0.25)


def test_sf_ge_full_sum_is_one():
    # P(X >= 0) is always 1 (k<=0 short-circuit).
    assert binomial_sf_ge(0, 10, 0.3) == 1.0
    assert binomial_sf_ge(-5, 10, 0.3) == 1.0


def test_sf_ge_above_n_is_zero():
    assert binomial_sf_ge(11, 10, 0.3) == 0.0


def test_sf_ge_n_zero():
    assert binomial_sf_ge(0, 0, 0.5) == 1.0
    assert binomial_sf_ge(1, 0, 0.5) == 0.0


def test_sf_ge_degenerate_p():
    # p=0 → X a.s. 0 → P(X>=1)=0, P(X>=0)=1
    assert binomial_sf_ge(1, 5, 0.0) == 0.0
    assert binomial_sf_ge(0, 5, 0.0) == 1.0
    # p=1 → X a.s. n → P(X>=n)=1, P(X>=n+? ) handled by k>n
    assert binomial_sf_ge(5, 5, 1.0) == 1.0
    assert binomial_sf_ge(3, 5, 1.0) == 1.0


def test_sf_ge_large_n_stable():
    # Should not overflow (lgamma path); ~ near 0.5 by symmetry at k=mean.
    v = binomial_sf_ge(500, 1000, 0.5)
    assert 0.0 < v < 1.0
    # P(X>=500) slightly > 0.5 (includes the mean atom).
    assert v == pytest.approx(0.5126, abs=0.02)


def test_sf_ge_monotone_in_k():
    vals = [binomial_sf_ge(k, 20, 0.4) for k in range(0, 22)]
    assert all(vals[i] >= vals[i + 1] for i in range(len(vals) - 1))


def test_sf_ge_type_and_value_guards():
    with pytest.raises(TypeError):
        binomial_sf_ge(1.5, 10, 0.5)  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        binomial_sf_ge(1, -1, 0.5)
    with pytest.raises(ValueError):
        binomial_sf_ge(1, 10, math.nan)


def test_sf_ge_out_of_range_p_raises():
    # A probability outside [0,1] is a caller bug — must raise, not silently coerce to 0/1.
    with pytest.raises(ValueError):
        binomial_sf_ge(1, 10, -0.01)
    with pytest.raises(ValueError):
        binomial_sf_ge(1, 10, 1.01)


# ---------------------------------------------------------------- BH / BHY


def test_bh_empty():
    assert bh_qvalues([]) == []
    assert bhy_qvalues([]) == []


def test_bh_single():
    assert bh_qvalues([0.04]) == pytest.approx([0.04])
    assert bhy_qvalues([0.04]) == pytest.approx([0.04])  # c(1)=1


def test_bh_qvalues_known():
    # m=4 p=[0.01,0.02,0.03,0.04]; BH adj = min over j>=i of (m/j * p_(j)), monotone.
    # raw m/j*p: j1:0.04, j2:0.04, j3:0.04, j4:0.04 → all 0.04
    q = bh_qvalues([0.01, 0.02, 0.03, 0.04])
    assert q == pytest.approx([0.04, 0.04, 0.04, 0.04])


def test_bh_preserves_input_order():
    # Unsorted input — q-values must map back to original positions.
    q = bh_qvalues([0.04, 0.01, 0.03, 0.02])
    # sorted p = 0.01,0.02,0.03,0.04 all adjust to 0.04 here
    assert q == pytest.approx([0.04, 0.04, 0.04, 0.04])


def test_bhy_more_conservative_than_bh():
    pv = [0.001, 0.01, 0.02, 0.05]
    bh = bh_qvalues(pv)
    bhy = bhy_qvalues(pv)
    assert all(b2 >= b1 - 1e-12 for b1, b2 in zip(bh, bhy, strict=True))  # BHY q >= BH q
    assert any(b2 > b1 for b1, b2 in zip(bh, bhy, strict=True))


def test_qvalues_clamped_to_one():
    q = bh_qvalues([0.9, 0.95])
    assert all(0.0 <= x <= 1.0 for x in q)


def test_qvalue_validation():
    with pytest.raises(ValueError):
        bh_qvalues([0.5, 1.5])
    with pytest.raises(ValueError):
        bhy_qvalues([math.nan])


def test_fdr_reject_obvious():
    # One tiny p among large ones → significant at 0.10.
    pv = [0.0001, 0.6, 0.7, 0.8]
    rej = fdr_reject(pv, 0.10, method="bh")
    assert rej[0] is True
    assert rej[1:] == [False, False, False]


def test_fdr_reject_method_and_alpha_guards():
    with pytest.raises(ValueError):
        fdr_reject([0.1], 0.0)
    with pytest.raises(ValueError):
        fdr_reject([0.1], 1.5)
    with pytest.raises(ValueError):
        fdr_reject([0.1], 0.1, method="storey")


def test_fdr_bhy_can_be_stricter():
    pv = [0.02, 0.03, 0.04, 0.05]
    bh = fdr_reject(pv, 0.10, method="bh")
    bhy = fdr_reject(pv, 0.10, method="bhy")
    # BHY rejects a subset of (or equal to) BH.
    assert all((not b) or h for h, b in zip(bh, bhy, strict=True))
