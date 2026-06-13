"""Branch-table tests for the eight non-RVOL activation conditions.

For every condition the three outcomes are exercised explicitly:
    PASS  satisfied
    FAIL  checked and not satisfied
    NA    a required signal is absent OR non-finite (NaN/inf)

NA-vs-FAIL is the load-bearing distinction (models.py): "couldn't check" must never read as a
silent pass.  Tier-sensitive gates (spread_ok, vwap_control) are checked across tiers.
"""
from __future__ import annotations

import math

import pytest

from v3_trader.activation.conditions import (
    ActivationParams,
    CatalystConfirm,
    LevelRespect,
    MarketRegimeOk,
    OrbHold,
    PreRangeHold,
    SectorAlignment,
    SpreadOk,
    VwapControl,
    build_default_conditions,
)
from v3_trader.activation.models import ActivationContext, ConditionOutcome

P = ActivationParams()
PASS = ConditionOutcome.PASS
FAIL = ConditionOutcome.FAIL
NA = ConditionOutcome.NA


def _ctx(signals: dict, *, tier: str = "large", candidate_type: str = "INTRADAY_MOMENTUM") -> ActivationContext:
    return ActivationContext(
        symbol="005930",
        candidate_type=candidate_type,
        activation_required=(),
        raw_rvol=2.0,
        signals=signals,
        tier=tier,
    )


# --------------------------------------------------------------------------- #
# spread_ok (tier-based)
# --------------------------------------------------------------------------- #

class TestSpreadOk:
    def test_within_limit_passes(self):
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 20.0}, tier="large")) is PASS

    def test_at_limit_passes(self):
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 30.0}, tier="large")) is PASS

    def test_above_limit_fails(self):
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 31.0}, tier="large")) is FAIL

    def test_small_tier_tolerates_wider_spread(self):
        # 45bps wipes a large cap but is within the small-cap reject (50bps).
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 45.0}, tier="large")) is FAIL
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 45.0}, tier="small")) is PASS

    def test_unknown_tier_uses_fallback(self):
        # fallback = strictest row(25bps, deep-review 2026-06-10) — unknown은 어느 실제 tier보다
        # 느슨하면 안 된다(보수 폴백 계약).
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 25.0}, tier="weird")) is PASS
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": 26.0}, tier="weird")) is FAIL

    def test_missing_signal_is_na(self):
        assert SpreadOk(P).evaluate(_ctx({})) is NA

    def test_nan_signal_is_na(self):
        assert SpreadOk(P).evaluate(_ctx({"spread_bps": math.nan})) is NA


# --------------------------------------------------------------------------- #
# vwap_control (above VWAP + tier over-extension cap)
# --------------------------------------------------------------------------- #

class TestVwapControl:
    def test_above_vwap_not_extended_passes(self):
        assert VwapControl(P).evaluate(_ctx({"price": 105.0, "vwap": 100.0}, tier="large")) is PASS

    def test_at_or_below_vwap_fails(self):
        assert VwapControl(P).evaluate(_ctx({"price": 100.0, "vwap": 100.0})) is FAIL
        assert VwapControl(P).evaluate(_ctx({"price": 99.0, "vwap": 100.0})) is FAIL

    def test_over_extended_fails_by_tier(self):
        # +24% above VWAP: within large cap (30), beyond small cap (22).
        assert VwapControl(P).evaluate(_ctx({"price": 124.0, "vwap": 100.0}, tier="large")) is PASS
        assert VwapControl(P).evaluate(_ctx({"price": 124.0, "vwap": 100.0}, tier="small")) is FAIL

    def test_missing_signal_is_na(self):
        assert VwapControl(P).evaluate(_ctx({"price": 105.0})) is NA
        assert VwapControl(P).evaluate(_ctx({"vwap": 100.0})) is NA

    def test_nonpositive_vwap_is_na(self):
        assert VwapControl(P).evaluate(_ctx({"price": 105.0, "vwap": 0.0})) is NA

    def test_inf_price_is_na(self):
        assert VwapControl(P).evaluate(_ctx({"price": math.inf, "vwap": 100.0})) is NA


# --------------------------------------------------------------------------- #
# sector_alignment (0..10 score)
# --------------------------------------------------------------------------- #

class TestSectorAlignment:
    @pytest.mark.parametrize("score,expected", [(7.0, PASS), (9.0, PASS), (6.9, FAIL), (2.0, FAIL), (0.0, FAIL)])
    def test_threshold(self, score, expected):
        assert SectorAlignment(P).evaluate(_ctx({"sector_score": score})) is expected

    def test_missing_is_na(self):
        assert SectorAlignment(P).evaluate(_ctx({})) is NA


# --------------------------------------------------------------------------- #
# market_regime_ok (price>20MA AND fear<normal, panic hard-fails)
# --------------------------------------------------------------------------- #

class TestMarketRegimeOk:
    def test_uptrend_calm_passes(self):
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 110.0, "ma20": 100.0, "fear_index": 20.0})) is PASS

    def test_below_ma_fails(self):
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 95.0, "ma20": 100.0, "fear_index": 20.0})) is FAIL

    def test_elevated_fear_fails(self):
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 110.0, "ma20": 100.0, "fear_index": 30.0})) is FAIL

    def test_panic_fails_even_in_uptrend(self):
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 200.0, "ma20": 100.0, "fear_index": 40.0})) is FAIL

    def test_missing_any_is_na(self):
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 110.0, "ma20": 100.0})) is NA
        assert MarketRegimeOk(P).evaluate(_ctx({"price": 110.0, "fear_index": 20.0})) is NA


# --------------------------------------------------------------------------- #
# level_respect (support hold OR resistance breakout)
# --------------------------------------------------------------------------- #

class TestLevelRespect:
    # pullback/other type (default INTRADAY_MOMENTUM is not a breakout type) -> support first.
    def test_support_held_within_tolerance_passes(self):
        # 1% tolerance: support 100 -> floor 99.
        assert LevelRespect(P).evaluate(_ctx({"price": 99.5, "support": 100.0})) is PASS

    def test_support_broken_fails(self):
        assert LevelRespect(P).evaluate(_ctx({"price": 98.0, "support": 100.0})) is FAIL

    def test_breakout_cleared_passes(self):
        # buffer 0.1%: resistance 100 -> trigger 100.1.  Use a breakout type so resistance is primary.
        assert LevelRespect(P).evaluate(
            _ctx({"price": 100.2, "resistance": 100.0}, candidate_type="SWING_BREAKOUT")
        ) is PASS

    def test_breakout_not_cleared_fails(self):
        assert LevelRespect(P).evaluate(
            _ctx({"price": 100.0, "resistance": 100.0}, candidate_type="SWING_BREAKOUT")
        ) is FAIL

    def test_pullback_type_uses_support_when_both_present(self):
        # non-breakout type: support hold is the thesis -> support branch wins.
        assert LevelRespect(P).evaluate(
            _ctx({"price": 99.5, "support": 100.0, "resistance": 200.0}, candidate_type="SWING_PULLBACK")
        ) is PASS

    def test_breakout_type_uses_resistance_even_when_support_present(self):
        # Quant-review MAJOR fix: a breakout candidate carrying a support level must still be
        # tested against resistance, not the looser support-hold.  price 150 holds support 100
        # but has NOT cleared resistance 200 -> FAIL (would wrongly PASS under support-precedence).
        assert LevelRespect(P).evaluate(
            _ctx({"price": 150.0, "support": 100.0, "resistance": 200.0}, candidate_type="SWING_BREAKOUT")
        ) is FAIL

    def test_breakout_type_falls_back_to_support_when_no_resistance(self):
        assert LevelRespect(P).evaluate(
            _ctx({"price": 99.5, "support": 100.0}, candidate_type="SWING_BREAKOUT")
        ) is PASS

    def test_no_level_is_na(self):
        assert LevelRespect(P).evaluate(_ctx({"price": 100.0})) is NA

    # --- 지지 confluence zone 하단(L3) ------------------------------------- #
    def test_zone_lo_widens_respect_floor_when_support_inside_zone(self):
        # support=100이 zone[95,101] 안 → 기준을 zone 하단 95로(watcher 진입 게이트와 동일 조건). 단일선
        # floor 99면 price 96 FAIL이나, zone floor 94.05 → price 96 PASS. 활성화↔진입 정합.
        assert LevelRespect(P).evaluate(
            _ctx({"price": 96.0, "support": 100.0})
        ) is FAIL  # 단일선이면 FAIL
        assert LevelRespect(P).evaluate(
            _ctx({"price": 96.0, "support": 100.0, "support_zone_lo": 95.0, "support_zone_hi": 101.0})
        ) is PASS  # zone이 support 포함 → zone 하단 기준 → PASS

    def test_zone_different_cluster_uses_single_line(self):
        # zone[80,81]이 support=100을 포함 안 함(다른/더 낮은 클러스터) → watcher도 zone 진입 안 하므로
        # 활성화도 단일선 verbatim(Codex MINOR: 비정합 제거). floor 99 → price 96 FAIL.
        assert LevelRespect(P).evaluate(
            _ctx({"price": 96.0, "support": 100.0, "support_zone_lo": 80.0, "support_zone_hi": 81.0})
        ) is FAIL

    def test_zone_only_no_support_anchor_is_na(self):
        # .support 없고 zone만 → support 앵커 부재 → NA(watcher도 .support 없으면 무트리거 = 진입 불가,
        # 정합). zone-only 후보를 활성화시켜도 진입할 수 없으므로 활성화도 NA가 정직.
        assert LevelRespect(P).evaluate(
            _ctx({"price": 94.5, "support_zone_lo": 95.0, "support_zone_hi": 101.0})
        ) is NA

    def test_no_zone_is_single_line_byte_identical(self):
        # zone 부재 → 기존 단일선 동작 그대로(floor = support*(1-tol)).
        assert LevelRespect(P).evaluate(_ctx({"price": 99.5, "support": 100.0})) is PASS
        assert LevelRespect(P).evaluate(_ctx({"price": 98.0, "support": 100.0})) is FAIL

    def test_breakout_unaffected_by_support_zone(self):
        # 지지 zone은 support hold-test만 — breakout 후보는 여전히 resistance로 테스트(zone 무시).
        assert LevelRespect(P).evaluate(
            _ctx({"price": 150.0, "support": 100.0, "resistance": 200.0,
                  "support_zone_lo": 90.0, "support_zone_hi": 101.0}, candidate_type="SWING_BREAKOUT")
        ) is FAIL  # resistance 미돌파 → FAIL (zone이 PASS로 못 만든다)

    def test_missing_price_is_na(self):
        assert LevelRespect(P).evaluate(_ctx({"support": 100.0})) is NA


# --------------------------------------------------------------------------- #
# orb_hold (price >= opening-range high, strict by default)
# --------------------------------------------------------------------------- #

class TestOrbHold:
    def test_holds_above_passes(self):
        assert OrbHold(P).evaluate(_ctx({"price": 101.0, "orb_high": 100.0})) is PASS

    def test_at_high_passes(self):
        assert OrbHold(P).evaluate(_ctx({"price": 100.0, "orb_high": 100.0})) is PASS

    def test_below_high_fails_strict(self):
        assert OrbHold(P).evaluate(_ctx({"price": 99.9, "orb_high": 100.0})) is FAIL

    def test_tolerance_band_when_configured(self):
        params = ActivationParams(orb_tol_pct=0.5)  # floor 99.5
        assert OrbHold(params).evaluate(_ctx({"price": 99.6, "orb_high": 100.0})) is PASS
        assert OrbHold(params).evaluate(_ctx({"price": 99.4, "orb_high": 100.0})) is FAIL

    def test_missing_is_na(self):
        assert OrbHold(P).evaluate(_ctx({"price": 101.0})) is NA


# --------------------------------------------------------------------------- #
# pre_range_hold (PMH hold + drift cap)
# --------------------------------------------------------------------------- #

class TestPreRangeHold:
    def test_holds_pmh_passes(self):
        # 0.3% tol: pmh 100 -> floor 99.7.
        assert PreRangeHold(P).evaluate(_ctx({"price": 99.8, "premarket_high": 100.0})) is PASS

    def test_below_pmh_fails(self):
        assert PreRangeHold(P).evaluate(_ctx({"price": 99.0, "premarket_high": 100.0})) is FAIL

    def test_within_drift_cap_passes(self):
        assert PreRangeHold(P).evaluate(
            _ctx({"price": 101.0, "premarket_high": 100.0, "drift_pct": 2.0})
        ) is PASS

    def test_over_drift_cap_fails(self):
        assert PreRangeHold(P).evaluate(
            _ctx({"price": 101.0, "premarket_high": 100.0, "drift_pct": 3.5})
        ) is FAIL

    def test_drift_optional_when_absent(self):
        assert PreRangeHold(P).evaluate(_ctx({"price": 101.0, "premarket_high": 100.0})) is PASS

    def test_missing_pmh_is_na(self):
        assert PreRangeHold(P).evaluate(_ctx({"price": 101.0})) is NA


# --------------------------------------------------------------------------- #
# catalyst_confirm (age within session window)
# --------------------------------------------------------------------------- #

class TestCatalystConfirm:
    def test_fresh_catalyst_passes(self):
        assert CatalystConfirm(P).evaluate(_ctx({"catalyst_age_sec": 300.0})) is PASS

    def test_at_window_passes(self):
        assert CatalystConfirm(P).evaluate(_ctx({"catalyst_age_sec": P.catalyst_max_age_sec})) is PASS

    def test_stale_catalyst_fails(self):
        assert CatalystConfirm(P).evaluate(
            _ctx({"catalyst_age_sec": P.catalyst_max_age_sec + 1.0})
        ) is FAIL

    def test_missing_is_na(self):
        assert CatalystConfirm(P).evaluate(_ctx({})) is NA

    def test_negative_age_is_na(self):
        assert CatalystConfirm(P).evaluate(_ctx({"catalyst_age_sec": -5.0})) is NA


# --------------------------------------------------------------------------- #
# build_default_conditions
# --------------------------------------------------------------------------- #

def test_build_default_conditions_covers_non_rvol_conditions():
    from common.contracts.candidate_schema import ACTIVATION_CONDITIONS
    built = build_default_conditions()
    assert set(built) == set(ACTIVATION_CONDITIONS) - {"rvol_confirm"}
    # 8 originals + kospi_trend_ok (market_regime_ok kept registered for back-compat).
    assert len(built) == 9
    assert "kospi_trend_ok" in built
    assert "market_regime_ok" in built


def test_build_default_conditions_names_match_keys():
    for name, cond in build_default_conditions().items():
        assert cond.name == name


def test_built_conditions_integrate_with_engine(tmp_path):
    # the eight conditions satisfy the ActivationCondition protocol the engine consumes.
    from v3_trader.activation import (
        ActivationEngine,
        ActivationState,
        RvolBandClassifier,
    )
    eng = ActivationEngine(
        RvolBandClassifier(tmp_path / "rvol.jsonl"),
        conditions=build_default_conditions(),
        corroboration_map={},
    )
    ctx = ActivationContext(
        symbol="005930",
        candidate_type="INTRADAY_MOMENTUM",
        activation_required=("rvol_confirm", "spread_ok", "vwap_control"),
        raw_rvol=2.0,  # CONFIRMED
        signals={"spread_bps": 20.0, "price": 105.0, "vwap": 100.0},
        tier="large",
    )
    res = eng.evaluate(ctx)
    assert res.state is ActivationState.ACTIVATED
    assert res.unmet == ()
