"""Tests for v3_discord/scanner/candidate_type_classifier.py."""

import pytest

from stockbot.shared.contracts.scanner_models import BarData, ScoutResult
from stockbot.shared.utils.env_loader import Settings
from stockbot.strategies.classify.candidate_type_classifier import ClassifierParams, classify


def test_classifier_params_defaults_preserve_behavior() -> None:
    # default params == legacy hardcoded values (behavior invariance)
    p = ClassifierParams()
    assert p.rvol_momentum_min == 2.0
    assert p.rvol_orb_min == 1.5
    assert p.rvol_event_min == 5.0
    assert p.gap_pct_threshold == 0.01


def test_classifier_params_from_settings() -> None:
    s = Settings({"SCAN_CLASSIFY_RVOL_EVENT_MIN": "8.0", "SCAN_CLASSIFY_RVOL_ORB_MIN": "1.2"}, "test")
    p = ClassifierParams.from_settings(s)
    assert p.rvol_event_min == 8.0
    assert p.rvol_orb_min == 1.2
    assert p.rvol_momentum_min == 2.0  # unset → default


def test_classifier_params_from_settings_bad_value() -> None:
    p = ClassifierParams.from_settings(Settings({"SCAN_CLASSIFY_RVOL_ORB_MIN": "x"}, "test"))
    assert p.rvol_orb_min == 1.5  # fall back, no crash


def test_classifier_params_rejects_nonpositive() -> None:
    with pytest.raises(ValueError):
        ClassifierParams(rvol_orb_min=0)


def test_classify_honors_params() -> None:
    # with default rvol_event_min=5, rvol=6 → EVENT_DRIVEN (reuse the module's _scout fixture)
    assert "EVENT_DRIVEN" in classify(_scout(rvol=6.0)).candidate_types
    # raise the threshold to 10 → rvol=6 no longer EVENT_DRIVEN (config drives the gate)
    strict = ClassifierParams(rvol_event_min=10.0)
    assert "EVENT_DRIVEN" not in classify(_scout(rvol=6.0), strict).candidate_types


def _scout(
    rvol: float = 2.0,
    level_proximity_score: float = 30.0,
    prior_high: float | None = None,
    prior_low: float | None = None,
    prior_close: float | None = None,
    vwap: float | None = None,
    open_: float = 75000.0,
    close: float = 75500.0,
    atr_14: float = 1000.0,
) -> ScoutResult:
    bar = BarData(
        symbol="005930",
        trading_date="2026-05-29",
        open=open_,
        high=76000.0,
        low=74000.0,
        close=close,
        volume=2_000_000,
        market_cap_krw=500_000_000_000_000,
        avg_volume_20=1_000_000.0,
        atr_14=atr_14,
        rvol=rvol,
        prior_high=prior_high,
        prior_low=prior_low,
        prior_close=prior_close,
        vwap=vwap,
    )
    return ScoutResult(
        symbol="005930",
        bar=bar,
        scout_score=60.0,
        rvol_score=min(rvol / 10.0, 1.0) * 100.0,
        level_proximity_score=level_proximity_score,
    )


class TestClassify:
    def test_high_rvol_no_gap_is_momentum(self):
        result = classify(_scout(rvol=2.5))
        assert "INTRADAY_MOMENTUM" in result.candidate_types

    def test_moderate_rvol_is_orb(self):
        result = classify(_scout(rvol=1.6))
        assert "INTRADAY_ORB" in result.candidate_types

    def test_very_high_rvol_is_event(self):
        result = classify(_scout(rvol=6.0))
        assert "EVENT_DRIVEN" in result.candidate_types

    def test_near_vwap_adds_vwap_type(self):
        result = classify(_scout(vwap=75450.0, close=75500.0))  # 0.07% diff < 0.5%
        assert "INTRADAY_VWAP" in result.candidate_types

    def test_far_from_vwap_no_vwap_type(self):
        result = classify(_scout(vwap=70000.0, close=75500.0))
        assert "INTRADAY_VWAP" not in result.candidate_types

    def test_zero_vwap_no_crash(self):
        # vwap=0 (degenerate provider data, not caught by data_quality_gate) must not
        # divide-by-zero in _near_vwap; classify skips INTRADAY_VWAP safely (보완).
        result = classify(_scout(vwap=0.0, close=75500.0))
        assert "INTRADAY_VWAP" not in result.candidate_types

    def test_gap_up_adds_gap_follow(self):
        # actual prior-close gap >1% and open above the prior range
        result = classify(_scout(
            open_=77000.0, prior_high=75500.0, prior_low=74500.0, prior_close=75000.0
        ))
        assert "GAP_FOLLOW" in result.candidate_types

    def test_wide_prior_range_midpoint_difference_is_not_a_gap(self):
        result = classify(_scout(
            open_=75500.0, prior_high=90000.0, prior_low=60000.0, prior_close=75000.0
        ))
        assert "GAP_FOLLOW" not in result.candidate_types

    def test_missing_prior_close_does_not_infer_gap_from_range_midpoint(self):
        result = classify(_scout(
            open_=77000.0, prior_high=75500.0, prior_low=74500.0, prior_close=None
        ))
        assert "GAP_FOLLOW" not in result.candidate_types

    def test_near_prior_high_adds_swing_breakout(self):
        # close within 0.5 ATR of prior_high
        result = classify(_scout(close=75500.0, prior_high=75800.0, atr_14=1000.0))
        assert "SWING_BREAKOUT" in result.candidate_types

    def test_near_level_with_prior_low_adds_swing_pullback(self):
        result = classify(_scout(level_proximity_score=70.0, prior_low=74000.0))
        assert "SWING_PULLBACK" in result.candidate_types

    def test_no_type_matched_is_honestly_untyped(self):
        result = classify(_scout(rvol=0.5, level_proximity_score=0.0))
        assert result.candidate_types == []

    def test_no_duplicate_types(self):
        result = classify(_scout(rvol=2.5))
        assert len(result.candidate_types) == len(set(result.candidate_types))

    def test_scout_preserved(self):
        scout = _scout(rvol=2.0)
        result = classify(scout)
        assert result.scout is scout
