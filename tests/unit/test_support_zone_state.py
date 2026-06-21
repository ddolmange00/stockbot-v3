"""compute_support_zone_state (flow/03 1단계-3) — hold/broken/reclaim (scanner-side 완료 일봉 종가)."""

from engine.shared.market_data.daily_bar import DailyBar
from engine.signals.specialists.htf_support import (
    TAG_SUPPORT_ZONE_BROKEN,
    TAG_SUPPORT_ZONE_HOLD,
    TAG_SUPPORT_ZONE_RECLAIM,
    compute_support_zone_state,
    compute_support_zone_state_tags,
)
from engine.signals.specialists.level_confluence import ConfluenceZone


def _bar(c: float, lo: float | None = None, hi: float | None = None, v: float = 1e6) -> DailyBar:
    lo = lo if lo is not None else c * 0.99
    hi = hi if hi is not None else c * 1.01
    return DailyBar(date="20260101", open=c, high=hi, low=lo, close=c, volume=v)


def _zone(lo: float = 80.0, hi: float = 84.0) -> ConfluenceZone:
    return ConfluenceZone(lo=lo, hi=hi, center=(lo + hi) / 2, count=3)


def test_hold():
    # 현 종가 ≥ zone_lo(80) ∧ 봉내 종가 상단(cp = (85-84)/(86-84) = 0.5 ≥ 0.45)
    bars = [_bar(85, lo=84, hi=86)] * 3
    assert compute_support_zone_state(bars, _zone(80, 84)) == "hold"


def test_broken():
    # 2 연속 종가 < zone_lo x 0.995 = 79.6
    bars = [_bar(90), _bar(78), _bar(77)]
    assert compute_support_zone_state(bars, _zone(80, 84)) == "broken"


def test_reclaim():
    # 직전 종가(79) < zone_lo(80), 현 종가(85) > zone_mid(82), vol 2x 직전평균
    bars = [_bar(81, v=1e6) for _ in range(20)] + [_bar(79, v=1e6), _bar(85, v=2e6)]
    assert compute_support_zone_state(bars, _zone(80, 84)) == "reclaim"


def test_reclaim_precedence_over_hold():
    # reclaim 조건이면 hold/broken 보다 우선
    bars = [_bar(83, v=1e6) for _ in range(20)] + [_bar(79, v=1e6), _bar(83, lo=82, hi=84, v=2e6)]
    # last close 83 > zone_mid 82, prev 79 < 80, vol spike → reclaim (close 83 ≥ lo 면 hold 후보지만 reclaim 우선)
    assert compute_support_zone_state(bars, _zone(80, 84)) == "reclaim"


def test_zone_none():
    assert compute_support_zone_state([_bar(85)] * 3, None) is None


def test_short_history_none():
    assert compute_support_zone_state([_bar(85)], _zone()) is None


def test_neutral_returns_none():
    # zone 위로 멀리(종가 100, cp 낮음) — hold/broken/reclaim 아님
    # close_position 낮은 봉(하단 마감)으로 hold 탈락 확인
    low_close = [DailyBar(date="20260101", open=100, high=101, low=99, close=99.2, volume=1e6)] * 3
    assert compute_support_zone_state(low_close, _zone(80, 84)) is None


# --- compute_support_zone_state_tags (1단계-3 배선: 상태 → cohort 태그, measure-first) -----------

def test_tags_hold():
    bars = [_bar(85, lo=84, hi=86)] * 3
    assert compute_support_zone_state_tags(bars, _zone(80, 84)) == [TAG_SUPPORT_ZONE_HOLD]


def test_tags_broken():
    bars = [_bar(90), _bar(78), _bar(77)]
    assert compute_support_zone_state_tags(bars, _zone(80, 84)) == [TAG_SUPPORT_ZONE_BROKEN]


def test_tags_reclaim():
    bars = [_bar(81, v=1e6) for _ in range(20)] + [_bar(79, v=1e6), _bar(85, v=2e6)]
    assert compute_support_zone_state_tags(bars, _zone(80, 84)) == [TAG_SUPPORT_ZONE_RECLAIM]


def test_tags_none_state_emits_nothing():
    # No zone / insufficient bars -> no state -> no tag (ranking-inert no-op).
    assert compute_support_zone_state_tags([_bar(85)] * 3, None) == []
    assert compute_support_zone_state_tags([_bar(85)], _zone()) == []
