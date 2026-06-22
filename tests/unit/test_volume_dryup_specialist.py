"""Volume Dry-Up Pullback 디텍터 (V2 volume_dryup_scanner port) 테스트.

V2 진입 5조건(chg_5d>10% / vrat<0.7 / 3~8% pullback / RSI 50~65 / close>MA20)을 known-value로
검증 + honest-None(불충분/손상) + look-ahead 없음(trailing 윈도우) + 펀넬 스레딩(adapter→tag).
bars_finite_valid 불변식(high>={open,close}>=low)을 빌더가 지킨다.
"""
from __future__ import annotations

from engine.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from engine.shared.market_data.daily_bar import DailyBar
from engine.signals.specialists.adapters import volume_dryup_engine
from engine.signals.specialists.volume_dryup import (
    VolumeDryupParams,
    detect_volume_dryup,
)


def _bar(close: float, *, vol: float = 1000.0, open_: float | None = None,
         high: float | None = None, low: float | None = None) -> DailyBar:
    o = open_ if open_ is not None else close
    hi = high if high is not None else max(o, close)
    lo = low if low is not None else min(o, close)
    return DailyBar("20260101", o, hi, lo, close, vol)


def _dryup_bars() -> list[DailyBar]:
    """choppy 평탄 base(RSI~50, MA20~100) → 강한 4일 런 → 오늘 얕은 dry-up 풀백.

    V2 5조건이 동시에 성립하도록 구성: chg_5d>10%(close[-6]는 base, 런+풀백 net >+10%),
    vrat<0.7(오늘 거래량 << 20일 baseline), 3~8% 풀백, RSI 50~65(base가 choppy라 과열 X),
    close>MA20. 결정론(빌더 고정값).
    """
    bars: list[DailyBar] = []
    # choppy 평탄 base 26봉 — RSI를 ~50 대역에 묶고 MA20 ≈ 100, 거래량 baseline 높게(2000).
    for i in range(26):
        p = 100.0 + (1.0 if i % 2 else -1.0)
        bars.append(_bar(round(p, 2), vol=2000.0))
    # 강한 4일 런 — 5일 고가 형성 + 5일 강세, 거래량 큼.
    prev = bars[-1].close
    for c in (104.0, 108.0, 113.0, 118.0):
        bars.append(_bar(c, vol=3000.0, open_=prev, high=c, low=prev))
        prev = c
    high_5d = max(b.high for b in bars[-5:])
    # 오늘: 얕은 풀백(5일 고가 대비 ~5% 아래) + 거래량 dry-up.
    today = round(high_5d * 0.95, 2)
    bars.append(_bar(today, vol=500.0, open_=round(high_5d * 0.96, 2),
                     high=round(high_5d * 0.965, 2), low=today))
    return bars


def test_dryup_detected():
    res = detect_volume_dryup(_dryup_bars())
    assert res is not None
    assert res.is_dryup_pullback is True, res.reasons
    assert res.vrat < 0.7
    assert 3.0 <= res.pullback_pct <= 8.0
    assert 50.0 <= res.rsi <= 65.0
    assert res.close > res.ma20
    assert res.chg_5d_pct > 10.0


def test_dryup_insufficient_bars_none():
    assert detect_volume_dryup([_bar(100.0)] * 10) is None   # < min_bars=22


def test_high_volume_not_dryup():
    bars = _dryup_bars()
    # replace today's bar with HIGH volume (no dry-up) → flagged.
    t = bars[-1]
    bars[-1] = DailyBar(t.date, t.open, t.high, t.low, t.close, 9999.0)
    res = detect_volume_dryup(bars)
    assert res is not None
    assert res.is_dryup_pullback is False
    assert "no_volume_dryup" in res.reasons


def test_deep_pullback_out_of_band():
    bars = _dryup_bars()
    t = bars[-1]
    high_5d = max(b.high for b in bars[-5:])
    deep = high_5d * 0.80   # ~20% pullback → out of 3-8% band
    bars[-1] = DailyBar(t.date, deep, deep, deep, deep, 500.0)
    res = detect_volume_dryup(bars)
    assert res is not None
    assert res.is_dryup_pullback is False
    assert "pullback_out_of_band" in res.reasons


def test_below_ma20_not_dryup():
    # a series in a downtrend: close ends below MA20 → flagged below_ma20 (and weak 5d).
    bars = [_bar(100.0 - i * 0.5, vol=1000.0) for i in range(30)]
    res = detect_volume_dryup(bars)
    assert res is not None
    assert res.is_dryup_pullback is False
    assert "below_ma20" in res.reasons


def test_atr_contraction_ratio_reported():
    res = detect_volume_dryup(_dryup_bars())
    assert res is not None
    # atr_contraction_ratio is a FACT, not a gate; it is set (>0 when computable).
    assert res.atr_contraction_ratio != 0.0


def test_corrupt_bar_is_none():
    bars = _dryup_bars()
    t = bars[-1]
    bars[-1] = DailyBar(t.date, t.open, t.low - 1.0, t.low, t.close, t.volume)  # high < low
    assert detect_volume_dryup(bars) is None


def test_params_validation():
    import pytest

    with pytest.raises(ValueError):
        VolumeDryupParams(pullback_min_pct=8.0, pullback_max_pct=3.0)
    with pytest.raises(ValueError):
        VolumeDryupParams(rsi_min=70.0, rsi_max=60.0)
    with pytest.raises(ValueError):
        VolumeDryupParams(vrat_max=0.0)


# ─────────────────────────────────────────────── funnel threading (adapter → tag)


def _classified(hist) -> ClassifiedCandidate:
    bar = BarData(
        symbol="005930", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )
    scout = ScoutResult(
        symbol="005930", bar=bar, scout_score=0.0, rvol_score=0.0, level_proximity_score=0.0,
    )
    return ClassifiedCandidate(
        scout=scout, candidate_types=[], completed_daily_history=hist,
        daily_history_attempted=hist is not None,
    )


def test_adapter_no_history_not_evaluated():
    v = volume_dryup_engine(_classified(None))
    assert v.votes == ["VOLUME_DRYUP_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert v.family_scores == {}


def test_adapter_detected_emits_tag_and_support():
    v = volume_dryup_engine(_classified(tuple(_dryup_bars())))
    assert "VOLUME_DRYUP_PULLBACK_DETECTED" in v.votes
    assert v.family_scores == {}                      # measure-then-weight
    assert "support" in v.key_levels                  # MA20 support (실측)
    assert v.allowed_playbooks == ["SWING_PULLBACK_BUY"]
    assert v.activation_conditions == ["level_respect"]


def test_adapter_absent_pattern_evaluated_false():
    flat = tuple(_bar(100.0, vol=1000.0) for _ in range(40))   # no pattern, analyzable
    v = volume_dryup_engine(_classified(flat))
    assert v.votes == ["VOLUME_DRYUP_EVALUATED_FALSE"]


def test_adapter_unusable_history_not_evaluated():
    short = tuple(_bar(100.0) for _ in range(5))   # < min_bars → detector None
    v = volume_dryup_engine(_classified(short))
    assert v.votes == ["VOLUME_DRYUP_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]
