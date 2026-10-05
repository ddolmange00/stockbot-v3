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

import importlib.metadata
import logging
import os
import sqlite3
import tempfile
import threading
from datetime import date, timedelta
from functools import lru_cache
from pathlib import Path

from stockbot.markets.kr.calendar.market_session import TradingDayCalendar

log = logging.getLogger(__name__)


# 패키지 캘린더가 개장일로 보지만 휴장인 KR 날. 2026년 둘은 **실측 3소스가 전부 0행**(W3-T1/T2 2026-09-05 실측 —
# KIS 전종목 일봉 부재 · KRX Open API 0행 · KRX 벌크 아카이브 `krx_days` 명시 0종목, 양옆 거래일은
# 2,7xx 종목 정상). 사유 원천 = KRX 보도자료 2026-05-20 「지방선거일(6월 3일) 및 제헌절(7월 17일)
# 증권·파생·일반상품시장 휴장 안내」(open.krx.co.kr 보도자료 noti_no 2026052001, 첨부 HWP sha256
# 96c92e06e97d13f7728f5002c71261d867c11b120cb4de96f547f2fddb376ad2): 20260603 = 정부의 지방선거일
# 지정, 20260717 = 제헌절 — "제헌절이 법정 공휴일로 지정되어 2026년부터 정기 휴장일에 포함
# (「관공서의 공휴일에 관한 규정」제2조)". NXT 공지 「휴장안내(제헌절, 7/17)」(2026-07-10) 도 같다.
# exchange_calendars 4.13.2 는 둘 다 모른다. 여기 두면 봉 무결성 기대 세션(W3)이 이 날을 결번으로
# 세지 않고, 일봉 캐시 warm 이 네트워크 0 으로 봉인한다. 패키지가 반영하면 제거.
#
# 2027년 둘은 **미리 공표된 휴장**(실측 아님, KRX 자체 2027 휴장일 목록은 12월 공표 예정): 노동절과
# 제헌절이 2026년부터 관공서 공휴일이 되어(대체공휴일 포함) 2027년 둘 다 토요일 → 월요일 대체공휴일.
# 원천 = 우주항공청 「2027년 월력요항」 발표(2026-06-29, kasa.go.kr 정책브리핑 plcyBrfNo=431): "올해부터
# 관공서의 공휴일로 지정된 노동절·제헌절", "5월 1~3일(노동절, 일요일 및 노동절 대체공휴일, 3일), 7월
# 17~19일(제헌절, 일요일 및 제헌절 대체공휴일, 3일)"(같은 날 뉴스웍스 기사도 같은 연휴를 적는다).
# 휴장 근거 = 「유가증권시장 업무규정」 제5조·「코스닥시장 업무규정」 제5조①
# (휴장일 = 「관공서의 공휴일에 관한 규정」의 공휴일·노동절·토요일·12월 31일 등, 찾기쉬운 생활법령
# 2026-09-15 갱신). 20270503 = 노동절 대체공휴일, 20270719 = 제헌절 대체공휴일 — 4.13.2 는 둘 다
# 모른다(나머지 2027 평일 휴장 14일은 월력요항·업무규정과 같다 — 12-31 포함). KRX 2027 목록이 나오면
# 대조해 확정한다.
KR_AD_HOC_CLOSURES: frozenset[str] = frozenset({"20260603", "20260717", "20270503", "20270719"})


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
        # 같은 프로세스의 다른 스레드(완료 일봉 세션 경계 `calendar_sessions`)와 같은 잠금 — XKRX 동시 첫 구성은
        # 패키지의 음력 공휴일 캐시를 깨뜨린다(`stockbot.shared.exchange_calendar_build`).
        from stockbot.shared.exchange_calendar_build import get_calendar

        return XkrxHolidayCalendar(get_calendar("XKRX"))
    except Exception as exc:
        log.info(
            "xkrx_calendar_unavailable",
            extra={"error": type(exc).__name__, "detail": str(exc)[:120]},
        )
        return None


class XkrxSessionTable:
    """The XKRX calendar's session set, read from a table instead of rebuilt (same answers).

    Building the calendar costs ~1.8 s CPU in every new process (pandas import + the lunar holiday
    rules) — paid per request by a short-lived data job. The session set is a pure function of the
    package version and of the day the package computed its default bounds (``exchange_calendars``
    fixes ``[today - 20y, today + 1y]`` at import), so a table written by the first process of a day
    answers every later process of that day with the calendar's own facts:
    in bounds → the session set · outside → ``ValueError`` (the calendar raises ``DateOutOfBounds``;
    :func:`kr_is_open_day` maps both to "unknown") · :data:`KR_AD_HOC_CLOSURES` applied on top.
    """

    def __init__(self, first: str, last: str, sessions: frozenset[str]) -> None:
        self._first, self._last, self._sessions = first, last, sessions

    def is_open_day(self, yyyymmdd: str) -> bool:
        if yyyymmdd in KR_AD_HOC_CLOSURES:
            return False
        date.fromisoformat(f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:]}")  # malformed → raise
        if not self._first <= yyyymmdd <= self._last:
            raise ValueError(f"{yyyymmdd} outside XKRX bounds {self._first}..{self._last}")
        return yyyymmdd in self._sessions


_TABLE_SCHEMA = "xkrx_sessions.v1"
_TABLE_SCOPE = str(os.getuid()) if hasattr(os, "getuid") else "user"
#: A derived memo (rebuilt from the package whenever absent, stale or unreadable) — per user, like
#: the SEC request throttle, so every stockbot process of this user shares it.
_TABLE_PATH = Path(tempfile.gettempdir()) / f"stockbot-xkrx-{_TABLE_SCOPE}" / "sessions.sqlite3"


def _package_version() -> str | None:
    try:
        return importlib.metadata.version("exchange_calendars")
    except importlib.metadata.PackageNotFoundError:
        return None


def _shift_years(day: date, years: int) -> date:
    """``day`` ± years as ``pandas.DateOffset(years=…)`` moves a date (29 Feb → 28 Feb)."""
    try:
        return day.replace(year=day.year + years)
    except ValueError:
        return day.replace(year=day.year + years, day=28)


def _bounds_key(today: date) -> str:
    """The default bounds ``exchange_calendars`` fixes when imported on ``today``."""
    return f"{_shift_years(today, -20).isoformat()}..{_shift_years(today, 1).isoformat()}"


def _load_session_table(path: Path, version: str, bounds: str) -> XkrxSessionTable | None:
    try:
        conn = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True, timeout=2.0)
    except sqlite3.Error:
        return None
    try:
        row = conn.execute(
            "SELECT first, last, sessions FROM tables WHERE schema = ? AND version = ? AND bounds = ?",
            (_TABLE_SCHEMA, version, bounds),
        ).fetchone()
    except sqlite3.Error:
        return None
    finally:
        conn.close()
    if row is None:
        return None
    first, last, packed = row
    sessions = frozenset(packed.split(",")) if packed else frozenset()
    return XkrxSessionTable(first, last, sessions)


def _store_session_table(path: Path, version: str, bounds: str, calendar: object) -> None:
    cal = calendar._cal  # type: ignore[attr-defined]
    first = cal.first_session.strftime("%Y%m%d")
    last = cal.last_session.strftime("%Y%m%d")
    packed = ",".join(day.strftime("%Y%m%d") for day in cal.sessions)
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        conn = sqlite3.connect(path, timeout=2.0, isolation_level=None)
        try:
            conn.execute(
                "CREATE TABLE IF NOT EXISTS tables (schema TEXT NOT NULL, version TEXT NOT NULL, "
                "bounds TEXT NOT NULL, first TEXT NOT NULL, last TEXT NOT NULL, "
                "sessions TEXT NOT NULL, PRIMARY KEY (schema, version, bounds)) STRICT"
            )
            conn.execute("DELETE FROM tables WHERE schema = ? AND bounds != ?", (_TABLE_SCHEMA, bounds))
            conn.execute(
                "INSERT OR REPLACE INTO tables VALUES (?, ?, ?, ?, ?, ?)",
                (_TABLE_SCHEMA, version, bounds, first, last, packed),
            )
        finally:
            conn.close()
    except (OSError, sqlite3.Error) as exc:
        log.info("xkrx session table not stored: %r", exc)


_CALENDAR_LOCK = threading.Lock()


@lru_cache(maxsize=1)
def _build_calendar() -> TradingDayCalendar | None:
    """This process' calendar: the day's session table when one is stored, else the package
    calendar (whose sessions are then stored for the next process of the day)."""
    version = _package_version()
    bounds = _bounds_key(date.today())
    if version is not None:
        table = _load_session_table(_TABLE_PATH, version, bounds)
        if table is not None:
            return table
    calendar = xkrx_calendar_or_none()
    if calendar is not None and version is not None and isinstance(calendar, XkrxHolidayCalendar):
        import exchange_calendars.exchange_calendar as ec

        imported = (
            f"{ec.GLOBAL_DEFAULT_START.date().isoformat()}..{ec.GLOBAL_DEFAULT_END.date().isoformat()}"
        )
        if imported == bounds:  # the package fixed today's bounds (not a process from yesterday)
            _store_session_table(_TABLE_PATH, version, bounds, calendar)
    return calendar


def _cached_calendar() -> TradingDayCalendar | None:
    """프로세스 수명 1벌. 어댑터 구성은 매번 같은 결과라 캐시가 사실을 바꾸지 않는다.

    구성(음력 공휴일 규칙 포함 ~1.2초 CPU)은 한 번만 한다 — 여러 스레드가 동시에 처음 부르면
    잠금 뒤에서 첫 구성을 기다린다(lru_cache 만으로는 동시 첫 호출이 각자 구성한다).
    """
    with _CALENDAR_LOCK:
        return _build_calendar()


def warm_kr_calendar() -> None:
    """캘린더를 지금 구성해 둔다(결과는 같다 — 첫 판정이 구성 시간을 기다리지 않게 할 뿐)."""
    _cached_calendar()


@lru_cache(maxsize=4096)
def kr_is_open_day(yyyymmdd: str) -> bool | None:
    """그 날짜가 KR 개장일인가. **모르면 None**(휴장으로 접지 않는다).

    날짜 키 memo(:func:`functools.lru_cache`): 거래일 축 함수(:func:`trading_days_between`·
    :func:`add_trading_days`)가 날짜 하나당 이 술어를 1회씩 호출하며 루프를 돈다 — 60 거래일 보유
    상한 판정이면 포지션·틱마다 ~90 회다. 개장일 여부는 같은 날짜에 대해 프로세스 수명 동안 불변
    (달력 자체가 ``_cached_calendar`` 로 이미 프로세스-단일)이라 memo 는 값 계약을 바꾸지 않는다.
    미상(None)도 캐시된다 — 캘린더가 프로세스 중간에 생기지 않기 때문이다.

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


# ── 거래일 축(STR-16, 2026-09-15) ────────────────────────────────────────────────────────────────
# 시나리오 TTL·보유 상한·time-stop 은 전부 **거래일**로 세야 한다(``STRATEGY.md`` §4 큐 TTL 5 거래일 ·
# §7-1 SWING 보유 상한 60 거래일). 달력시간(24h/120h)으로 세면 금요일에 적재된 시나리오가 주말 이틀을
# 수명으로 까먹고, 연휴가 낀 주에는 한 세션도 못 보고 만료된다. 아래 두 함수가 그 축의 SSOT 다 —
# 시나리오 큐(만료)와 포지션 관리(보유 거래일 수)가 **같은 캘린더·같은 산식**을 쓴다.
KR_MARKET = "KR"

#: ``add_trading_days`` 의 달력일 스캔 상한. KR 최장 연휴(설·추석 + 임시공휴일)로도 한 주를 넘지
#: 않으므로 60 거래일을 더해도 120 달력일이면 충분하지만, 캘린더가 범위 밖을 미상(None)으로
#: 돌려주는 구간에 들어가면 루프가 끝나지 않는다 — 상한에 닿으면 **날조 대신 None**.
_MAX_CALENDAR_SCAN_DAYS = 400


def _parse_iso_date(value: str) -> date | None:
    """``YYYY-MM-DD`` → date. 형식 불일치·비문자열 = None(호출부가 fail-loud).

    ``date.fromisoformat`` 은 ISO basic 형(``YYYYMMDD``)도 받는다 — 같은 날짜로 해석되므로
    거부하지 않는다(값이 틀릴 수 없는 관대함). 계약 표기는 확장형 ``YYYY-MM-DD`` 다.
    """
    if not isinstance(value, str):
        return None
    try:
        return date.fromisoformat(value.strip())
    except ValueError:
        return None


def _assert_market(market: str) -> None:
    if not isinstance(market, str) or market.strip().upper() != KR_MARKET:
        raise ValueError(
            f"kr_calendar.trading_days_between: market must be {KR_MARKET!r}, got {market!r} "
            "(US 는 stockbot.markets.us.calendar.us_calendar 의 동명 함수를 쓴다)"
        )


def trading_days_between(market: str, start_date: str, end_date: str) -> int | None:
    """``start_date`` **다음** 거래일부터 ``end_date`` 까지의 KR 거래일 수 (휴장일 건너뜀).

    계약(포지션 보유 거래일 수 = ``ManageContext.trading_days_held`` 의 산식):
      - 두 날짜 모두 ``YYYY-MM-DD``. ``market`` 은 ``"KR"`` 만 허용(오배선 fail-loud).
      - **start 는 세지 않는다** — 진입 당일은 보유 0 거래일이다. 진입 다음 거래일이 1.
      - ``end_date`` 자체가 거래일이면 센다(반열림 ``(start, end]``).
      - ``end_date == start_date`` → 0.

    반환 ``None`` = **미상**(XKRX 캘린더 미탑재·판정 불가 구간). 0 으로 강등하지 않는다 — 미상을
    "보유 0일"로 접으면 보유 상한·time-stop 이 영원히 발화하지 않는다(원칙 D).

    ``end_date < start_date`` 는 ``ValueError`` — 진입 이전에 보유할 수 없다(시계 역행은 결함이지
    정상 입력이 아니다).
    """
    _assert_market(market)
    start = _parse_iso_date(start_date)
    end = _parse_iso_date(end_date)
    if start is None or end is None:
        raise ValueError(
            f"trading_days_between: dates must be YYYY-MM-DD "
            f"(start={start_date!r}, end={end_date!r})"
        )
    if end < start:
        raise ValueError(
            f"trading_days_between: end_date {end_date!r} precedes start_date {start_date!r}"
        )
    count = 0
    cursor = start + timedelta(days=1)
    while cursor <= end:
        verdict = kr_is_open_day(cursor.strftime("%Y%m%d"))
        if verdict is None:
            return None  # 미상 1건이면 전체 미상(부분 계수는 사실이 아니다)
        if verdict:
            count += 1
        cursor += timedelta(days=1)
    return count


def add_trading_days(market: str, start_date: str, days: int) -> str | None:
    """``start_date`` 에서 KR 거래일 ``days`` 개를 더한 날짜(``YYYY-MM-DD``).

    :func:`trading_days_between` 의 역함수 — ``trading_days_between(m, s, add_trading_days(m, s, n))
    == n`` 이 성립한다(start 는 안 세고 도착일은 센다). ``days <= 0`` → ``start_date`` 그대로.
    캘린더 미상·스캔 상한(:data:`_MAX_CALENDAR_SCAN_DAYS`) 초과 = **None**(날조 금지).
    """
    _assert_market(market)
    start = _parse_iso_date(start_date)
    if start is None:
        raise ValueError(f"add_trading_days: start_date must be YYYY-MM-DD (got {start_date!r})")
    if not isinstance(days, int) or isinstance(days, bool):
        raise ValueError(f"add_trading_days: days must be an int (got {days!r})")
    if days <= 0:
        return start.isoformat()
    remaining = days
    cursor = start
    for _ in range(_MAX_CALENDAR_SCAN_DAYS):
        cursor += timedelta(days=1)
        verdict = kr_is_open_day(cursor.strftime("%Y%m%d"))
        if verdict is None:
            return None
        if verdict:
            remaining -= 1
            if remaining == 0:
                return cursor.isoformat()
    return None
