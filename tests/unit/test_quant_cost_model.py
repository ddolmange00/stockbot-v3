"""KrCostModel — KR cash-equity round-trip cost (T1 measurement primitive)."""
from __future__ import annotations

import math

import pytest

from engine.shared.quant.cost_model import DEFAULT_KR_COST, DEFAULT_ROUND_TRIP_PCT, KrCostModel


def test_default_round_trip_matches_components():
    m = KrCostModel()  # commission 0.015 (both), tax 0.20 (sell, 2026 증권거래세), slippage 5bps (each side)
    # 0.015*2 + 0.20 + (5/100)*2 = 0.03 + 0.20 + 0.10 = 0.33
    assert m.round_trip_pct() == pytest.approx(0.33)


def test_module_default_constant_consistent():
    assert pytest.approx(0.33) == DEFAULT_ROUND_TRIP_PCT
    assert DEFAULT_KR_COST.round_trip_pct() == DEFAULT_ROUND_TRIP_PCT


def test_limit_legs_drop_slippage():
    m = KrCostModel()
    # both LIMIT → no slippage: 0.03 + 0.20 = 0.23
    assert m.round_trip_pct(market_entry=False, market_exit=False) == pytest.approx(0.23)
    # one MARKET leg → 0.03 + 0.20 + 0.05 = 0.28
    assert m.round_trip_pct(market_entry=True, market_exit=False) == pytest.approx(0.28)
    assert m.round_trip_pct(market_entry=False, market_exit=True) == pytest.approx(0.28)


def test_slippage_pct_conversion():
    assert KrCostModel(slippage_bps=5.0).slippage_pct() == pytest.approx(0.05)
    assert KrCostModel(slippage_bps=0.0).slippage_pct() == 0.0


def test_zero_cost_model_is_zero_round_trip():
    m = KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0)
    assert m.round_trip_pct() == 0.0


def test_custom_rates():
    m = KrCostModel(commission_rate_pct=0.01, tax_rate_pct=0.20, slippage_bps=10.0)
    # 0.01*2 + 0.20 + (10/100)*2 = 0.02 + 0.20 + 0.20 = 0.42
    assert m.round_trip_pct() == pytest.approx(0.42)


@pytest.mark.parametrize("field", ["commission_rate_pct", "tax_rate_pct", "slippage_bps"])
def test_negative_rate_rejected(field):
    with pytest.raises(ValueError):
        KrCostModel(**{field: -0.001})


@pytest.mark.parametrize("field", ["commission_rate_pct", "tax_rate_pct", "slippage_bps"])
def test_nonfinite_rate_rejected(field):
    with pytest.raises(ValueError):
        KrCostModel(**{field: math.nan})
    with pytest.raises(ValueError):
        KrCostModel(**{field: math.inf})


def test_bool_rejected_as_rate():
    # bool is an int subclass — must not silently pass as 0/1.
    with pytest.raises(ValueError):
        KrCostModel(commission_rate_pct=True)
