"""us_session — ET 앵커 세션 phase·완료판정 경계 테스트 (U1 분기표 = us_flow/shared/plan.md)."""
from __future__ import annotations

from datetime import UTC, date, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.markets.us.calendar.us_session import (
    ET,
    US_EARLY_CLOSE,
    US_REGULAR_CLOSE,
    UsSessionPhase,
    expected_us_display_session,
    latest_completed_us_session,
    us_session_phase,
)

_KST = ZoneInfo("Asia/Seoul")


def _et(y, m, d, hh, mm=0, ss=0):
    return datetime(y, m, d, hh, mm, ss, tzinfo=ET)


class TestPhaseBoundaries:
    """정규 거래일(early_close=False) — 경계 [start, end) 반개구간."""

    @pytest.mark.parametrize(
        ("hh", "mm", "expected"),
        [
            (3, 59, UsSessionPhase.CLOSED),
            (4, 0, UsSessionPhase.PRE),
            (9, 29, UsSessionPhase.PRE),
            (9, 30, UsSessionPhase.REGULAR),
            (12, 0, UsSessionPhase.REGULAR),
            (15, 59, UsSessionPhase.REGULAR),
            (16, 0, UsSessionPhase.AFTER),
            (19, 59, UsSessionPhase.AFTER),
            (20, 0, UsSessionPhase.CLOSED),
            (23, 0, UsSessionPhase.CLOSED),
        ],
    )
    def test_regular_day(self, hh, mm, expected):
        now = _et(2026, 7, 10, hh, mm)  # 금요일(거래일)
        assert us_session_phase(now, is_trading_day=True) is expected

    @pytest.mark.parametrize(
        ("hh", "mm", "expected"),
        [
            (12, 59, UsSessionPhase.REGULAR),
            (13, 0, UsSessionPhase.AFTER),   # 단축장: 13:00부터 애프터
            (15, 59, UsSessionPhase.AFTER),  # 정규장이었을 시각도 애프터
            (20, 0, UsSessionPhase.CLOSED),
        ],
    )
    def test_early_close_day(self, hh, mm, expected):
        now = _et(2026, 11, 27, hh, mm)  # 2026 단축장(연구 Ⅱ)
        assert us_session_phase(now, is_trading_day=True, early_close=True) is expected

    def test_non_trading_day_always_closed(self):
        # 2026-07-03 = 전일 휴장(7/4 토 관측 — 단축장 아님, 연구 Ⅱ 교정 사실)
        now = _et(2026, 7, 3, 12, 0)
        assert us_session_phase(now, is_trading_day=False) is UsSessionPhase.CLOSED

    def test_naive_datetime_rejected(self):
        with pytest.raises(ValueError):
            us_session_phase(datetime(2026, 7, 10, 12, 0), is_trading_day=True)


class TestDstAndTimezone:
    """DST 양편에서 KST 벽시계가 이동해도 ET 앵커는 불변 — zoneinfo 위임 증명."""

    def test_summer_kst_projection(self):
        # DST 중(2026-07): 정규 개장 09:30 ET == 22:30 KST
        now = datetime(2026, 7, 10, 22, 30, tzinfo=_KST)
        assert us_session_phase(now, is_trading_day=True) is UsSessionPhase.REGULAR

    def test_winter_kst_projection(self):
        # 표준시(2026-12): 22:30 KST == 08:30 ET → 아직 프리마켓
        now = datetime(2026, 12, 10, 22, 30, tzinfo=_KST)
        assert us_session_phase(now, is_trading_day=True) is UsSessionPhase.PRE
        # 23:30 KST == 09:30 ET → 정규장
        now2 = datetime(2026, 12, 10, 23, 30, tzinfo=_KST)
        assert us_session_phase(now2, is_trading_day=True) is UsSessionPhase.REGULAR

    def test_dst_transition_days(self):
        # 2026-03-08 DST 시작일·2026-11-01 종료일에도 ET 벽시계 기준 분류가 유지된다
        assert (
            us_session_phase(_et(2026, 3, 8, 9, 30), is_trading_day=False)
            is UsSessionPhase.CLOSED  # 일요일
        )
        utc_open_after_dst_end = datetime(2026, 11, 2, 14, 30, tzinfo=UTC)  # EST 09:30
        assert us_session_phase(utc_open_after_dst_end, is_trading_day=True) is (
            UsSessionPhase.REGULAR
        )


class TestLatestCompleted:
    _days = (date(2026, 7, 8), date(2026, 7, 9), date(2026, 7, 10))

    def test_before_close_yields_prior_day(self):
        now = _et(2026, 7, 10, 15, 59)
        assert latest_completed_us_session(now, self._days) == date(2026, 7, 9)

    def test_at_close_today_complete(self):
        now = _et(2026, 7, 10, US_REGULAR_CLOSE.hour, US_REGULAR_CLOSE.minute)
        assert latest_completed_us_session(now, self._days) == date(2026, 7, 10)

    def test_early_close_completes_at_1300(self):
        days = [date(2026, 11, 25), date(2026, 11, 27)]
        early = frozenset({date(2026, 11, 27)})
        at_1259 = _et(2026, 11, 27, 12, 59)
        at_1300 = _et(2026, 11, 27, US_EARLY_CLOSE.hour, US_EARLY_CLOSE.minute)
        assert latest_completed_us_session(at_1259, days, early_close_days=early) == (
            date(2026, 11, 25)
        )
        assert latest_completed_us_session(at_1300, days, early_close_days=early) == (
            date(2026, 11, 27)
        )

    def test_no_eligible_day_none(self):
        now = _et(2026, 7, 10, 12, 0)
        assert latest_completed_us_session(now, [date(2026, 7, 10)]) is None
        assert latest_completed_us_session(now, []) is None

    def test_naive_rejected(self):
        with pytest.raises(ValueError):
            latest_completed_us_session(datetime(2026, 7, 10, 12, 0), self._days)


class _Calendar:
    """Injected verdicts: 2026-07-03 is a full holiday, 2026-11-27 an early close."""

    def is_trading_day(self, day: date) -> bool:
        return day.weekday() < 5 and day != date(2026, 7, 3)

    def is_early_close_day(self, day: date) -> bool:
        return day == date(2026, 11, 27)


@pytest.mark.parametrize(
    ("now", "expected"),
    [
        # KIS 주간거래 = 10:00-16:00 KST on a trading day (KST date), before the ET phases.
        (datetime(2026, 7, 8, 10, 0, tzinfo=_KST), "DAY"),
        (datetime(2026, 7, 8, 15, 59, tzinfo=_KST), "DAY"),
        (datetime(2026, 7, 8, 16, 0, tzinfo=_KST), "CLOSED"),  # 03:00 ET, before pre-market
        (datetime(2026, 7, 3, 11, 0, tzinfo=_KST), "CLOSED"),  # holiday: no daytime venue
        (_et(2026, 7, 8, 9, 30), "REGULAR"),
        (_et(2026, 11, 27, 13, 0), "AFTER"),  # early close moves the after-market start
    ],
)
def test_expected_us_display_session(now, expected):
    assert expected_us_display_session(now, _Calendar()) == expected


def test_expected_us_display_session_rejects_naive():
    with pytest.raises(ValueError):
        expected_us_display_session(datetime(2026, 7, 8, 10, 0), _Calendar())
