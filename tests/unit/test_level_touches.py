"""W3-3 레벨 터치 evidence 검증 (trade.levels.level_map — touch_count/age_bars/is_first_touch).

완료 일봉 history 기반 존 터치 사실 산출(생산+스키마·소비는 W3-5/6). 분기표(§3)·이벤트 카운트·
형성 앵커(detect_swings 재사용)·병합 후 존 기준·ATR 부재·look-ahead-safe·bars 미제공 byte-identity.
base strength/center/side 는 bars 유무와 무관(부착 메타)임을 함께 고정한다.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.structure.level_map import (
    LevelZone,
    _bar_touches_zone,
    _touch_evidence,
    build_level_map,
)
from stockbot.structure.producers._swings import Swing


@dataclass(frozen=True)
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(high: float, low: float, close: float | None = None) -> _Bar:
    c = close if close is not None else (high + low) / 2.0
    return _Bar("d", c, high, low, c, 1000.0)


# 존 [100,110] 기준 터치/비터치 봉.
_T = _bar(112.0, 98.0)   # 존 관통(low<lo·high>hi) — 터치
_N_BELOW = _bar(90.0, 80.0)  # 전량 아래(high<lo) — 비터치
_N_ABOVE = _bar(130.0, 115.0)  # 전량 위(low>hi) — 비터치


# ── 분기표(§3·원칙 H): {봉 기하} x {접근 방향} → 터치 여부 ────────────────────────────────────
def test_bar_touches_zone_branch_table() -> None:
    lo, hi = 100.0, 110.0
    # 존 관통(low<lo & high>hi)
    assert _bar_touches_zone(_bar(120.0, 90.0), lo, hi) is True
    # 존 내 종가(lo<=close<=hi)
    assert _bar_touches_zone(_bar(115.0, 95.0, close=105.0), lo, hi) is True
    # 아래서 윅 스침(high>=lo, close<lo)
    assert _bar_touches_zone(_bar(105.0, 90.0, close=95.0), lo, hi) is True
    # 위서 윅 스침(low<=hi, close>hi)
    assert _bar_touches_zone(_bar(130.0, 108.0, close=125.0), lo, hi) is True
    # 전량 아래(high<lo) — 비터치
    assert _bar_touches_zone(_bar(95.0, 80.0), lo, hi) is False
    # 전량 위(low>hi) — 비터치
    assert _bar_touches_zone(_bar(130.0, 115.0), lo, hi) is False
    # 경계 접점(high==lo) — 교차 = 터치
    assert _bar_touches_zone(_bar(100.0, 90.0), lo, hi) is True


def test_bar_touches_zone_nonfinite_is_no_touch() -> None:
    # 비유한 봉은 honest 비터치(원칙 A·날조 0).
    assert _bar_touches_zone(_bar(float("inf"), 90.0), 100.0, 110.0) is False
    assert _bar_touches_zone(_bar(120.0, float("nan")), 100.0, 110.0) is False


# ── touch_count = 이벤트(연속 터치봉 run=1) · age · is_first_touch ─────────────────────────────
def test_no_touch_fresh_zone() -> None:
    bars = [_N_BELOW, _N_BELOW, _N_BELOW]
    count, age, first = _touch_evidence(100.0, 110.0, bars, (), len(bars))
    assert count == 0          # 신규(미터치)
    assert age is None         # 형성 앵커/터치 없음 → 미형성
    assert first is True       # 현재가 접근이 최초


def test_single_touch() -> None:
    bars = [_N_BELOW, _N_BELOW, _T, _N_BELOW]
    count, age, first = _touch_evidence(100.0, 110.0, bars, (), len(bars))
    assert count == 1
    assert age == 1            # 최초 터치 idx=2 → (4-1)-2
    assert first is False      # 이미 1회 시험 → 재접근은 최초 아님


def test_three_touches() -> None:
    bars = [_T, _N_BELOW, _T, _N_BELOW, _T, _N_BELOW]
    count, age, first = _touch_evidence(100.0, 110.0, bars, (), len(bars))
    assert count == 3
    assert age == 5            # 최초 터치 idx=0 → (6-1)-0
    assert first is False


def test_many_touches() -> None:
    bars = [_T, _N_BELOW, _T, _N_BELOW, _T, _N_BELOW, _T, _N_BELOW, _T]
    count, _age, first = _touch_evidence(100.0, 110.0, bars, (), len(bars))
    assert count == 5
    assert first is False


def test_consecutive_touch_bars_are_one_event() -> None:
    # 연속 터치봉(가격이 존에 머무름)은 1 이벤트 — 떠났다 다시 와야 새 터치.
    bars = [_T, _T, _T, _N_BELOW, _T]
    count, _age, _first = _touch_evidence(100.0, 110.0, bars, (), len(bars))
    assert count == 2          # [run 0..2]=1, [run 4]=1


# ── age_bars 형성 앵커 = 존 내 최초 확정 스윙(detect_swings 재사용) ─────────────────────────────
def test_age_bars_from_swing_anchor() -> None:
    # 봉은 존을 터치하지 않지만(count 0), 존 내 확정 스윙이 있으면 그 형성 시점으로 age 산출.
    bars = [_N_BELOW] * 10
    swings = [Swing(idx=2, kind="H", price=105.0)]  # 105 ∈ [100,110]
    count, age, first = _touch_evidence(100.0, 110.0, bars, swings, len(bars))
    assert count == 0
    assert age == 7            # 형성 idx=2 → (10-1)-2 (터치봉 폴백보다 스윙 앵커 우선)
    assert first is True


def test_swing_outside_zone_ignored_falls_to_touch() -> None:
    # 존 밖 스윙은 형성 앵커 아님 → 최초 터치봉으로 폴백.
    bars = [_N_BELOW, _T, _N_BELOW, _N_BELOW]
    swings = [Swing(idx=0, kind="L", price=200.0)]  # 200 ∉ [100,110]
    count, age, _first = _touch_evidence(100.0, 110.0, bars, swings, len(bars))
    assert count == 1
    assert age == 2            # 스윙 무시 → 최초 터치 idx=1 → (4-1)-1


def test_earliest_in_zone_swing_wins() -> None:
    bars = [_N_BELOW] * 12
    swings = [
        Swing(idx=1, kind="L", price=101.0),  # 최초(가장 이른) 존 내 스윙
        Swing(idx=5, kind="H", price=109.0),
    ]
    _count, age, _first = _touch_evidence(100.0, 110.0, bars, swings, len(bars))
    assert age == 10           # 최초 앵커 idx=1 → (12-1)-1


# ── build_level_map 통합: bars 주입 시 존별 stamp · 병합 후 존 기준 · ATR 부재 · byte-identity ──
def _touching_run(low: float, high: float, n: int) -> list[_Bar]:
    """존 [low,high] 안에 드는 완료봉 run(각 봉이 그 대역을 관통)."""
    return [_bar(high + 1.0, low - 1.0) for _ in range(n)]


def test_build_level_map_stamps_evidence_when_bars_given() -> None:
    # support=100·ma_support=101, ATR=2 → merge tol=1.0 로 한 존 [100,101] 병합(폭 하한 0.5<1 미확장).
    kl = KeyLevels(support=100.0, ma_support=101.0)
    price = 95.0  # 존이 현재가 위(above)
    # 세 번 접근(사이에 비터치): 병합 존 [100,101] 대비 3 이벤트.
    touch = _bar(102.0, 99.0)
    away = _bar(90.0, 80.0)
    bars = [touch, away, touch, away, touch]
    m = build_level_map(kl, price=price, daily_atr=2.0, bars=bars)
    assert len(m.zones) == 1
    z = m.zones[0]
    assert (z.lo, z.hi) == (100.0, 101.0)  # 병합 후 존(스칼라 2개 → 1존)
    assert z.touch_count == 3              # 병합 후 **존 기준** 카운트(개별 스칼라 합산 아님)
    assert z.is_first_touch is False


def test_build_level_map_no_touch_zone_evidence_zero() -> None:
    kl = KeyLevels(support=100.0)
    # 모든 봉이 존 [100,..] 아래 → 미터치.
    bars = [_bar(90.0, 80.0) for _ in range(6)]
    m = build_level_map(kl, price=95.0, daily_atr=2.0, bars=bars)
    assert len(m.zones) == 1
    z = m.zones[0]
    assert z.touch_count == 0
    assert z.is_first_touch is True
    assert z.age_bars is None


def test_build_level_map_atr_absent_point_zone_touch() -> None:
    # ATR<=0 → tol 0(병합 없음)·폭 하한 미적용(점 존 lo==hi). 점 존 터치 카운트도 동작.
    kl = KeyLevels(support=100.0)
    bars = [_bar(101.0, 99.0), _bar(90.0, 80.0), _bar(101.0, 99.0)]  # 점 100 을 2회 관통
    m = build_level_map(kl, price=95.0, daily_atr=0.0, bars=bars)
    assert len(m.zones) == 1
    z = m.zones[0]
    assert (z.lo, z.hi) == (100.0, 100.0)  # 점 존(하한 미적용)
    assert z.touch_count == 2


def test_build_level_map_without_bars_evidence_none_byte_identical() -> None:
    # bars 미제공(기존 스캐너 scenario 경로) → evidence 전부 None·base 산식 불변.
    kl = KeyLevels(support=100.0, ma_support=101.0)
    m_no = build_level_map(kl, price=95.0, daily_atr=2.0)
    m_bars = build_level_map(
        kl, price=95.0, daily_atr=2.0, bars=[_bar(90.0, 80.0)]
    )
    assert len(m_no.zones) == 1
    z = m_no.zones[0]
    assert z.touch_count is None and z.age_bars is None and z.is_first_touch is None
    # bars 유무로 base strength/center/side/lo/hi 는 불변(evidence 만 부착).
    zb = m_bars.zones[0]
    assert (z.lo, z.hi, z.center, z.strength, z.side, z.tf) == (
        zb.lo, zb.hi, zb.center, zb.strength, zb.side, zb.tf
    )


def test_levelzone_default_evidence_none() -> None:
    # 직접 생성 소비자(기존 테스트) 하위호환: evidence 필드 default None.
    z = LevelZone(lo=1.0, hi=2.0, center=1.5, strength=3.0, sources=("a",), side="below")
    assert z.touch_count is None
    assert z.age_bars is None
    assert z.is_first_touch is None
