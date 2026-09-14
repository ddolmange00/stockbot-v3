"""htf_support (flow/03 1단계-1) — 긴 TF(일봉+주봉) 지지 zone (Codex MAJOR 반영)."""

import datetime
import math

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.signals.specialists.htf_support import compute_htf_support_zone


def _date(i: int) -> str:
    return (datetime.date(2026, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")


def _bars(prices: list[float]) -> list[DailyBar]:
    return [
        DailyBar(date=_date(i), open=p, high=p * 1.01, low=p * 0.99, close=p, volume=1_000_000.0)
        for i, p in enumerate(prices)
    ]


# 단일 큰 V자(저점 80) → 일봉·주봉 swing-low 모두 ~79.2 → 긴 TF confluence zone
_DOWN = [round(100 - i * 0.5, 2) for i in range(41)]  # 100 -> 80
_UP = [round(80 + i * 0.5, 2) for i in range(1, 41)]  # 80.5 -> 100
_VEE = _DOWN + _UP  # 81 bars (주봉 swing-low 검출)


def test_returns_zone_near_price():
    zone = compute_htf_support_zone(_bars(_VEE), price=82.0, atr=3.0)
    assert zone is not None
    assert 75.0 <= zone.lo <= 85.0  # 저점 80 부근


def test_price_near_or_inside_zone_returned():
    # ★ MAJOR-2: 현재가가 zone 좌표 부근/내부여도 반환 (nearest_support_zone 의 가로지름 제외 회피)
    zone = compute_htf_support_zone(_bars(_VEE), price=79.5, atr=3.0)
    assert zone is not None


def test_far_above_zone_none():
    # 현재가가 지지 zone 위 5% 초과(아직 멀리) → None
    assert compute_htf_support_zone(_bars(_VEE), price=200.0, atr=3.0) is None


def test_flat_no_weekly_swing_none():
    # ★ MAJOR-1: 단조 평탄 → 주봉 swing-low 없음 → daily-only zone 도 제외 → None
    assert compute_htf_support_zone(_bars([100.0] * 81), price=100.0, atr=3.0) is None


def test_short_history_no_weekly_none():
    # ★ 긴 TF(주봉) 필수 — <60 bars → aggregate_weekly None → None
    assert compute_htf_support_zone(_bars([100, 90, 80, 90, 100] * 4), price=85.0, atr=3.0) is None


def test_corrupt_bar_none():
    # ★ MINOR-2: OHLC incoherent(high < low) → bars_finite_valid fail → honest None
    bad = _bars(_VEE)
    bad[0] = DailyBar(date="20260101", open=100, high=90, low=110, close=100, volume=1e6)
    assert compute_htf_support_zone(bad, price=82.0, atr=3.0) is None


def test_nonfinite_price_none():
    assert compute_htf_support_zone(_bars(_VEE), price=math.nan, atr=3.0) is None
