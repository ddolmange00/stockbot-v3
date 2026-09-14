"""Piotroski F-Score 9-criteria pure computation (T6/AB-0004)."""
from __future__ import annotations

import math

from stockbot.strategies.signals.fundamentals.piotroski import (
    FundamentalsSnapshot,
    compute_piotroski_f_score,
)


def _perfect_current():
    # all 9 criteria pass vs a weaker prior.
    return FundamentalsSnapshot(
        net_income=100.0, operating_profit=120.0, roa_pct=8.0, debt_ratio=40.0,
        current_ratio=180.0, capital_stock=1000.0, gross_margin_rate=30.0,
        sales=5000.0, total_assets=10000.0,
    )


def _weaker_prior():
    return FundamentalsSnapshot(
        net_income=80.0, operating_profit=90.0, roa_pct=6.0, debt_ratio=50.0,
        current_ratio=150.0, capital_stock=1000.0, gross_margin_rate=28.0,
        sales=4000.0, total_assets=10000.0,
    )


def test_perfect_score_is_9():
    r = compute_piotroski_f_score(_perfect_current(), _weaker_prior())
    assert r is not None
    assert r.f_score == 9
    assert r.components_available == 9
    assert all(r.criteria.values())
    # CFO came from operating_profit (no direct cfo) → proxy marked.
    assert "cfo_via_operating_profit" in r.proxies_used


def test_cfo_proxy_not_used_when_direct_cfo_present():
    cur = FundamentalsSnapshot(net_income=100.0, operating_profit=120.0, cfo=130.0)
    pri = FundamentalsSnapshot(net_income=80.0, operating_profit=90.0, cfo=100.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    assert "cfo_via_operating_profit" not in r.proxies_used
    assert r.criteria["cfo_positive"] is True       # 130 > 0
    assert r.criteria["cfo_gt_ni"] is True           # 130 > 100


def test_each_failing_criterion_drops_score():
    cur = _perfect_current()
    pri = _weaker_prior()
    # make ROA decrease (criterion 3 fails)
    cur_bad = FundamentalsSnapshot(**{**cur.__dict__, "roa_pct": 5.0})  # < prior 6.0
    r = compute_piotroski_f_score(cur_bad, pri)
    assert r is not None
    assert r.criteria["roa_increase"] is False
    assert r.f_score == 8


def test_ni_positive_and_cfo_positive():
    cur = FundamentalsSnapshot(net_income=-5.0, operating_profit=-3.0)
    pri = FundamentalsSnapshot(net_income=10.0, operating_profit=12.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    assert r.criteria["ni_positive"] is False
    assert r.criteria["cfo_positive"] is False


def test_no_new_issuance():
    base = {"net_income": 1.0, "operating_profit": 1.0}
    # capital stock increased → new issuance → criterion fails.
    cur = FundamentalsSnapshot(**base, capital_stock=1100.0)
    pri = FundamentalsSnapshot(**base, capital_stock=1000.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r.criteria["no_new_issuance"] is False
    # equal capital → no issuance → passes
    cur2 = FundamentalsSnapshot(**base, capital_stock=1000.0)
    r2 = compute_piotroski_f_score(cur2, pri)
    assert r2.criteria["no_new_issuance"] is True


def test_asset_turnover_guards_zero_assets():
    cur = FundamentalsSnapshot(sales=5000.0, total_assets=0.0, net_income=1.0)
    pri = FundamentalsSnapshot(sales=4000.0, total_assets=10000.0, net_income=1.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    assert r.criteria["asset_turnover_increase"] is False  # zero assets → not evaluable → False


def test_missing_field_is_not_counted_in_coverage():
    # only net_income present on both → only ni_positive evaluable.
    cur = FundamentalsSnapshot(net_income=10.0)
    pri = FundamentalsSnapshot(net_income=5.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    # only ni_positive is evaluable (no operating_profit/cfo → cfo criteria not avail; no ratios).
    assert r.components_available == 1
    assert r.criteria["ni_positive"] is True
    assert r.proxies_used == []          # proxy not marked when it produced no value
    # missing_criteria distinguishes "no data" from a genuine fail (Codex MEDIUM).
    assert "ni_positive" not in r.missing_criteria
    assert "roa_increase" in r.missing_criteria
    assert len(r.missing_criteria) == 8  # 9 criteria - 1 evaluable


def test_all_missing_is_none():
    r = compute_piotroski_f_score(FundamentalsSnapshot(), FundamentalsSnapshot())
    assert r is None  # no evaluable criterion → honest None, not a fabricated 0


def test_nan_field_treated_as_missing():
    cur = FundamentalsSnapshot(net_income=math.nan, operating_profit=10.0)
    pri = FundamentalsSnapshot(net_income=5.0, operating_profit=8.0)
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    assert r.criteria["ni_positive"] is False  # NaN → not evaluable → False


def test_f_score_is_value_not_gate():
    # The module exposes the integer score; it must NOT apply a >=7 gate (V3 anti-pattern).
    r = compute_piotroski_f_score(_perfect_current(), _weaker_prior())
    assert isinstance(r.f_score, int)
    assert 0 <= r.f_score <= 9
