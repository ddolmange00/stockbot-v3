"""Gap-up-continuation detector + adapter (T4/AB-0002)."""
from __future__ import annotations

import pytest

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.specialists.adapters import gap_up_continuation_engine
from stockbot.strategies.signals.specialists.gapup_continuation import (
    GapUpContinuationParams,
    detect_gap_up_continuation,
)


def _bars(*, today_open, today_high, today_close, today_vol, today_low=None, n_base=24):
    """n_base flat bars (close 100, vol 1000) + one gap bar last."""
    bars = [DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(n_base)]
    lo = today_low if today_low is not None else min(today_open, today_close) - 1.0
    bars.append(DailyBar("today", today_open, today_high, lo, today_close, today_vol))
    return bars


def test_clean_gap_up_continuation_detected():
    # +5% gap, close near high (106 vs 105.9), vol 6x.
    bars = _bars(today_open=105.0, today_high=106.0, today_close=105.9, today_vol=6000.0)
    r = detect_gap_up_continuation(bars)
    assert r is not None
    assert r.is_gap_up_continuation is True
    assert 0.03 <= r.gap_pct <= 0.08
    assert r.held_high is True
    assert r.vrat >= 5.0
    assert r.reasons == []


def test_gap_too_small_rejected():
    bars = _bars(today_open=101.0, today_high=102.0, today_close=101.9, today_vol=6000.0)  # +1%
    r = detect_gap_up_continuation(bars)
    assert r is not None and r.is_gap_up_continuation is False
    assert "no_gap_up" in r.reasons


def test_gap_too_large_rejected():
    bars = _bars(today_open=110.0, today_high=111.0, today_close=110.9, today_vol=6000.0)  # +10%
    r = detect_gap_up_continuation(bars)
    assert r is not None and r.is_gap_up_continuation is False
    assert "gap_too_large" in r.reasons  # blow-off excluded


def test_faded_from_high_rejected():
    # gapped +5% but closed well off the high (104.5 vs high 106 → 1.4% > 1%).
    bars = _bars(today_open=105.0, today_high=106.0, today_close=104.5, today_vol=6000.0, today_low=103.0)
    r = detect_gap_up_continuation(bars)
    assert r is not None and r.is_gap_up_continuation is False
    assert "faded_from_high" in r.reasons
    assert r.held_high is False


def test_low_volume_rejected():
    bars = _bars(today_open=105.0, today_high=106.0, today_close=105.9, today_vol=3000.0)  # 3x < 5x
    r = detect_gap_up_continuation(bars)
    assert r is not None and r.is_gap_up_continuation is False
    assert "no_volume" in r.reasons


def test_insufficient_history_none():
    bars = _bars(today_open=105.0, today_high=106.0, today_close=105.9, today_vol=6000.0, n_base=10)
    assert detect_gap_up_continuation(bars) is None  # < min_bars=25


def test_params_validation():
    with pytest.raises(ValueError):
        GapUpContinuationParams(gap_min_pct=0.08, gap_max_pct=0.03)  # min < max
    with pytest.raises(ValueError):
        GapUpContinuationParams(close_to_high_max=1.5)
    with pytest.raises(ValueError):
        GapUpContinuationParams(min_bars=5)  # < avg_vol_window + 2


# ---- adapter (3-state) ----


def _classified(history):
    scout = ScoutResult(
        symbol="X",
        bar=BarData(symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
                    close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
                    atr_14=2.0, rvol=8.0),
        scout_score=50.0, rvol_score=50.0, level_proximity_score=50.0,
    )
    return ClassifiedCandidate(scout=scout, candidate_types=["SWING_BREAKOUT"],
                               completed_daily_history=history)


def test_adapter_no_history_is_not_evaluated():
    v = gap_up_continuation_engine(_classified(None))
    assert v.engine_name == "gap_up_continuation_engine"
    assert any("NO_DAILY_HISTORY" in vote for vote in v.votes)
    assert v.family_scores == {}


def test_adapter_detected_is_tag_only():
    # Codex MAJOR: tag-only (no playbook/activation) so the trader path can't reinterpret a
    # close-entry continuation as a prior_high breakout. Track2 measures edge first.
    hist = tuple(_bars(today_open=105.0, today_high=106.0, today_close=105.9, today_vol=6000.0))
    v = gap_up_continuation_engine(_classified(hist))
    assert "GAP_UP_CONTINUATION_DETECTED" in v.votes
    assert v.activation_conditions == []
    assert v.allowed_playbooks == []
    assert v.key_levels == {}            # no fabricated level
    assert v.family_scores == {}         # soft tag: 랭킹 무영향


def test_adapter_evaluated_false_when_no_pattern():
    hist = tuple(_bars(today_open=101.0, today_high=102.0, today_close=101.9, today_vol=6000.0))
    v = gap_up_continuation_engine(_classified(hist))
    assert not any("DETECTED" in vote for vote in v.votes)
