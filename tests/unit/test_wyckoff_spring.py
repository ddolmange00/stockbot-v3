"""Wyckoff Spring 디텍터 + 어댑터 분기표 테스트 (배치2 S10 — 원칙 H 케이스 전수).

레인지 픽스처: 28봉 레인지(low 100·close 105·vol 1000) 위에 spring/reclaim/test 변주를 얹는다.
지지 = spring 봉 이전 20봉 최저 low(100). 이론 prior 임계(1.5x vol·2봉 복귀·0.7x test)는
WyckoffSpringParams 기본값 그대로 검증(shadow 보정 대상 값 자체가 계약).
"""
from __future__ import annotations

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.specialists.adapters.cohort import wyckoff_spring_engine
from stockbot.strategies.signals.specialists.wyckoff_spring import (
    WYCKOFF_SPRING_DETECTED,
    WYCKOFF_SPRING_TESTED,
    detect_wyckoff_spring,
)


def _bar(close: float, *, vol: float = 1000.0, open_: float | None = None,
         high: float | None = None, low: float | None = None) -> DailyBar:
    o = open_ if open_ is not None else close
    hi = high if high is not None else max(o, close)
    lo = low if low is not None else min(o, close)
    return DailyBar("20260101", o, hi, lo, close, vol)


def _range_bars(n: int = 28) -> list[DailyBar]:
    """트레이딩 레인지: close 105·low 100·high 110·vol 1000 — 지지(20봉 최저 low)=100."""
    return [_bar(105.0, low=100.0, high=110.0) for _ in range(n)]


# --------------------------------------------------------------------------- #
# detect — spring 성립/불성립 분기
# --------------------------------------------------------------------------- #

def test_same_bar_spring_detected():
    """이탈봉 자신이 종가 복귀(classic shakeout): low 97<지지 100 ∧ vol 2000>=1.5x1000 ∧ close 103>100."""
    bars = [*_range_bars(), _bar(103.0, low=97.0, vol=2000.0), _bar(104.0, low=102.0)]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is True
    assert r.support == 100.0
    assert r.spring_low == 97.0
    assert r.spring_idx == 28 and r.reclaim_idx == 28


def test_next_bar_reclaim_detected():
    """이탈봉 종가는 지지 아래(99), 다음 봉 종가 복귀(103) — reclaim_within=2 내 복귀 = spring."""
    bars = [
        *_range_bars(),
        _bar(99.0, low=97.0, vol=2000.0),   # undercut·종가 미복귀
        _bar(103.0, low=98.0),               # 복귀봉
        _bar(104.0, low=102.0),
    ]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is True
    assert r.spring_idx == 28 and r.reclaim_idx == 29
    assert r.spring_low == 97.0  # spring~reclaim 구간 최저


def test_low_volume_undercut_not_spring():
    """저거래 undercut(vol 1200 < 1.5x1000) = no-demand 하락 — 트랩 아님 → 미검출."""
    bars = [*_range_bars(), _bar(103.0, low=97.0, vol=1200.0), _bar(104.0, low=102.0)]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is False
    assert r.reasons == ["no_spring_in_window"]


def test_no_reclaim_within_window_is_breakdown():
    """복귀 없이 지지 아래 지속(브레이크다운) → 미검출."""
    bars = [*_range_bars(), _bar(99.0, low=97.0, vol=2000.0), _bar(98.5, low=97.5), _bar(98.0, low=97.2)]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is False


def test_setup_dead_when_last_close_below_spring_low():
    """복귀 후 재차 spring 저점 아래 종가 = 트랩 실패 확정 → 미검출(셋업 사망 가드)."""
    bars = [
        *_range_bars(),
        _bar(103.0, low=97.0, vol=2000.0),   # spring(동일봉 복귀)
        _bar(96.0, low=95.0),                # spring 저점(97) 아래 종가 — 진짜 브레이크다운
    ]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is False


def test_insufficient_or_corrupt_bars_none():
    assert detect_wyckoff_spring(_range_bars(10)) is None  # min_bars 미달
    bad = [*_range_bars(), DailyBar("d", 103.0, 110.0, float("nan"), 103.0, 2000.0), _bar(104.0)]
    assert detect_wyckoff_spring(bad) is None              # 손상 봉 → honest None


# --------------------------------------------------------------------------- #
# detect — Test(저거래 재방문) 분기
# --------------------------------------------------------------------------- #

def test_low_volume_test_confirms():
    """복귀 후 저거래 재방문(low 99<=지지 100 ∧ >spring_low 97 ∧ vol 600<=0.7x1000) → tested=True."""
    bars = [
        *_range_bars(),
        _bar(103.0, low=97.0, vol=2000.0),         # spring
        _bar(102.0, low=99.0, vol=600.0),           # 저거래 Test(지지 재방문·spring 저점 사수)
        _bar(104.0, low=102.0),
    ]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is True and r.tested is True


def test_high_volume_revisit_is_not_test():
    """재방문이 고거래(900 > 0.7x1000=700)면 공급 소진 증거 아님 → tested=False(검출은 유지)."""
    bars = [*_range_bars(), _bar(103.0, low=97.0, vol=2000.0), _bar(102.0, low=99.0, vol=900.0), _bar(104.0, low=102.0)]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is True and r.tested is False


# --------------------------------------------------------------------------- #
# adapter — votes/key_levels/정직 상태
# --------------------------------------------------------------------------- #

def _classified(history) -> ClassifiedCandidate:
    bar = BarData(symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
                  close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
                  atr_14=2.0, rvol=8.0)
    scout = ScoutResult(symbol="X", bar=bar, scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_PULLBACK"],
        completed_daily_history=history,
    )


def test_adapter_emits_detected_and_levels():
    bars = (*_range_bars(), _bar(103.0, low=97.0, vol=2000.0), _bar(104.0, low=102.0))
    vote = wyckoff_spring_engine(_classified(bars))
    assert WYCKOFF_SPRING_DETECTED in vote.votes
    assert vote.key_levels["support"] == 100.0
    assert vote.key_levels["wyckoff_spring_low"] == 97.0
    assert vote.family_scores == {}            # trade-inert(랭킹 무영향)
    assert vote.allowed_playbooks == []        # SL1b: stamp 금지(grant 는 랭커 재구성)


def test_adapter_tested_tag_added():
    bars = (*_range_bars(), _bar(103.0, low=97.0, vol=2000.0), _bar(102.0, low=99.0, vol=600.0), _bar(104.0, low=102.0))
    vote = wyckoff_spring_engine(_classified(bars))
    assert WYCKOFF_SPRING_DETECTED in vote.votes and WYCKOFF_SPRING_TESTED in vote.votes


def test_adapter_honest_states():
    assert "NOT_EVALUATED" in " ".join(wyckoff_spring_engine(_classified(None)).votes)
    flat = (*_range_bars(30), _bar(105.0, low=101.0))  # spring 없음 → 분석가능 non-pattern
    assert "EVALUATED_FALSE" in " ".join(wyckoff_spring_engine(_classified(flat)).votes)


def test_trailing_windows_exclude_spring_bar_lookahead_pin():
    """look-ahead 회귀 pin(검수 권고): 지지·거래량 baseline 은 spring 봉 **이전** 창만 쓴다.

    판별 픽스처: spring 봉 vol=1500 = 정확히 1.5x(baseline 1000). baseline 이 spring 봉 자신을
    포함하면 avg 가 1025 로 올라 임계 1537.5 > 1500 → 미검출로 뒤집힌다. 검출됨 = 자기 봉 제외 증명.
    support==100 assert 는 지지 창의 spring 봉 제외를 동시 증명(포함이면 support=97 → undercut 불성립).
    """
    bars = [*_range_bars(), _bar(103.0, low=97.0, vol=1500.0), _bar(104.0, low=102.0)]
    r = detect_wyckoff_spring(bars)
    assert r is not None and r.detected is True
    assert r.support == 100.0
