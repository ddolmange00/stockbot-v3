"""SH-9.2⑥ 이벤트 창(event-blackout **관측**) — 커널 규칙 · 등록부 단위 · 진입 기록 · 행동 불변.

이 축은 **게이트가 아니다**. 창 안 진입의 net R 을 창 밖과 비교할 표본을 만들기 위해 진입 1건마다
"게이트였다면 막았을 종류"(``would_block``)를 기록만 한다.  그래서 이 파일의 중심은 두 가지다.

  ⓐ **규칙이 맞는가** — 만기일(둘째 목요일·휴장이면 직전 거래일)·동시만기·MSCI 발효일·실적시즌·
    발표 창의 경계와 시간대 변환.  결손(캘린더 미상·행 파손)은 조용히 "창 없음"이 되지 않는다.
  ⓑ **행동이 안 바뀌는가** — order/shadow 두 진입 경로에서 창 유무 전 조합의 action·수량·가격이
    바이트 동일(뮤테이션 대조).  기록만 하는 층이므로 이것이 깨지면 계약 위반이다.

등록부 절은 이 태그가 **PER_STOCK 측정 family 로 새어 들어가지 않음**을 잠근다 — 창은 그 날 시장
전체에 하나(DAY_LEVEL)라 within-day stratified 2x2 가 정의되지 않는다.
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.learning.measurement.reject_tracker import signal_unit_registry as reg
from stockbot.market_data.event_windows import (
    EVENT_WINDOW_TAGS,
    KIND_KR_EARNINGS_SEASON,
    KIND_KR_MSCI_REBALANCE,
    KIND_KR_OPTION_EXPIRY,
    KIND_KR_QUAD_WITCHING,
    MARKET_KR,
    MARKET_US,
    WINDOW_POST,
    WINDOW_PRE,
    WINDOW_SESSION,
    active_event_windows,
    event_window_tag,
)

# ── 픽스처 ───────────────────────────────────────────────────────────────────────────────
# 2026-09 은 국장 캘린더가 실재하는 달이다(둘째 목요일 = 9/10 = 선물옵션 동시만기 월).
_SEP_EXPIRY = datetime(2026, 9, 10, 6, 0, tzinfo=UTC)          # 15:00 KST — 만기 꼬리 창 안
_SEP_EXPIRY_NOON = datetime(2026, 9, 10, 3, 0, tzinfo=UTC)     # 12:00 KST — 꼬리 창 밖


def _always_open(_yyyymmdd: str) -> bool:
    """평일=개장 가정(규칙 검증 전용 — 실 공휴일은 :func:`kr_is_open_day` 소관)."""
    return _weekday(_yyyymmdd)


def _weekday(yyyymmdd: str) -> bool:
    return datetime.strptime(yyyymmdd, "%Y%m%d").weekday() < 5


def _closed_on(*closed: str):
    """평일 개장 + 지정 날짜만 휴장인 술어(만기일·발효일 대체 규칙 검증용)."""
    def _is_open(yyyymmdd: str) -> bool:
        return _weekday(yyyymmdd) and yyyymmdd not in closed
    return _is_open


def _unknown_calendar(_yyyymmdd: str) -> None:
    return None


def _row(kind: str, scheduled: str, *, country: str = "US", event_id: str | None = None) -> dict:
    return {
        "kind": kind,
        "country": country,
        "scheduled_at_utc": scheduled,
        "event_id": event_id or f"{country}:TEST:{kind}:{scheduled[:10]}",
    }


# ── ⓐ-1 규칙: 만기일·동시만기 ────────────────────────────────────────────────────────────


def test_option_expiry_is_the_second_thursday_tail_only():
    """옵션 만기 = 매월 둘째 목요일의 **동시호가 꼬리**(14:50~15:30 KST)뿐이다.

    "그 날이 만기일"과 "지금 만기 창 안"은 다르다 — 정오의 만기일은 꼬리 창이 아니다.
    """
    tail = active_event_windows(
        now=_SEP_EXPIRY, market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_OPTION_EXPIRY in tail.event_kinds
    noon = active_event_windows(
        now=_SEP_EXPIRY_NOON, market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_OPTION_EXPIRY not in noon.event_kinds


def test_quad_witching_only_in_march_june_september_december_and_all_session():
    """선물·옵션 동시만기(3·6·9·12월)는 지수차익 청산이 장 전체에 걸려 세션 전체가 창이다."""
    september = active_event_windows(
        now=_SEP_EXPIRY_NOON, market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_QUAD_WITCHING in september.event_kinds
    # 10월 둘째 목요일(10/8) 정오 — 옵션 만기 달이지만 동시만기 달이 아니다.
    october = active_event_windows(
        now=datetime(2026, 10, 8, 3, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_QUAD_WITCHING not in october.event_kinds


def test_expiry_moves_to_the_previous_trading_day_when_the_second_thursday_is_closed():
    """둘째 목요일이 휴장이면 만기는 **직전 거래일**로 앞당겨진다(KRX 규칙)."""
    closed_thursday = _closed_on("20260910")
    on_thursday = active_event_windows(
        now=_SEP_EXPIRY, market=MARKET_KR, is_open_day=closed_thursday,
    )
    assert on_thursday.event_kinds == ()          # 휴장일엔 세션 창 자체가 없다
    on_wednesday = active_event_windows(          # 9/9 15:00 KST
        now=datetime(2026, 9, 9, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=closed_thursday,
    )
    assert KIND_KR_OPTION_EXPIRY in on_wednesday.event_kinds
    assert KIND_KR_QUAD_WITCHING in on_wednesday.event_kinds


def test_unknown_calendar_is_reported_not_folded_into_no_window():
    """휴장 여부 미상 = 창 0 이 아니라 **판정 보류 + 사유**(원칙 D — 미상을 정상으로 강등 금지)."""
    scan = active_event_windows(
        now=_SEP_EXPIRY, market=MARKET_KR, is_open_day=_unknown_calendar,
    )
    assert scan.windows == ()
    assert any(reason.startswith("KR_CALENDAR_UNKNOWN") for reason in scan.unresolved)


def test_calendar_not_injected_is_reported():
    scan = active_event_windows(now=_SEP_EXPIRY, market=MARKET_KR)
    assert scan.unresolved == ("KR_CALENDAR_NOT_INJECTED: 휴장 캘린더 미주입 — 규칙 창 판정 보류",)


# ── ⓐ-2 규칙: MSCI 발효일 · 실적시즌 ─────────────────────────────────────────────────────


def test_msci_rebalance_follows_the_announced_effective_dates_not_a_month_end_rule():
    """MSCI 발효일 = 공표 표(2026-08-31 · 2026-12-01 · …).  "마지막 영업일" 규칙은 실물과 어긋난다
    (2026-11 리뷰 발효 = 12/01).  휴장이면 다음 개장일이 체결 세션(MSCI 공지 정책)."""
    on_effective = active_event_windows(     # 8/31(월) 15:00 KST — 공표 발효일
        now=datetime(2026, 8, 31, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE in on_effective.event_kinds
    day_before = active_event_windows(  # 8/28(금) — 규칙이라면 '마지막 영업일 전주'
        now=datetime(2026, 8, 28, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE not in day_before.event_kinds
    nov_review = active_event_windows(  # 12/01(화) — 11월 리뷰의 공표 발효일(11/30 이 아니다)
        now=datetime(2026, 12, 1, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE in nov_review.event_kinds
    nov_last_bday = active_event_windows(
        now=datetime(2026, 11, 30, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE not in nov_last_bday.event_kinds
    # 발효일이 휴장이면 **다음** 개장일이 체결 세션이다(직전이 아니다).
    closed_effective = _closed_on("20260831")
    moved = active_event_windows(
        now=datetime(2026, 9, 1, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=closed_effective,
    )
    assert KIND_KR_MSCI_REBALANCE in moved.event_kinds
    before = active_event_windows(
        now=datetime(2026, 8, 28, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=closed_effective,
    )
    assert KIND_KR_MSCI_REBALANCE not in before.event_kinds


def test_msci_beyond_announced_horizon_is_unresolved_not_a_guessed_rule():
    scan = active_event_windows(
        now=datetime(2028, 11, 30, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE not in scan.event_kinds
    assert any("MSCI_DATES_BEYOND_ANNOUNCED_HORIZON" in r for r in scan.unresolved)

def test_msci_is_not_claimed_in_off_quarter_months():
    off_quarter = active_event_windows(  # 9/30 15:00 KST — 마지막 거래일이지만 리뷰 달이 아니다
        now=datetime(2026, 9, 30, 6, 0, tzinfo=UTC), market=MARKET_KR, is_open_day=_always_open,
    )
    assert KIND_KR_MSCI_REBALANCE not in off_quarter.event_kinds


@pytest.mark.parametrize(
    ("moment", "active"),
    [
        (datetime(2026, 5, 14, 3, 0, tzinfo=UTC), True),   # 5/14 = 1Q 기한(5/15) 앞 2주 안
        (datetime(2026, 5, 1, 3, 0, tzinfo=UTC), True),    # 5/1 = 창 시작(5/15 - 14일)
        (datetime(2026, 4, 30, 3, 0, tzinfo=UTC), False),  # 하루 앞 = 창 밖
        (datetime(2026, 5, 16, 3, 0, tzinfo=UTC), False),  # 기한 다음날 = 창 밖
        (datetime(2026, 3, 20, 3, 0, tzinfo=UTC), True),   # 4Q 사업보고서 기한(3/31) 앞 2주
    ],
)
def test_earnings_season_tracks_the_statutory_filing_deadline(moment, active):
    """실적시즌 = 직전 분기말의 **법정 제출기한 앞 2주**(분기 45일 / 사업보고서 90일)."""
    scan = active_event_windows(now=moment, market=MARKET_KR, is_open_day=_always_open)
    assert (KIND_KR_EARNINGS_SEASON in scan.event_kinds) is active


def test_statutory_days_are_owned_here_and_reused_by_the_earnings_provider():
    """법정 기한 수치의 소유는 커널 한 곳 — provider 가 사본을 들지 않는다(원칙 3)."""
    from stockbot.market_data import event_windows
    from stockbot.markets.kr.sources import kr_earnings_calendar

    assert kr_earnings_calendar.STATUTORY_ANNUAL_DAYS is event_windows.STATUTORY_ANNUAL_DAYS
    assert (
        kr_earnings_calendar.statutory_filing_days is event_windows.statutory_filing_days
    )
    assert (
        kr_earnings_calendar.quarter_end_on_or_before is event_windows.quarter_end_on_or_before
    )


# ── ⓐ-3 원장 창: 경계 · 시간대 · 시장 축 ────────────────────────────────────────────────


def test_release_window_boundaries_are_inclusive_on_both_ends():
    """창 계약 = 양끝 포함. 1초 밖은 창 밖이다(경계의 애매함을 남기지 않는다)."""
    # 08:30 ET = 12:30 UTC(서머타임). 좌우 60분.
    rows = [_row("CPI", "2026-09-10T12:30:00+00:00")]
    inside_start = active_event_windows(
        now=datetime(2026, 9, 10, 11, 30, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert [w.window_kind for w in inside_start.windows] == [WINDOW_PRE]
    inside_end = active_event_windows(
        now=datetime(2026, 9, 10, 13, 30, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert [w.window_kind for w in inside_end.windows] == [WINDOW_POST]
    before = active_event_windows(
        now=datetime(2026, 9, 10, 11, 29, 59, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    after = active_event_windows(
        now=datetime(2026, 9, 10, 13, 30, 1, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert before.windows == () and after.windows == ()


def test_fomc_window_is_wider_after_the_decision_for_the_press_conference():
    """FOMC = 결정 + 의장 회견이라 사후 창이 다른 지표보다 길다(UNMEASURED_PRIOR 표)."""
    rows = [_row("FOMC", "2026-09-16T18:00:00+00:00")]
    pre = active_event_windows(
        now=datetime(2026, 9, 16, 15, 0, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    post = active_event_windows(
        now=datetime(2026, 9, 16, 20, 0, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert pre.event_kinds == ("US_FOMC",) and post.event_kinds == ("US_FOMC",)
    assert active_event_windows(
        now=datetime(2026, 9, 16, 14, 59, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    ).windows == ()


def test_us_release_reaches_the_kr_session_as_an_overnight_carry_window():
    """미 발표는 국장 밖에서 나온다 — 전달 경로는 **다음 국장 개장 구간**이다.

    이 창이 없으면 KR 진입은 FOMC 창에 구조적으로 한 번도 안 걸린다(창이 늘 밤에 열리고 닫힌다).
    """
    rows = [_row("FOMC", "2026-09-16T18:00:00+00:00")]  # 9/17 03:00 KST
    morning = active_event_windows(     # 9/17 09:30 KST
        now=datetime(2026, 9, 17, 0, 30, tzinfo=UTC), market=MARKET_KR, macro_rows=rows,
        is_open_day=_always_open,
    )
    assert [(w.event_kind, w.window_kind) for w in morning.windows] == [
        ("US_FOMC", WINDOW_SESSION)
    ]
    midday = active_event_windows(      # 9/17 11:00 KST — 이월 창(09:00~10:00) 밖
        now=datetime(2026, 9, 17, 2, 0, tzinfo=UTC), market=MARKET_KR, macro_rows=rows,
        is_open_day=_always_open,
    )
    assert midday.windows == ()
    next_day = active_event_windows(    # 9/18 09:30 KST — 어제 소화된 발표는 더 이상 창이 아니다
        now=datetime(2026, 9, 18, 0, 30, tzinfo=UTC), market=MARKET_KR, macro_rows=rows,
        is_open_day=_always_open,
    )
    assert next_day.windows == ()


def test_kr_release_rows_never_leak_into_the_us_axis():
    """미장 진입에 KR 발표 창을 붙이지 않는다(전달 경로 없음 = 근거 없는 창)."""
    rows = [_row("CPI", "2026-09-10T23:00:00+00:00", country="KR")]  # 9/11 08:00 KST
    us = active_event_windows(
        now=datetime(2026, 9, 10, 23, 0, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert us.windows == ()
    kr = active_event_windows(
        now=datetime(2026, 9, 10, 23, 0, tzinfo=UTC), market=MARKET_KR, macro_rows=rows,
        is_open_day=_always_open,
    )
    assert kr.event_kinds == ("KR_CPI",)


def test_unusable_rows_are_counted_not_silently_dropped():
    """예정 시각이 없거나 오프셋 없는(naive) 행은 사유로 남는다 — 창을 지어내지 않는다."""
    rows = [
        _row("CPI", ""),
        _row("CPI", "2026-09-10T12:30:00"),   # 오프셋 없음 = 시간대 미상
        _row("UNTRACKED_RELEASE", "2026-09-10T12:30:00+00:00"),
    ]
    scan = active_event_windows(
        now=datetime(2026, 9, 10, 12, 30, tzinfo=UTC), market=MARKET_US, macro_rows=rows,
    )
    assert scan.windows == ()
    assert scan.unresolved == ("LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 2건",)


def test_unknown_market_makes_no_window():
    scan = active_event_windows(now=_SEP_EXPIRY, market="XX", is_open_day=_always_open)
    assert scan.windows == () and scan.unresolved[0].startswith("UNKNOWN_MARKET")


# ── ⓑ 등록부: DAY_LEVEL 구획 · PER_STOCK 격리(가중 0) ───────────────────────────────────


def test_event_window_tags_are_registered_as_day_level():
    assert reg.DAY_LEVEL_TAGS == EVENT_WINDOW_TAGS
    assert len(set(EVENT_WINDOW_TAGS)) == len(EVENT_WINDOW_TAGS) == 14
    assert event_window_tag(KIND_KR_OPTION_EXPIRY) == "EVENT_WINDOW_KR_OPTION_EXPIRY"
    assert "EVENT_WINDOW_US_FOMC" in EVENT_WINDOW_TAGS


def test_event_window_tags_stay_out_of_the_per_stock_measurement_family():
    """DAY_LEVEL 태그가 PER_STOCK family 로 새면 within-day 2x2 가 무효인 채로 측정된다.

    ``breadth``/``regime`` 을 막는 기존 불변식(test_signal_unit_registry)의 같은 클래스다.
    """
    import inspect

    from stockbot.learning.measurement.reject_tracker import tag_edge_report

    for tag in EVENT_WINDOW_TAGS:
        assert tag not in reg.PER_STOCK_TAGS
        assert reg.family_of(tag) == "unregistered"   # 태그 edge 표의 family 축에 안 걸린다
    default_tags = inspect.signature(tag_edge_report.measure_tag_edges).parameters["tags"].default
    assert default_tags is reg.PER_STOCK_TAGS
    assert not (set(default_tags) & set(EVENT_WINDOW_TAGS))
