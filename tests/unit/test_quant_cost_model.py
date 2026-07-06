"""KrCostModel — KR cash-equity round-trip cost (T1 measurement primitive)."""
from __future__ import annotations

import math

import pytest

from engine.shared.quant.cost_model import (
    DEFAULT_KR_COST,
    DEFAULT_ROUND_TRIP_PCT,
    KrCostModel,
    realized_costs_krw,
    realized_net_krw,
)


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


# --------------------------- R3-s2 L2: realized-net SSOT (live == shadow) ---------------------------


def test_realized_net_equals_gross_minus_commission_and_tax():
    m = DEFAULT_KR_COST  # commission 0.015% both sides, 증권거래세 0.20% sell
    entry, exit_, qty = 70000.0, 68000.0, 10
    commission, stt = realized_costs_krw(entry, exit_, qty, m)
    assert commission == pytest.approx(0.00015 * (70000 * 10 + 68000 * 10))  # both notionals
    assert stt == pytest.approx(0.002 * 68000 * 10)                          # sell notional only
    gross = qty * (exit_ - entry)
    assert realized_net_krw(entry, exit_, qty, m) == pytest.approx(gross - commission - stt)
    assert realized_net_krw(entry, exit_, qty, m) == pytest.approx(-21567.0)


def test_realized_tax_is_sell_side_only():
    # STT scales with the EXIT notional only — halving the exit price halves the tax, and the entry
    # price does not enter the STT term.
    m = DEFAULT_KR_COST
    _, stt_a = realized_costs_krw(70000.0, 68000.0, 10, m)
    _, stt_b = realized_costs_krw(50000.0, 68000.0, 10, m)  # different entry, SAME exit
    assert stt_a == pytest.approx(stt_b)  # entry does not change STT
    _, stt_c = realized_costs_krw(70000.0, 34000.0, 10, m)  # half the exit
    assert stt_c == pytest.approx(stt_a / 2.0)


def test_realized_net_partial_legs_sum_equals_single_total_at_vwap():
    # A partial-close ladder (live books per-leg; shadow books once at VWAP over the total) must net
    # the SAME — realized_net_krw is linear in notional, so Σ legs == single call on total@VWAP.
    m = DEFAULT_KR_COST
    entry = 70000.0
    legs = [(71000.0, 4), (72000.0, 3), (69000.0, 3)]  # (exit_price, qty)
    total_qty = sum(q for _, q in legs)
    exit_vwap = sum(p * q for p, q in legs) / total_qty
    per_leg = sum(realized_net_krw(entry, p, q, m) for p, q in legs)
    single = realized_net_krw(entry, exit_vwap, total_qty, m)
    assert per_leg == pytest.approx(single)


def test_realized_net_zero_cost_model_equals_gross():
    m = KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0)
    assert realized_net_krw(70000.0, 68000.0, 10, m) == pytest.approx(-20000.0)
