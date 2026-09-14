"""us_cost_model — US 비용모델 산식·cap·SELL-only 배타 테스트 (요율 근거 = us_flow/shared/research.md Ⅱ)."""
from __future__ import annotations

import dataclasses

import pytest

from stockbot.markets.us.us_cost_model import (
    DEFAULT_US_COST,
    UsCostModel,
    realized_costs_usd,
    realized_net_usd,
)


class TestModelInvariants:
    def test_frozen(self):
        with pytest.raises(dataclasses.FrozenInstanceError):
            DEFAULT_US_COST.commission_rate_pct = 0.1

    @pytest.mark.parametrize(
        "field",
        [
            "commission_rate_pct",
            "sec_fee_rate_pct",
            "taf_per_share_usd",
            "taf_cap_per_trade_usd",
            "slippage_bps",
        ],
    )
    def test_negative_or_nonfinite_rejected(self, field):
        with pytest.raises(ValueError):
            UsCostModel(**{field: -0.01})
        with pytest.raises(ValueError):
            UsCostModel(**{field: float("nan")})

    def test_default_rates_pin(self):
        # 1차출처 확정값 핀(research Ⅱ) — 요율 갱신은 의도된 커밋으로만
        m = DEFAULT_US_COST
        assert m.commission_rate_pct == 0.25
        assert m.sec_fee_rate_pct == 0.00206
        assert m.taf_per_share_usd == 0.000195
        assert m.taf_cap_per_trade_usd == 9.79


class TestRoundTripPct:
    def test_limit_only_default_no_slippage(self):
        # 기본(limit 진입 + market 청산): slippage 1변만
        m = UsCostModel()
        got = m.round_trip_pct(price=100.0)
        expected = 0.25 * 2 + 0.00206 + (0.000195 / 100.0 * 100.0) + 0.05
        assert got == pytest.approx(expected)

    def test_both_limit_no_slippage(self):
        m = UsCostModel()
        got = m.round_trip_pct(price=100.0, market_entry=False, market_exit=False)
        assert got == pytest.approx(0.25 * 2 + 0.00206 + 0.000195 / 100.0 * 100.0)

    def test_taf_pct_scales_inverse_price(self):
        # per-share 비용 → 저가주일수록 % 비중 커짐(1차근사)
        m = UsCostModel()
        low = m.round_trip_pct(price=1.0, market_exit=False)
        high = m.round_trip_pct(price=1000.0, market_exit=False)
        assert low > high

    @pytest.mark.parametrize("bad", [0, -5.0, float("nan"), float("inf"), True])
    def test_invalid_price_raises(self, bad):
        with pytest.raises(ValueError):
            UsCostModel().round_trip_pct(price=bad)


class TestRealized:
    def test_sell_only_exclusivity(self):
        # SEC fee·TAF 는 매도 notional/주수에만 걸린다 — 매수가를 바꿔도 두 항 불변
        m = UsCostModel()
        _, sec_a, taf_a = realized_costs_usd(100.0, 110.0, 10, m)
        _, sec_b, taf_b = realized_costs_usd(50.0, 110.0, 10, m)
        assert sec_a == sec_b
        assert taf_a == taf_b

    def test_taf_cap_engaged_and_not(self):
        m = UsCostModel()
        # cap 미발동: 10주 → 10*0.000195
        _, _, taf_small = realized_costs_usd(10.0, 11.0, 10, m)
        assert taf_small == pytest.approx(10 * 0.000195)
        # cap 발동: 60,000주 → 60000*0.000195=11.7 > 9.79
        _, _, taf_big = realized_costs_usd(10.0, 11.0, 60_000, m)
        assert taf_big == pytest.approx(9.79)

    def test_realized_net_formula(self):
        m = UsCostModel()
        qty, entry, exit_ = 10, 100.0, 110.0
        commission, sec_fee, taf = realized_costs_usd(entry, exit_, qty, m)
        assert commission == pytest.approx((0.25 / 100.0) * (1000.0 + 1100.0))
        assert sec_fee == pytest.approx((0.00206 / 100.0) * 1100.0)
        net = realized_net_usd(entry, exit_, qty, m)
        assert net == pytest.approx(100.0 - commission - sec_fee - taf)

    def test_zero_cost_model_passthrough(self):
        free = UsCostModel(
            commission_rate_pct=0.0,
            sec_fee_rate_pct=0.0,
            taf_per_share_usd=0.0,
            taf_cap_per_trade_usd=0.0,
            slippage_bps=0.0,
        )
        assert realized_net_usd(100.0, 110.0, 5, free) == pytest.approx(50.0)
