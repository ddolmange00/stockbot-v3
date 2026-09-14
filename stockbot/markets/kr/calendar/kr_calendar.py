"""KR 휴장 캘린더(XKRX 로컬) — 네트워크 0·기저 계층.

``trade/shared/us_calendar.py``(NYSE 규칙 계산)의 KR 형제다. KR 공휴일은 음력이 섞여 규칙 계산이
불가하므로 ``exchange_calendars`` 패키지의 XKRX 세션 테이블을 읽는다(런타임 KRX/KIS 호출 0).

**위치(2026-08-17 이관)**: 구현은 원래 ``trade/infra/runtime/idle_policy.py`` 에 있었다. 그러나
휴장 인지가 필요한 곳은 절전 정책만이 아니다 — 시세 폴 표시 세션(``trade.application.quote_poll``)도
같은 사실을 물어야 하고, 그 모듈은 무주문 표면(dashboard)이 소비하므로 ``trade.infra.runtime`` 을
import 할 수 없다(``tests/unit/test_process_boundary.py`` 의 전이 order-path 가드). 캘린더는 상위
런타임 정책이 아니라 **기저 사실**이라 여기로 옮겼다. ``idle_policy`` 는 이 모듈을 import 해 그대로
쓰므로 기존 ``idle_policy.xkrx_calendar_or_none`` 참조는 같은 객체를 계속 가리킨다(구현 1벌).
"""
from __future__ import annotations

import logging
from functools import lru_cache

from stockbot.markets.kr.calendar.market_session import TradingDayCalendar

log = logging.getLogger(__name__)


# 패키지 캘린더가 개장일로 보지만 **실측 3소스가 전부 0행**인 KR 휴장일(W3-T1/T2 2026-09-05 실측 —
# KIS 전종목 일봉 부재 · KRX Open API 0행 · KRX 벌크 아카이브 `krx_days` 명시 0종목, 양옆 거래일은
# 2,7xx 종목 정상). 20260603 = 제9회 지방선거(공휴일·4.13.2 미반영). 20260717 은 사유 **미확인**
# (임시휴장 추정 — 추정 표기)이나 거래 부재는 확정 사실이다. 여기 두면 봉 무결성 기대 세션(W3)이
# 이 날을 결번으로 세지 않고, 일봉 캐시 warm 이 네트워크 0 으로 봉인한다. 패키지가 반영하면 제거.
KR_AD_HOC_CLOSURES: frozenset[str] = frozenset({"20260603", "20260717"})


class XkrxHolidayCalendar:
    """exchange_calendars XKRX 기반 KR 휴장 판정 — 런타임 KRX 호출 0(패키지 내장 데이터+음력 규칙).

    러너 데몬(표면 export·해석)은 KIS client 가 없어 요일 폴백뿐이었다(공휴일 미인지 — 문서화된
    한계). 대표님 승인(2026-08-02)으로 exchange-calendars 를 채택해 이 갭을 메운다. 오판 방향은
    안전하다: 신규 지정 공휴일이 릴리스에 늦게 반영되면 '개장일'로 보고 폴링을 조금 더 할 뿐이고
    (실측: 4.13.2 에 2026-06-03 지방선거 미반영), 개장일을 휴장으로 오판하는 방향은 공휴일이
    제거되는 일이 없어 구조상 희박하다. 정본 세션 판정(관측 루프)은 여전히 KIS trading_calendar.
    """

    def __init__(self, cal: object) -> None:
        self._cal = cal

    def is_open_day(self, yyyymmdd: str) -> bool:
        if yyyymmdd in KR_AD_HOC_CLOSURES:
            return False
        iso = f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:]}"
        return bool(self._cal.is_session(iso))  # type: ignore[attr-defined]


def xkrx_calendar_or_none() -> TradingDayCalendar | None:
    """XKRX 캘린더 어댑터 — import/구성 실패는 None(소비자는 기존 요일 폴백 유지, fail-soft)."""
    try:
        import exchange_calendars as xcals

        return XkrxHolidayCalendar(xcals.get_calendar("XKRX"))
    except Exception as exc:
        log.info(
            "xkrx_calendar_unavailable",
            extra={"error": type(exc).__name__, "detail": str(exc)[:120]},
        )
        return None


@lru_cache(maxsize=1)
def _cached_calendar() -> TradingDayCalendar | None:
    """프로세스 수명 1벌. 어댑터 구성은 매번 같은 결과라 캐시가 사실을 바꾸지 않는다."""
    return xkrx_calendar_or_none()


def kr_is_open_day(yyyymmdd: str) -> bool | None:
    """그 날짜가 KR 개장일인가. **모르면 None**(휴장으로 접지 않는다).

    W3-T2/T3 의 기대 세션 계산(:func:`trade.shared.quant.bar_integrity.expected_sessions_between`)
    이 쓰는 술어다. 캘린더 부재·범위 밖·구현 예외는 전부 ``None`` = 미상이며, 그것을 "휴장"으로
    접으면 그 날의 결번이 영원히 안 보인다(원칙 D — 미상을 정상으로 강등 금지). 소비자는 미상을
    받으면 기대 세션 전체를 포기하고 ``UNKNOWN`` 판정을 낸다.
    """
    calendar = _cached_calendar()
    if calendar is None:
        return None
    try:
        return bool(calendar.is_open_day(yyyymmdd))
    except Exception as exc:  # 범위 밖 날짜·구현 예외 — 지어내지 않는다
        log.debug("kr_is_open_day unavailable for %s: %r", yyyymmdd, exc)
        return None
