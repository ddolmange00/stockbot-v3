"""VaR / CVaR / max-drawdown / drawdown throttle — V2 cvar + drawdown_state ports."""
from __future__ import annotations

import pytest

from stockbot.shared.quant.risk_metrics import (
    ThrottleState,
    conditional_value_at_risk,
    drawdown_throttle,
    max_drawdown,
    returns_to_equity,
    unrealized_r_multiple,
    value_at_risk,
)


# ── unrealized_r_multiple (판독층 R 산출 SSOT) 분기표 ──────────────────────────────────
def test_unrealized_r_multiple_branch_table():
    # 유리(price>entry)·불리(price<entry)·평(=entry)
    assert unrealized_r_multiple(110.0, 100.0, 5.0) == 2.0
    assert unrealized_r_multiple(95.0, 100.0, 5.0) == -1.0
    assert unrealized_r_multiple(100.0, 100.0, 5.0) == 0.0
    # per_share_risk <= 0 → None(div-by-zero·음수 리스크 가드)
    assert unrealized_r_multiple(110.0, 100.0, 0.0) is None
    assert unrealized_r_multiple(110.0, 100.0, -5.0) is None
    # 비유한/None 입력 → None(honest-blank·날조 0)
    assert unrealized_r_multiple(None, 100.0, 5.0) is None
    assert unrealized_r_multiple(110.0, None, 5.0) is None
    assert unrealized_r_multiple(110.0, 100.0, None) is None
    assert unrealized_r_multiple(float("nan"), 100.0, 5.0) is None
    assert unrealized_r_multiple(float("inf"), 100.0, 5.0) is None
    # bool 은 수치로 취급하지 않음(_finite 규율)
    assert unrealized_r_multiple(True, 100.0, 5.0) is None

# ── VaR / CVaR known values ──────────────────────────────────────────────────────────


def test_var_cvar_known_exact_index():
    # n=41, alpha=0.05 → percentile position = 0.05*(41-1) = 2.0 → EXACT index 2 (no interpolation).
    # sorted lowest three: -0.10, -0.08, -0.06. VaR = -(index2 = -0.06) = 0.06.
    # CVaR = -mean(returns <= -0.06) = -mean(-0.10,-0.08,-0.06) = 0.08.
    rets = [-0.10, -0.08, -0.06] + [0.02] * 38
    assert value_at_risk(rets, 0.05) == pytest.approx(0.06)
    assert conditional_value_at_risk(rets, 0.05) == pytest.approx(0.08)


def test_cvar_ge_var_coherence():
    # CVaR (mean of the tail beyond VaR) is always >= VaR (Rockafellar-Uryasev / Acerbi-Tasche).
    import random

    random.seed(7)
    rets = [random.gauss(0.0005, 0.02) for _ in range(252)]
    var = value_at_risk(rets, 0.05)
    cvar = conditional_value_at_risk(rets, 0.05)
    assert cvar >= var
    var_p = value_at_risk(rets, 0.05, method="parametric")
    cvar_p = conditional_value_at_risk(rets, 0.05, method="parametric")
    assert cvar_p >= var_p


def test_var_smaller_alpha_is_more_extreme():
    import random

    random.seed(3)
    rets = [random.gauss(0.0, 0.02) for _ in range(500)]
    # A deeper tail (alpha 0.01) loss should be >= the shallower (alpha 0.05) one.
    assert value_at_risk(rets, 0.01) >= value_at_risk(rets, 0.05)


def test_var_cvar_below_floor_is_none():
    assert value_at_risk([0.01] * 29, 0.05) is None
    assert conditional_value_at_risk([0.01] * 29, 0.05) is None


def test_var_alpha_out_of_range_raises():
    rets = [0.01] * 40
    with pytest.raises(ValueError):
        value_at_risk(rets, 0.0)
    with pytest.raises(ValueError):
        value_at_risk(rets, 1.0)
    with pytest.raises(ValueError):
        conditional_value_at_risk(rets, 1.5)


def test_var_bad_method_raises():
    with pytest.raises(ValueError):
        value_at_risk([0.01] * 40, 0.05, method="bogus")


def test_var_non_finite_raises():
    with pytest.raises(ValueError):
        value_at_risk([0.01] * 39 + [float("nan")], 0.05)


def test_parametric_var_zero_variance_is_none():
    # constant series → stdev 0 → cannot parametrize a tail → None.
    assert value_at_risk([0.01] * 40, 0.05, method="parametric") is None


# ── max drawdown ─────────────────────────────────────────────────────────────────────


def test_max_drawdown_known_curve():
    # peak 150 → trough 75 = -50% is the deepest. (90 vs peak 120 = -25% is shallower.)
    assert max_drawdown([100, 120, 90, 150, 75]) == pytest.approx(0.5)


def test_max_drawdown_monotone_rise_is_zero():
    assert max_drawdown([100, 110, 120, 130]) == 0.0


def test_max_drawdown_empty_is_zero():
    assert max_drawdown([]) == 0.0


def test_max_drawdown_non_positive_raises():
    with pytest.raises(ValueError):
        max_drawdown([100, -5, 50])
    with pytest.raises(ValueError):
        max_drawdown([100, 0.0, 50])


def test_returns_to_equity_compounds():
    eq = returns_to_equity([0.10, -0.05, 0.20])
    # 1*1.1=1.1 ; *0.95=1.045 ; *1.2=1.254
    assert eq == pytest.approx([1.10, 1.045, 1.254])


def test_returns_to_equity_then_drawdown():
    # +20% then -50% then flat: equity 1.2, 0.6, 0.6 → maxDD = (0.6-1.2)/1.2 = 0.5.
    eq = returns_to_equity([0.20, -0.50, 0.0])
    assert max_drawdown(eq) == pytest.approx(0.5)


def test_returns_to_equity_wipeout_raises():
    with pytest.raises(ValueError):
        returns_to_equity([0.1, -1.0])  # -100% wipes the curve


# ── Bridgewater de-risk throttle (V2 compute_throttle parity) ────────────────────────


@pytest.mark.parametrize(
    "dd,mult,regime",
    [
        (0.10, 1.0, "normal"),     # above peak → normal
        (0.0, 1.0, "normal"),
        (-0.05, 1.0, "normal"),    # boundary inclusive
        (-0.0499, 1.0, "normal"),
        (-0.08, 0.70, "caution"),
        (-0.10, 0.70, "caution"),  # boundary
        (-0.12, 0.50, "half"),
        (-0.15, 0.50, "half"),     # boundary
        (-0.18, 0.25, "quarter"),
        (-0.20, 0.25, "quarter"),  # boundary
        (-0.25, 0.0, "stop"),
    ],
)
def test_throttle_buckets_match_v2(dd, mult, regime):
    assert drawdown_throttle(dd) == ThrottleState(mult, regime)


def test_throttle_monotonic_non_increasing():
    # As drawdown deepens (more negative), the multiplier never increases.
    depths = [0.0, -0.03, -0.05, -0.08, -0.10, -0.13, -0.15, -0.18, -0.20, -0.30]
    mults = [drawdown_throttle(d).multiplier for d in depths]
    assert all(mults[i] >= mults[i + 1] for i in range(len(mults) - 1))


def test_throttle_non_finite_is_normal():
    assert drawdown_throttle(float("nan")) == ThrottleState(1.0, "normal")


def test_returns_to_equity_include_start_prepends_origin():
    # audit-2 #4: include_start prepends the 1.0 origin (length +1); default still drops it.
    assert returns_to_equity([0.1, -0.05]) == pytest.approx([1.1, 1.045])
    assert returns_to_equity([0.1, -0.05], include_start=True) == pytest.approx([1.0, 1.1, 1.045])


def test_max_drawdown_counts_first_period_loss_with_include_start():
    # audit-2 #4: a first-period LOSS must register as a drawdown from initial capital.
    rets = [-0.10, 0.02]
    assert max_drawdown(returns_to_equity(rets)) == pytest.approx(0.0)  # origin dropped -> invisible
    assert max_drawdown(returns_to_equity(rets, include_start=True)) == pytest.approx(0.10)
