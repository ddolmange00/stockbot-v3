"""시세 폴 루프(QL) — 데스크가 보는 종목의 현재가·전일 대비를 워커가 주기적으로 갱신한다.

owner 2026-08-05: *"종목들 현재시세·어제 장마감 대비 몇퍼 움직였는지 안 나오네"* + *"종목검색해서
나온 한 종목은 그 시간 실시간으로."*

**왜 워커인가**: 지금까지 현재가는 러너(observe 루프)가 만드는 ``marks.json`` 뿐이었고, 러너는 꺼져
있다(owner 의도 — 자동매매 비가동). 그래서 조회 화면이 통째로 비었다. 이 모듈은 **자동매매와 무관한
조회 기능**을 러너 없이 세우는 자리이며, 계정 없는 시세 전용 키(``KisQuoteOnlyConfig`` — 계좌 필드
자체가 없어 주문·잔고가 구조적으로 불가)만 쓴다.

**2단 폴**:
  · 기본 :data:`BASE_INTERVAL_SEC` (15초) — 관심종목 + 포폴 목표 + 보유(core/shadow). 국내
    관심종목은 KIS 멀티시세(30종목/호출)로 전수 갱신하며, 비정상 폭증 방지 상한
    :data:`MAX_TARGETS` (500)을 넘는 경우만 **사유와 함께 기록**한다.
  · 활성 조회 :data:`ACTIVE_INTERVAL_SEC` (7초) — 데스크가 분석 화면에서 남긴 "보는 중" 마커의
    종목만. 화면을 닫으면 마커가 TTL(:data:`WATCH_TTL_SEC`, 2분)로 만료돼 자동 복귀한다
    (비열람 종목에 고빈도 콜을 쓰지 않는다).

**값은 응답 필드 그대로**: 전일 대비·대비율(``change``/``change_pct``)은 KIS 가 이미 계산해
주므로 재계산하지 않는다(``prdy_vrss``·``prdy_ctrt``, 부호는 ``prdy_vrss_sign`` — 원본이 절대값을
담는 경우가 있어 부호 코드로 확정한다. 형제 파서 ``kis_index_realtime``·``night_market`` 과 같은
규약). 기준가(``stck_sdpr``)로 교차검산해 어긋나면 **값을 고치지 않고 플래그**만 남긴다(정직).

**세션 표시 분모**: NXT 는 미장 PRE/AFTER 와 같이 **직전 완료 정규장 종가(``stck_sdpr``)** 대비
``session_change_pct`` 를 따로 싣는다. 장중 REGULAR 의 ``change_pct`` 와 같은 분모지만, 화면이
"정규장 종가 대비" 라고 말할 수 있게 필드를 명시한다. 기준가가 없으면 분모·% 를 비운다(날조 0).

**장외**: 시장별 지원 세션 밖에서는 그 시장의 기본 폴을 돌리지 않는다(콜 0). 미장은 DAY·PRE·
REGULAR·AFTER, 국장은 표시 전용으로 NXT(08:00~08:50·15:40~20:00)까지 지원한다. 이는 주문/manage
게이트와 독립이다. **휴장일**(XKRX 확정)은 요일과 무관하게 국장 세션이 ``CLOSED`` 다 — 폴 0이고
"최근 완료 거래일"도 그날을 건너뛴다(DK-7·2026-08-17 실사고). 캘린더가 모름이면 기존 요일 동작이다.
NXT 체결이 확인되지 않으면 ``NXT_REFERENCE``, 20시 뒤 같은 거래일의 마지막 검증 NXT 가격은
``NXT_CLOSE``로 보존해 정규장 종가가 새 현재가처럼 덮어쓰지 못하게 한다. **CLOSED 국면의 활성
조회는 UN 통합보드가 아니라 KRX(J)+NXT(NX) 조합**(:func:`fetch_kr_closed_quote`)이다 — 통합보드
현재가는 마감 후에도 마지막 NXT 체결이라, 단일 조회는 NXT 가격을 "정규장 종가·전일 대비"로
오기록한다(2026-08-26 실사고).

🔴 주문 경계: 이 모듈은 시세 TR 만 호출한다. 주문·잔고 클라이언트를 만들지 않고, 러너·kill·env 를
건드리지 않는다.
"""
from __future__ import annotations

import logging
from collections.abc import Callable, Container, Iterable, Sequence
from dataclasses import dataclass, field, replace
from datetime import UTC, date, datetime, timedelta
from datetime import time as dt_time
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none
from stockbot.markets.kr.feed.kis_daily_minute_records import (
    DAILY_MINUTE_CHART_PATH,
    build_daily_minute_chart_params,
)
from stockbot.markets.kr.feed.kis_daily_records import (
    DAILY_CHART_PATH,
    build_daily_chart_params,
    parse_daily_bars,
)
from stockbot.markets.kr.feed.kis_minute_records import parse_minute_bars
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import ET, UsSessionPhase, us_session_phase
from stockbot.shared.paths import (
    quote_poll_path,
    quote_watch_dir,
)
from stockbot.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from stockbot.shared.utils.time_utils import (
    is_kr_manage_session,
    utc_now,
)

logger = logging.getLogger(__name__)

QUOTE_POLL_SCHEMA_VERSION = "quote_poll.v1"

BASE_INTERVAL_SEC = 15.0     # 기본 폴 주기(관심·목표·보유 · KR은 30종목 배치)
ACTIVE_INTERVAL_SEC = 7.0    # "보는 중" 종목 주기(체감 실시간 — REST 한계 정직)
OFF_HOURS_ACTIVE_INTERVAL_SEC = 7.0   # 프리·애프터·NXT도 활성 종목은 체감 실시간
WATCH_TTL_SEC = 120.0        # "보는 중" 마커 수명(데스크가 30초마다 재발행)
MAX_TARGETS = 500            # 비정상 원장 폭증 안전 상한(정상 관심종목은 전수 폴)
# 동시 고빈도 대상 상한(2026-08-05 교차검수 S2). 데스크는 화면 하나만 보는데 마커가 쌓이면
# 7초 주기 × N 으로 콜이 곱해진다 — 최신 요청 5건까지만 고빈도로 돌린다.
MAX_ACTIVE_WATCHES = 5
STALE_MULTIPLIER = 3         # age > 3×주기 = STALE 라벨(화면 판정 기준 SSOT)
# 이상치 대역(2026-08-05 교차검수 S2). KRX 일일 변동 한도는 ±30% 라 ±40% 를 넘는 "전일 대비"는
# 정상 시세가 아니라 파싱·기준가 오류(권리락 미반영 등)일 가능성이 높다. 값을 고치지 않고
# **INVALID 라벨**을 붙여 화면·프리필이 후보에서 빼게 한다(날조 0 · 침묵 0).
MAX_ABS_CHANGE_PCT = 40.0
MIN_PRICE = 1.0
MAX_PRICE = 100_000_000.0

_KR_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_KR_MARKET_DIV = "UN"  # KIS official unified KRX+NXT quote board
_KR_BULK_TR_ID = "FHKST11300006"
_KR_BULK_PATH = "/uapi/domestic-stock/v1/quotations/intstock-multprice"
_KR_BULK_MAX_SYMBOLS = 30
_KR_BULK_KRX_MARKET_DIV = "J"
# 소수 종목은 기존 단건 TR이 더 단순하다. 3종목부터 멀티시세를 사용하면 전수 관심종목을
# 30개씩 묶으면서 활성 조회 1건의 세션 사다리 계약은 그대로 유지할 수 있다.
_KR_BULK_MIN_SYMBOLS = 3
# 부호 코드(전 KIS 시세 TR 공통) — 형제 파서와 같은 집합. 미지 코드는 값 폐기(0 강등 금지).
_SIGN_UP = frozenset({"1", "2"})
_SIGN_FLAT = frozenset({"3"})
_SIGN_DOWN = frozenset({"4", "5"})
# 우선순위(상한 초과 시 남기는 순서) — 돈이 걸린 것부터.
_PRIORITY = {"HOLDING": 0, "TARGET": 1, "WATCHLIST": 2}
_KR_TZ = ZoneInfo("Asia/Seoul")
_NXT_OPEN, _NXT_PRE_CLOSE, _NXT_CLOSE = dt_time(8, 0), dt_time(8, 50), dt_time(20, 0)
_KR_REGULAR_OPEN, _KR_REGULAR_MANAGE_CLOSE = dt_time(9, 0), dt_time(15, 40)
_US_CALENDAR = UsTradingCalendar()
_US_DAY_OPEN_KST, _US_DAY_CLOSE_KST = dt_time(10, 0), dt_time(16, 0)
# KR 확정 휴장 캘린더는 **지연 구성**한다(:func:`_kr_holiday_calendar_or_none`) — import 시점에 만들면
# 이 모듈을 읽는 표면(데스크 판독)까지 XKRX 세션 계산만큼 느려진다. ``_built`` 플래그가 "아직 안 만듦"과
# "만들었는데 미가용(None)"을 구분해, 패키지가 없는 환경에서 매 폴·매 판독마다 재시도하지 않는다.
_kr_holiday_calendar: Any = None
_kr_holiday_calendar_built = False
# 직전 개장일 역행 상한(일). 국내 최장 연휴(추석·설 + 주말)를 넉넉히 덮는다. 캘린더가 고장 나
# 모든 날을 휴장이라 답해도 무한 루프가 되지 않게 하는 안전판이며, 초과하면 요일 폴백으로 답한다.
_MAX_PREVIOUS_TRADING_DAY_LOOKBACK = 14


@dataclass(frozen=True)
class QuoteTarget:
    symbol: str
    market: str          # KR | US
    source: str          # HOLDING | TARGET | WATCHLIST | ACTIVE_VIEW

    @property
    def key(self) -> tuple[str, str]:
        return (self.symbol, self.market)


@dataclass(frozen=True)
class Quote:
    """시세 1건.

    라이브 스냅샷의 ``change_pct`` 는 KIS 응답값 그대로이다. 단, 00~08시 날지 지정
    마감 복원은 동일 스냅샷에 전일 대비가 없어 KIS 원주가 일봉 종가 2개로 산출한다.
    이 예외는 ``source=kis_daily_krx_close[_plus_nxt_minute]``로 추적 가능하다.
    """

    symbol: str
    market: str
    price: float
    prev_close: float | None
    change: float | None
    change_pct: float | None
    currency: str
    asof_utc: str
    session: str                  # DAY | PRE | REGULAR | AFTER | NXT | CLOSED | OFF_HOURS
    source: str                   # 어떤 TR 에서 왔는지(진위 추적)
    consistency_flag: str | None = None  # 응답 %와 기준가 계산이 어긋날 때만
    session_prices: dict[str, float] = field(default_factory=dict)
    # A price ladder without observation dates silently joins yesterday's NXT with today's KRX.
    # Keep one receipt per session so a transition/restart can retain only same-trading-day facts.
    session_observed_at: dict[str, str] = field(default_factory=dict)
    regular_close: float | None = None
    session_change_pct: float | None = None
    status: str = "LIVE"
    expected_session: str | None = None
    provider_asof: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol, "market": self.market, "price": self.price,
            "prev_close": self.prev_close, "change": self.change,
            "change_pct": self.change_pct, "currency": self.currency,
            "asof_utc": self.asof_utc, "session": self.session, "source": self.source,
            "consistency_flag": self.consistency_flag,
            "session_prices": dict(self.session_prices),
            "session_observed_at": dict(self.session_observed_at),
            "regular_close": self.regular_close,
            "session_change_pct": self.session_change_pct,
            "status": self.status,
            "expected_session": self.expected_session,
            "provider_asof": self.provider_asof,
        }


@dataclass(frozen=True)
class QuoteFailure:
    symbol: str
    market: str
    code: str
    detail: str
    expected_session: str
    asof_utc: str
    source: str

    def to_dict(self) -> dict[str, str]:
        return {
            "symbol": self.symbol,
            "market": self.market,
            "code": self.code,
            "detail": self.detail,
            "expected_session": self.expected_session,
            "asof_utc": self.asof_utc,
            "source": self.source,
        }


@dataclass(frozen=True)
class QuoteFetchOutcome:
    quote: Quote | None
    failure: QuoteFailure | None = None


def is_us_regular_session(now: datetime | None = None) -> bool:
    """미장 정규장 여부 — **표시용 폴 게이트**다.

    집행 게이트가 아니다(미장 주문 경로는 이 술어를 쓰지 않는다). 공유 NYSE 달력과 ET
    세션 커널을 그대로 사용해 휴장일과 13:00 조기폐장을 평일 16:00으로 오인하지 않는다.
    """
    moment = now or utc_now()
    et_now = moment.astimezone(ET)
    trading_day = _US_CALENDAR.is_trading_day(et_now.date())
    return us_session_phase(
        moment,
        is_trading_day=trading_day,
        early_close=_US_CALENDAR.is_early_close_day(et_now.date()),
    ) is UsSessionPhase.REGULAR


def expected_us_display_session(
    now: datetime, calendar: UsTradingCalendar = _US_CALENDAR,
) -> str:
    """Return the only US session that may be labelled current at ``now``.

    KIS daytime trading is a distinct 10:00-16:00 KST venue. PRE/REGULAR/AFTER/CLOSED
    come from the shared ET calendar, including holidays and early closes.
    """
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")
    kst = now.astimezone(_KR_TZ)
    if (
        _US_DAY_OPEN_KST <= kst.time().replace(tzinfo=None) < _US_DAY_CLOSE_KST
        and calendar.is_trading_day(kst.date())
    ):
        return "DAY"
    et_now = now.astimezone(ET)
    return us_session_phase(
        now,
        is_trading_day=calendar.is_trading_day(et_now.date()),
        early_close=calendar.is_early_close_day(et_now.date()),
    ).name


_US_SESSION_LABEL_KO = {
    "DAY": "주간거래",
    "PRE": "프리마켓",
    "REGULAR": "정규장",
    "AFTER": "애프터마켓",
    "CLOSED": "장 마감",
}


def us_no_current_session_trade_reason(expected: str, observed: str | None = None) -> str:
    """Describe an active US session that has not printed a trade yet.

    KIS ``inquire-ccnl`` returns the latest available trade, so the provider-owned session
    can legitimately remain on the preceding session until the first current-session print.
    """
    expected_label = _US_SESSION_LABEL_KO.get(expected, expected)
    if observed:
        observed_label = _US_SESSION_LABEL_KO.get(observed, observed)
        return (
            f"{expected_label} 신규 체결 없음 · 마지막 확인 체결은 {observed_label}입니다. "
            "전일 정규장 종가를 참고값으로 표시합니다."
        )
    return f"{expected_label} 신규 체결 없음 · 전일 정규장 종가를 참고값으로 표시합니다."


def _kr_holiday_calendar_or_none() -> Any:
    """XKRX 휴장 캘린더(지연 구성·프로세스당 1회 재사용). 미가용이면 ``None`` = 모름.

    첫 구성은 XKRX 세션 테이블 계산이라 수 초가 걸리고 이후 조회는 메모리 lookup 이라, 7초·15초
    주기 폴과 매 화면 판독이 매번 재구성하지 않도록 memoize 한다. 구성 실패(패키지 부재·데이터
    손상)는 ``None`` 이며 소비자는 기존 요일 폴백을 유지한다(원칙 A: 모름을 휴장으로 날조하지 않는다).
    """
    global _kr_holiday_calendar, _kr_holiday_calendar_built
    if not _kr_holiday_calendar_built:
        _kr_holiday_calendar = xkrx_calendar_or_none()
        _kr_holiday_calendar_built = True
    return _kr_holiday_calendar


def _kr_confirmed_holiday(value: date) -> bool:
    """``value`` 가 **확정 휴장일**이면 True. 모름·미가용·조회실패는 False(요일 폴백 유지).

    ``is_open_day`` 가 ``False`` 를 준 경우만 차단한다 — 워커 스캔 슬롯·브리핑 발행 게이트(DK-7)와
    같은 관례로, ``None``(모름)을 휴장으로 승격하지 않는다. 조회 예외도 흡수한다: XKRX 세션 범위는
    구성 시점 기준 ±1년이라 장수 프로세스가 경계를 넘으면 ``DateOutOfBounds`` 가 나는데, 전파시키면
    시세 폴 자체가 침묵 정지한다(휴장 판정 하나 때문에 시세 화면을 잃지 않는다).
    """
    calendar = _kr_holiday_calendar_or_none()
    if calendar is None:
        return False
    try:
        return calendar.is_open_day(value.strftime("%Y%m%d")) is False
    except Exception as exc:
        logger.info("KR holiday calendar lookup failed for %s: %r", value.isoformat(), exc)
        return False


def _is_kr_non_trading_day(value: date) -> bool:
    """주말 또는 **확정 휴장일**. 모름은 거래일로 본다(날조 0)."""
    return value.weekday() >= 5 or _kr_confirmed_holiday(value)


def expected_kr_display_session(now: datetime) -> str:
    """Display quote phase for KR, independent from the 09:00-15:40 order gate.

    NXT PRE is observable 08:00-08:50 and AFTER 15:40-20:00.  During the shared main
    market window, the unified REGULAR quote remains the display authority.
    This function must never be reused as an order/manage authorization predicate.

    휴장 게이트(DK-7 잔여 — 2026-08-17 광복절 대체공휴일 실사고): 요일만 보던 이 함수가 휴장 평일에
    REGULAR/NXT 를 반환해 ①``poll_once`` 가 종일 KIS 시세를 폴하고(실측: 50건씩 반복) ②받은 값이
    ``LIVE``/``REGULAR`` 로 라벨돼 화면이 장중인 것처럼 보였다. 확정 휴장이면 ``CLOSED`` 다 —
    ``CLOSED`` 는 이미 "기본 폴 비활성 + 종가 참조" 계약이라 새 상태를 만들지 않는다.
    ``is False``(확정)만 차단하고 모름·캘린더 미가용은 기존 요일 동작을 그대로 둔다.
    """
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")
    local = now.astimezone(_KR_TZ)
    if _is_kr_non_trading_day(local.date()):
        return "CLOSED"
    clock = local.time().replace(tzinfo=None)
    if _NXT_OPEN <= clock < _NXT_PRE_CLOSE:
        return "NXT"
    if _KR_REGULAR_OPEN <= clock < _KR_REGULAR_MANAGE_CLOSE:
        return "REGULAR"
    if _KR_REGULAR_MANAGE_CLOSE <= clock < _NXT_CLOSE:
        return "NXT"
    return "CLOSED"


def _number(raw: Any) -> float | None:
    try:
        value = float(str(raw).strip().replace(",", ""))
    except (TypeError, ValueError):
        return None
    return value if value == value and abs(value) != float("inf") else None


def _signed(magnitude: float | None, sign_code: str) -> float | None:
    """``prdy_vrss_sign`` 으로 부호 확정(원본이 절대값이어도 안전). 미지 코드 → None."""
    if magnitude is None:
        return None
    size = abs(magnitude)
    if sign_code in _SIGN_UP:
        return size
    if sign_code in _SIGN_DOWN:
        return -size
    if sign_code in _SIGN_FLAT:
        return 0.0
    return None


def parse_kr_quote(symbol: str, output: dict[str, Any], *, session: str, now_iso: str) -> Quote | None:
    """``FHKST01010100``(inquire-price) output → :class:`Quote`. 현재가 없으면 None(날조 0).

    필드는 2026-08-05 라이브 probe 로 확인한 것만 쓴다(``scripts/probe_kis_price_band.py`` 출력의
    80필드): ``stck_prpr``(현재가) · ``prdy_vrss``(전일 대비) · ``prdy_ctrt``(대비율) ·
    ``prdy_vrss_sign``(부호) · ``stck_sdpr``(기준가 = 전일 종가).
    """
    price = _number(output.get("stck_prpr"))
    if price is None or price <= 0:
        return None
    sign = str(output.get("prdy_vrss_sign", "")).strip()
    change = _signed(_number(output.get("prdy_vrss")), sign)
    change_pct = _signed(_number(output.get("prdy_ctrt")), sign)
    prev_close = _number(output.get("stck_sdpr"))
    flag = _consistency_flag(price, prev_close, change_pct)
    requested_session = str(session or "CLOSED").upper()
    actual_session = requested_session
    traded = (_number(output.get("acml_vol")) or 0) > 0
    opened = (_number(output.get("stck_oprc")) or 0) > 0
    # Backwards-compatible OFF_HOURS probing still verifies actual NXT activity.  New callers pass
    # the explicit display phase.  In an NXT window with no NXT print, the unified board value is a
    # reference close, never a live NXT price.  거래일 판정은 ``expected_kr_display_session`` 과 같은
    # 술어를 쓴다(확정 휴장 평일에는 NXT 로 승격하지 않는다 — DK-7 클래스 일관).
    if requested_session == "OFF_HOURS":
        try:
            local = datetime.fromisoformat(now_iso).astimezone(_KR_TZ)
        except ValueError:
            local = None
        if (
            local is not None and not _is_kr_non_trading_day(local.date())
            and (
                _NXT_OPEN <= local.time().replace(tzinfo=None) < _NXT_PRE_CLOSE
                or _KR_REGULAR_MANAGE_CLOSE <= local.time().replace(tzinfo=None) < _NXT_CLOSE
            )
            and traded and opened
        ):
            actual_session = "NXT"
    elif requested_session == "NXT" and not (traded and opened):
        actual_session = "NXT_REFERENCE"
    elif requested_session == "CLOSED":
        actual_session = "CLOSED"
    price_key = "REGULAR" if actual_session == "REGULAR" else (
        "NXT" if actual_session == "NXT" else "CLOSE"
    )
    # ``regular_close`` = 표시용 "직전 완료 정규장 종가" 분모.
    #   · REGULAR: 전일 종가(stck_sdpr) — 장중 전일 대비
    #   · NXT:     전일 종가(stck_sdpr) — 장전·야간 NXT 를 완료 정규장 종가와 비교(미장 PRE/AFTER 와 대칭)
    #   · OFF_HOURS(NXT 활동 없음): 응답 현재가 = 정적 완료 종가 그 자체
    # 기준가가 없으면 분모를 지어내지 않는다 → 화면이 "정규장 종가 미확보"로 말하게 둔다.
    regular_close: float | None
    session_change_pct: float | None
    if actual_session == "NXT":
        regular_close = prev_close if prev_close is not None and prev_close > 0 else None
        session_change_pct = (
            (price / regular_close - 1.0) * 100.0 if regular_close is not None else None
        )
    elif actual_session == "REGULAR":
        regular_close = prev_close if prev_close is not None and prev_close > 0 else None
        session_change_pct = change_pct
    else:
        # OFF_HOURS: 정적 종가. 세션 등락은 없다.
        regular_close = price
        session_change_pct = None
    status = (
        "LIVE" if actual_session in {"REGULAR", "NXT"}
        else ("CLOSE" if actual_session == "CLOSED" else "REFERENCE")
    )
    return Quote(
        symbol=symbol, market="KR", price=price, prev_close=prev_close, change=change,
        change_pct=change_pct, currency="KRW", asof_utc=now_iso, session=actual_session,
        source="kis_inquire_price_unified_krx_nxt", consistency_flag=flag,
        session_prices={price_key: price},
        session_observed_at={price_key: now_iso},
        regular_close=regular_close,
        session_change_pct=session_change_pct,
        status=status,
        expected_session=requested_session,
    )


def _consistency_flag(
    price: float, prev_close: float | None, change_pct: float | None,
) -> str | None:
    """응답 %와 기준가 계산이 크게 어긋나면 사유. **값은 고치지 않는다**(응답이 권위).

    어긋남 자체가 정보다 — 기준가가 권리락 등으로 조정됐거나 필드 의미가 바뀐 신호일 수 있다.
    """
    if change_pct is None or prev_close is None or prev_close <= 0:
        return None
    computed = (price / prev_close - 1.0) * 100.0
    if abs(computed - change_pct) <= 0.15:  # 반올림·틱 오차 허용
        return None
    return (
        f"응답 등락률 {change_pct:.2f}% 와 기준가 계산 {computed:.2f}% 가 어긋남"
        f"(기준가 {prev_close:g}) — 응답 값을 그대로 표시합니다"
    )


def _query_kr_price(client: Any, symbol: str, market_div: str) -> dict[str, Any] | None:
    """inquire-price 원 output 1건 — 실패는 None(로그). 파싱 전 raw 가 필요한 조합 경로가 공유한다."""
    try:
        payload = client.query(
            tr_id=client.config.tr_ids.price,
            path=_KR_PRICE_PATH,
            params={"FID_COND_MRKT_DIV_CODE": market_div, "FID_INPUT_ISCD": symbol},
        )
    except Exception as exc:
        logger.info("quote poll KR %s (%s) failed: %r", symbol, market_div, exc)
        return None
    output = payload.get("output") if isinstance(payload, dict) else None
    return output if isinstance(output, dict) else None


def fetch_kr_quote(
    client: Any, symbol: str, *, session: str, now_iso: str, market_div: str = _KR_MARKET_DIV,
) -> Quote | None:
    """국내 1종목 현재가(계정없는 quote 클라이언트). 실패는 None(로그) — 폴 전체를 죽이지 않는다."""
    output = _query_kr_price(client, symbol, market_div)
    if output is None:
        return None
    quote = parse_kr_quote(symbol, output, session=session, now_iso=now_iso)
    if quote is None or market_div == _KR_MARKET_DIV:
        return quote
    return replace(
        quote,
        source=(
            "kis_inquire_price_nxt" if market_div == "NX"
            else "kis_inquire_price_krx_regular"
        ),
    )


def _fetch_kr_dated_completed_quote(
    client: Any,
    symbol: str,
    *,
    completed_date: date,
    throttle_fn: Callable[[], None] | None = None,
) -> Quote | None:
    """00~08시 직전 완료 거래일의 KRX 종가 + NXT 마지막 실체결을 날지로 복원.

    ``inquire-price``는 이 시간대에 영업일·체결시각 필드가 없고 새 날지의 거래량 0
    기준가를 준다(2026-08-27 05~06시 KST 실측). 당일분봉도 새 날지 20:00의
    미래 placeholder를 주므로 금지한다. 일자지정 TR만 ``stck_bsop_date``와
    ``stck_cntg_hour``를 같이 주므로 다음 두 원자 사실을 조인한다.

    * KRX ``inquire-daily-itemchartprice`` 원주가 일봉: 정규장 종가 + 직전 종가.
    * NX ``inquire-time-dailychartprice``: 해당 거래일 15:40~19:59의 마지막
      거래량>0 분봉. 타 날지·거래량0 0 placeholder는 폐기한다.

    NXT 실체결이 없어도 날짜 확정 KRX 종가는 돌려준다. 호출자는 이
    ``CLOSE`` 영수증을 캐시해 같은 완료 거래일을 7초마다 재조회하지 않는다.
    """
    day = completed_date.strftime("%Y%m%d")
    start = (completed_date - timedelta(days=_MAX_PREVIOUS_TRADING_DAY_LOOKBACK)).strftime(
        "%Y%m%d"
    )
    try:
        regular_payload = client.query(
            tr_id=client.config.tr_ids.daily_chart,
            path=DAILY_CHART_PATH,
            params=build_daily_chart_params(
                symbol,
                start_yyyymmdd=start,
                end_yyyymmdd=day,
                market_div="J",
                adjusted_price="1",  # 원주가: NXT 실체결가와 같은 가격 축
            ),
        )
    except Exception as exc:
        logger.info("quote poll KR dated regular close %s (%s) failed: %r", symbol, day, exc)
        regular_payload = None
    finally:
        # 성공·실패 모두 KIS 1시도로 계산한다. 다음 NX 또는 fallback 스냅샷 전 간격.
        if throttle_fn is not None:
            throttle_fn()

    daily_bars = parse_daily_bars(regular_payload or {})
    regular = next((bar for bar in daily_bars if bar.date == day), None)
    if regular is None:
        return None
    previous = max(
        (bar for bar in daily_bars if bar.date < day),
        key=lambda bar: bar.date,
        default=None,
    )
    previous_close = previous.close if previous is not None else None
    change = regular.close - previous_close if previous_close is not None else None
    change_pct = (
        (regular.close / previous_close - 1.0) * 100.0
        if previous_close is not None and previous_close > 0 else None
    )
    regular_stamp = datetime.combine(
        completed_date, dt_time(15, 30), tzinfo=_KR_TZ,
    ).astimezone(UTC).isoformat()
    base = Quote(
        symbol=symbol,
        market="KR",
        price=regular.close,
        prev_close=previous_close,
        change=change,
        change_pct=change_pct,
        currency="KRW",
        asof_utc=regular_stamp,
        session="CLOSED",
        source="kis_daily_krx_close",
        session_prices={"CLOSE": regular.close},
        session_observed_at={"CLOSE": regular_stamp},
        regular_close=regular.close,
        session_change_pct=None,
        status="CLOSE",
        expected_session="CLOSED",
        provider_asof=regular_stamp,
    )

    try:
        nxt_payload = client.query(
            tr_id=client.config.tr_ids.daily_minute_chart,
            path=DAILY_MINUTE_CHART_PATH,
            params=build_daily_minute_chart_params(
                symbol,
                date_yyyymmdd=day,
                anchor_hhmmss="200000",
                market_div="NX",
            ),
        )
    except Exception as exc:
        logger.info("quote poll KR dated NXT close %s (%s) failed: %r", symbol, day, exc)
        return base

    nxt_bars = [
        bar for bar in parse_minute_bars(nxt_payload, market="KR")
        if bar.timestamp.astimezone(_KR_TZ).date() == completed_date
        and _KR_REGULAR_MANAGE_CLOSE
        <= bar.timestamp.astimezone(_KR_TZ).time().replace(tzinfo=None)
        < _NXT_CLOSE
        and bar.volume > 0
    ]
    if not nxt_bars:
        return base
    last = max(nxt_bars, key=lambda bar: bar.timestamp)
    nxt_stamp = last.timestamp.astimezone(UTC).isoformat()
    return replace(
        base,
        price=last.close,
        asof_utc=nxt_stamp,
        session="NXT_CLOSE",
        source="kis_daily_krx_close_plus_nxt_minute",
        session_prices={"CLOSE": regular.close, "NXT": last.close},
        session_observed_at={"CLOSE": regular_stamp, "NXT": nxt_stamp},
        session_change_pct=(last.close / regular.close - 1.0) * 100.0,
        provider_asof=nxt_stamp,
    )


def fetch_kr_closed_quote(
    client: Any, symbol: str, *, now_iso: str, moment: datetime,
    throttle_fn: Callable[[], None] | None = None,
    prior: dict[str, Any] | None = None,
) -> Quote | None:
    """마감(CLOSED) 국면의 정직한 활성 조회 시세 — UN 통합보드 단일 조회의 NXT 오염 수리.

    통합보드(UN) 현재가는 NXT 마감 뒤에도 **마지막 NXT 체결**이라, 그 값을 CLOSED 로 실으면
    화면이 NXT 가격을 "정규장 종가 · 전일 종가 대비"로 잘못 말한다(2026-08-26 066570 실사고:
    NXT 199,100 이 전일 종가 200,500 대비 -0.70% "마감"으로 표시).
      ① KRX(J) 보드 = 당일 정규장 종가 + 공식 전일 대비(prdy_ctrt) — CLOSED 의 권위 값.
      ② 같은 저녁(거래일 20:00~24:00 KST)은 NXT(NX) 보드를 추가 조회한다 — 체결이 검증되면
         ``NXT_CLOSE``(price = NXT 종가, 분모 = 당일 정규장 종가).
      ③ 00:00~08:00 KST에 직전 거래일 ``CLOSE`` 영수증이 없는 활성 종목은
         :func:`_fetch_kr_dated_completed_quote`로 일자지정 KRX 일봉+NX 분봉을 딱 1회
         복원한다. 체결일·시각이 없는 새벽 단건/NX 시세와 미래 placeholder 당일
         분봉은 계속 금지한다. 복원된 CLOSE 영수증은 후속 폴에서 승계해 재조회하지 않는다.
    """
    local = moment.astimezone(_KR_TZ)
    clock = local.time().replace(tzinfo=None)
    completed_date = _latest_completed_kr_date(moment)
    if clock < _NXT_OPEN and not _has_kr_session_receipt(prior, "CLOSE", completed_date):
        recovered = _fetch_kr_dated_completed_quote(
            client,
            symbol,
            completed_date=completed_date,
            throttle_fn=throttle_fn,
        )
        if recovered is not None:
            return recovered

    base = fetch_kr_quote(
        client, symbol, session="CLOSED", now_iso=now_iso, market_div="J",
    )
    if base is None:
        return None
    same_evening = (
        not _is_kr_non_trading_day(local.date())
        and clock >= _NXT_CLOSE
    )
    if not same_evening:
        return base
    if throttle_fn is not None:
        throttle_fn()
    nxt_output = _query_kr_price(client, symbol, "NX")
    if nxt_output is None:
        return base
    nxt_price = _number(nxt_output.get("stck_prpr"))
    traded = (_number(nxt_output.get("acml_vol")) or 0) > 0
    opened = (_number(nxt_output.get("stck_oprc")) or 0) > 0
    if nxt_price is None or nxt_price <= 0 or not (traded and opened):
        return base
    regular = base.price
    return replace(
        base,
        price=nxt_price,
        session="NXT_CLOSE",
        status="CLOSE",
        session_prices={"CLOSE": regular, "NXT": nxt_price},
        session_observed_at={"CLOSE": now_iso, "NXT": now_iso},
        regular_close=regular,
        session_change_pct=(nxt_price / regular - 1.0) * 100.0,
        source="kis_inquire_price_krx_close_plus_nxt",
    )


def fetch_kr_quotes_bulk(
    client: Any,
    symbols: Sequence[str],
    *,
    session: str,
    now_iso: str,
    market_div: str = _KR_BULK_KRX_MARKET_DIV,
) -> dict[str, QuoteFetchOutcome]:
    """국내 멀티시세 1배치(최대 30종목) → 요청 심볼별 명시적 성공/실패.

    KIS 공식 ``FHKST11300006`` 응답은 단건 시세와 필드명이 다르다. 2026-08-21 읽기 전용
    실응답으로 ``inter_shrn_iscd``·``inter2_prpr``·``inter2_prdy_clpr``·``prdy_ctrt``를
    확인했고, 여기서 단건 파서의 입력 형상으로 **이름만 매핑**한다. 값·등락률은 재계산하지 않는다.
    일부 행 누락도 배치 전체 성공으로 숨기지 않고 해당 심볼의 failure receipt로 남긴다.
    """
    requested = tuple(dict.fromkeys(
        str(symbol or "").strip().upper() for symbol in symbols if str(symbol or "").strip()
    ))
    if not requested:
        return {}
    if len(requested) > _KR_BULK_MAX_SYMBOLS:
        raise ValueError(f"KR bulk quote supports at most {_KR_BULK_MAX_SYMBOLS} symbols")
    params: dict[str, str] = {}
    for index, symbol in enumerate(requested, start=1):
        params[f"FID_COND_MRKT_DIV_CODE_{index}"] = market_div
        params[f"FID_INPUT_ISCD_{index}"] = symbol
    try:
        payload = client.query(
            tr_id=_KR_BULK_TR_ID,
            path=_KR_BULK_PATH,
            params=params,
        )
    except Exception as exc:
        logger.info("quote poll KR bulk failed (%d symbols): %r", len(requested), exc)
        return {
            symbol: QuoteFetchOutcome(None, QuoteFailure(
                symbol, "KR", "PROVIDER_ERROR",
                f"KIS 멀티시세 오류({type(exc).__name__})",
                session, now_iso, "kis_intstock_multprice",
            ))
            for symbol in requested
        }
    raw_rows = payload.get("output") if isinstance(payload, dict) else None
    rows = raw_rows if isinstance(raw_rows, list) else []
    parsed: dict[str, Quote] = {}
    requested_set = set(requested)
    for raw in rows:
        if not isinstance(raw, dict):
            continue
        symbol = str(raw.get("inter_shrn_iscd") or "").strip().upper()
        if symbol not in requested_set:
            continue
        normalized = {
            "stck_prpr": raw.get("inter2_prpr"),
            "prdy_vrss": raw.get("inter2_prdy_vrss"),
            "prdy_vrss_sign": raw.get("prdy_vrss_sign"),
            "prdy_ctrt": raw.get("prdy_ctrt"),
            "stck_sdpr": raw.get("inter2_prdy_clpr") or raw.get("inter2_sdpr"),
            "stck_oprc": raw.get("inter2_oprc"),
            "acml_vol": raw.get("acml_vol"),
        }
        quote = parse_kr_quote(symbol, normalized, session=session, now_iso=now_iso)
        if quote is not None:
            parsed[symbol] = replace(
                quote,
                source=(
                    "kis_intstock_multprice_nxt"
                    if market_div == "NX" else "kis_intstock_multprice_unified_krx_nxt"
                ),
            )
    return {
        symbol: (
            QuoteFetchOutcome(parsed[symbol]) if symbol in parsed
            else QuoteFetchOutcome(None, QuoteFailure(
                symbol, "KR", "NO_USABLE_QUOTE",
                "KIS 멀티시세 응답에서 해당 종목의 검증 가능한 가격을 받지 못했습니다.",
                session, now_iso, "kis_intstock_multprice",
            ))
        )
        for symbol in requested
    }


def _has_kr_session_receipt(row: object, key: str, expected_date: date) -> bool:
    if not isinstance(row, dict):
        return False
    receipts = row.get("session_observed_at")
    prices = row.get("session_prices")
    return (
        isinstance(receipts, dict) and isinstance(prices, dict)
        and _number(prices.get(key)) is not None
        and _kst_date(receipts.get(key)) == expected_date
    )


def _kst_date(raw: object) -> date | None:
    if not isinstance(raw, str) or not raw:
        return None
    try:
        stamp = datetime.fromisoformat(raw)
    except ValueError:
        return None
    if stamp.tzinfo is None:
        stamp = stamp.replace(tzinfo=UTC)
    return stamp.astimezone(_KR_TZ).date()


def _previous_trading_day(value: date) -> date:
    """``value`` 직전의 개장일 — 주말과 **확정 휴장일**을 건너뛴다(모름이면 거래일로 본다).

    캘린더가 모름이면 직전 평일을 낸다(요일-only 이던 옛 거동과 동일). 역행은
    :data:`_MAX_PREVIOUS_TRADING_DAY_LOOKBACK` 일로 bound 한다 — 캘린더가 고장 나 모든 날을 휴장이라
    답해도 무한 루프가 되지 않게. 상한을 넘기면 요일 기준 직전 평일로 정직하게 되돌아간다.
    """
    result = value - timedelta(days=1)
    for _ in range(_MAX_PREVIOUS_TRADING_DAY_LOOKBACK):
        if not _is_kr_non_trading_day(result):
            return result
        result -= timedelta(days=1)
    fallback = value - timedelta(days=1)
    while fallback.weekday() >= 5:
        fallback -= timedelta(days=1)
    logger.warning(
        "KR trading-day lookback exhausted from %s — falling back to the previous weekday %s",
        value.isoformat(), fallback.isoformat(),
    )
    return fallback


def _latest_completed_kr_date(moment: datetime) -> date:
    """Latest **trading** date whose NXT window is complete under the display-session convention.

    휴장 게이트(DK-7 잔여 — 2026-08-17 실사고): 옛 구현은 요일만 봐서 휴장 평일 20:00 이후에 그
    휴장일 자신을 "최근 완료 거래일"로 답했다. 이 값은 NXT 종가 영수증의 날짜 대조에 쓰이므로
    (:func:`_project_verified_kr_nxt_close` · :func:`_merge_kr_session_history`), **비거래일 날짜로
    각인된 종가**가 화면의 마지막 결정 기준이 될 수 있었다. 확정 휴장일이면 직전 개장일로 내려간다.
    """
    local = moment.astimezone(_KR_TZ)
    today = local.date()
    if _is_kr_non_trading_day(today):
        return _previous_trading_day(today)
    clock = local.time().replace(tzinfo=None)
    if _NXT_PRE_CLOSE <= clock < _KR_REGULAR_OPEN or clock >= _NXT_CLOSE:
        return today
    return _previous_trading_day(today)


def _project_verified_kr_nxt_close(
    row: dict[str, Any], *, moment: datetime, expected_session: str,
) -> dict[str, Any]:
    """Turn the last verified NXT tick into a close receipt even when no 20:00 poll ran.

    Base holdings stop polling when the display session closes.  Therefore a 19:59 row can remain
    labelled ``LIVE/NXT`` forever unless the user happens to keep that symbol active.  Poll time is
    not required to close a receipt: its venue observation timestamp proves which trading date the
    NXT value belongs to.
    """
    if expected_session != "CLOSED" or str(row.get("session") or "").upper() != "NXT":
        return row
    completed_date = _latest_completed_kr_date(moment)
    prices = row.get("session_prices")
    receipts = row.get("session_observed_at")
    if not isinstance(prices, dict) or not isinstance(receipts, dict):
        return row
    nxt_price = _number(prices.get("NXT"))
    observed = receipts.get("NXT")
    if nxt_price is None or nxt_price <= 0 or _kst_date(observed) != completed_date:
        return row
    result = dict(row)
    regular = _number(prices.get("REGULAR"))
    result.update({
        "price": nxt_price,
        "asof_utc": str(observed),
        "session": "NXT_CLOSE",
        "status": "CLOSE",
        "expected_session": "CLOSED",
        "regular_close": regular,
        "session_change_pct": (
            (nxt_price / regular - 1.0) * 100.0
            if regular is not None and regular > 0 else None
        ),
    })
    return result


def _merge_kr_session_history(
    row: dict[str, Any], prior: dict[str, Any] | None, *, moment: datetime,
) -> dict[str, Any]:
    """Join only date-addressable KR session prices and preserve the completed NXT close.

    KIS unified ``inquire-price`` can revert to a static regular close after NXT.  Poll time is not
    trade time, so blindly replacing the prior row made the Desk report that static close as a new
    live price.  This projection retains a verified NXT print only when its receipt belongs to the
    relevant trading date; old undated cache rows are deliberately not carried.
    """
    result = dict(row)
    if not isinstance(prior, dict):
        return result
    prior_prices = prior.get("session_prices")
    prior_receipts = prior.get("session_observed_at")
    if not isinstance(prior_prices, dict) or not isinstance(prior_receipts, dict):
        return result

    local_date = moment.astimezone(_KR_TZ).date()
    expected = str(result.get("expected_session") or result.get("session") or "").upper()
    current_prices = dict(result.get("session_prices") or {})
    current_receipts = dict(result.get("session_observed_at") or {})

    def carry(key: str, expected_date: date) -> bool:
        """해당 거래일 영수증을 현재 행에 보장한다 — 단 **더 신선한 현재 영수증을 덮지 않는다**.

        마감 국면 조합 폴(:func:`fetch_kr_closed_quote`)은 현재 행에 이미 당일 NXT/CLOSE
        영수증을 싣는다. 구 carry 는 무조건 prior 로 덮어 21시의 신선 NXT 종가를 19시대
        영수증으로 되돌렸다.
        """
        current_value = _number(current_prices.get(key))
        current_observed = current_receipts.get(key)
        current_ok = (
            current_value is not None and current_value > 0
            and _kst_date(current_observed) == expected_date
        )
        value = _number(prior_prices.get(key))
        observed = prior_receipts.get(key)
        prior_ok = (
            value is not None and value > 0 and _kst_date(observed) == expected_date
        )
        if current_ok and (not prior_ok or str(current_observed) >= str(observed)):
            return True
        if not prior_ok:
            return False
        current_prices[key] = value
        current_receipts[key] = str(observed)
        return True

    if expected == "NXT":
        if carry("REGULAR", local_date):
            result["regular_close"] = current_prices["REGULAR"]
            if str(result.get("session") or "").upper() == "NXT":
                result["session_change_pct"] = (
                    float(result["price"]) / current_prices["REGULAR"] - 1.0
                ) * 100.0
    elif expected == "CLOSED":
        completed_date = _latest_completed_kr_date(moment)
        carried_nxt = carry("NXT", completed_date)
        carry("REGULAR", completed_date)
        carry("CLOSE", completed_date)
        if carried_nxt:
            result.update({
                "price": current_prices["NXT"],
                "asof_utc": current_receipts["NXT"],
                "session": "NXT_CLOSE",
                "status": "CLOSE",
            })
            # 분모 우선순위: 정확한 종가 조회(CLOSE, J 보드) > 장중 마지막 체결(REGULAR).
            regular = (
                _number(current_prices.get("CLOSE"))
                if _kst_date(current_receipts.get("CLOSE")) == completed_date else None
            )
            if regular is None or regular <= 0:
                regular = _number(current_prices.get("REGULAR"))
            result["regular_close"] = regular
            result["session_change_pct"] = (
                (current_prices["NXT"] / regular - 1.0) * 100.0
                if regular is not None and regular > 0 else None
            )
        else:
            result["session"] = "CLOSED"
            result["status"] = "CLOSE"

    result["session_prices"] = current_prices
    result["session_observed_at"] = current_receipts
    return result


def fetch_us_quote_outcome(
    fetch_fn: Callable[[str], Any] | None, symbol: str, *, session: str, now_iso: str,
    prior: dict[str, Any] | None = None,
) -> QuoteFetchOutcome:
    """미장 1종목 — ``us_trade`` 의 기존 ``fetch_us_quote``(HHDFS00000300) 산출을 그대로 옮긴다.

    필드(``last``·``base``·``diff``·``rate``)는 그 모듈이 이미 실측·파싱한 것이라 여기서 다시
    해석하지 않는다(사본 금지). ``fetch_fn`` 미주입 = 미장 폴 비활성.
    """
    if fetch_fn is None:
        return QuoteFetchOutcome(None, QuoteFailure(
            symbol, "US", "PROVIDER_DISABLED", "미장 시세 provider가 기동되지 않았습니다.",
            session, now_iso, "quote_poll",
        ))
    try:
        quote = fetch_fn(symbol)
    except Exception as exc:
        logger.info("quote poll US %s failed: %r", symbol, exc)
        return QuoteFetchOutcome(None, QuoteFailure(
            symbol, "US", "PROVIDER_ERROR", f"시세 provider 오류({type(exc).__name__})",
            session, now_iso, "kis_overseas_quote",
        ))
    if quote is None:
        return QuoteFetchOutcome(None, QuoteFailure(
            symbol, "US", "NO_TRADE_THIS_SESSION",
            "현재 세션에서 검증 가능한 체결 또는 기준 가격을 받지 못했습니다.",
            session, now_iso, "kis_overseas_quote",
        ))
    last = _number(getattr(quote, "last", None))
    if last is None or last <= 0:
        failure_code = str(getattr(quote, "failure_code", "") or "INVALID_QUOTE").upper()
        failure_reason = str(
            getattr(quote, "failure_reason", "") or "provider 현재가가 없거나 0 이하입니다."
        )
        return QuoteFetchOutcome(None, QuoteFailure(
            symbol, "US", failure_code, failure_reason,
            str(getattr(quote, "expected_session", None) or session), now_iso,
            str(getattr(quote, "source", None) or "kis_overseas_quote"),
        ))
    actual_session = str(getattr(quote, "session", None) or session).upper()
    expected_session = str(getattr(quote, "expected_session", None) or session).upper()
    status = str(getattr(quote, "status", None) or "LIVE").upper()
    change = _number(getattr(quote, "diff", None))
    base = _number(getattr(quote, "base", None))
    if (base is None or base <= 0) and change is not None:
        base = last - change
    # One observation carries only prices re-verified in THIS fetch.  Copying the prior
    # dictionary retained yesterday's DAY/PRE/AFTER values without dates and made a stale
    # session ladder look current after midnight/restart.
    prices: dict[str, float] = {}
    supplied_prices = getattr(quote, "session_prices", None)
    if isinstance(supplied_prices, dict):
        prices.update({
            str(key).upper(): float(value) for key, value in supplied_prices.items()
            if isinstance(value, (int, float)) and not isinstance(value, bool) and value > 0
        })
    if actual_session in {"DAY", "PRE", "REGULAR", "AFTER"}:
        prices[actual_session] = last
    regular_close = _number(getattr(quote, "regular_close", None))
    session_change_pct: float | None = None
    # 정규장 밖의 가격은 모두 가장 최근 정규장 종가와 비교한다. KIS ``diff/rate`` 또는
    # ``base`` 는 조회 TR/세션에 따라 기준 의미가 달라질 수 있으므로 DAY/PRE/AFTER 표시 기준으로
    # 재사용하지 않는다. 정규장만 공식 전일 대비 값을 그대로 보존한다.
    if actual_session in {"DAY", "PRE", "AFTER"} and regular_close is not None:
        session_change_pct = (last / regular_close - 1.0) * 100.0
    row = Quote(
        symbol=symbol, market="US", price=last, prev_close=base,
        change=change,
        change_pct=_number(getattr(quote, "rate", None)),
        currency="USD", asof_utc=now_iso, session=actual_session,
        source=str(getattr(quote, "source", None) or (
            "kis_overseas_day_minute" if actual_session == "DAY"
            else "kis_overseas_session_trade"
        )),
        session_prices=prices, regular_close=regular_close,
        session_change_pct=session_change_pct,
        status=status, expected_session=expected_session,
        provider_asof=(str(getattr(quote, "provider_asof", "") or "") or None),
    )
    failure_code = str(getattr(quote, "failure_code", "") or "").upper()
    failure_reason = str(getattr(quote, "failure_reason", "") or "").strip()
    failure = None
    if status != "LIVE" or failure_code:
        failure = QuoteFailure(
            symbol, "US", failure_code or status,
            failure_reason or "현재 세션 체결 대신 명시된 기준 가격을 표시합니다.",
            expected_session, now_iso, row.source,
        )
    return QuoteFetchOutcome(row, failure)


def fetch_us_quote_row(
    fetch_fn: Callable[[str], Any] | None, symbol: str, *, session: str, now_iso: str,
    prior: dict[str, Any] | None = None,
) -> Quote | None:
    """Backward-compatible quote-only projection."""
    return fetch_us_quote_outcome(
        fetch_fn, symbol, session=session, now_iso=now_iso, prior=prior,
    ).quote


# ── "보는 중" 마커 ───────────────────────────────────────────────────────────


def write_watch_marker(
    state_dir: str | Path | None, symbol: str, market: str = "KR",
    *, now: datetime | None = None,
) -> Path:
    """데스크가 분석 화면을 여는 동안 남기는 마커(TTL :data:`WATCH_TTL_SEC`).

    파일명이 ``<market>_<symbol>.json`` 이라 같은 종목을 다시 열어도 마커가 늘지 않는다(재발행 =
    같은 파일 덮어쓰기 = TTL 연장).
    """
    code = str(symbol).strip().upper()
    board = str(market or "KR").strip().upper()
    if board not in {"KR", "US"} or not code.replace(".", "").replace("-", "").isalnum():
        raise ValueError(f"unsafe quote watch target: {market!r}/{symbol!r}")
    path = quote_watch_dir(state_dir) / f"{board}_{code}.json"
    write_json(path, {
        "symbol": code, "market": board,
        "requested_at_utc": (now or utc_now()).isoformat(),
        "ttl_sec": WATCH_TTL_SEC,
    })
    return path


def load_active_watches(
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    known_symbols: Container[str] | None = None,
    limit: int = MAX_ACTIVE_WATCHES,
) -> list[QuoteTarget]:
    """살아 있는 "보는 중" 마커 → 대상. 만료 마커는 지운다(디렉토리가 무한히 자라지 않게).

    두 겹의 방어(2026-08-05 교차검수 S2):
      · ``known_symbols`` 를 주면 **마스터에 없는 심볼은 폴하지 않는다** — 임의 문자열 마커로
        브로커에 무의미한 고빈도 콜을 유도하는 경로를 막는다(마커는 그대로 두고 대상에서만 뺀다).
      · 동시 고빈도 대상은 ``limit`` 건까지. 초과분은 **요청이 최신인 순**으로 남기고 나머지는
        사유와 함께 버린다(조용히 사라지지 않게 로그).
    """
    directory = quote_watch_dir(state_dir)
    if not directory.is_dir():
        return []
    moment = now or utc_now()
    dated: list[tuple[datetime, QuoteTarget]] = []
    for path in sorted(directory.glob("*.json")):
        try:
            raw = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS:
            raw = None
        if not isinstance(raw, dict):
            path.unlink(missing_ok=True)
            continue
        stamp = str(raw.get("requested_at_utc") or "")
        try:
            requested = datetime.fromisoformat(stamp)
        except ValueError:
            path.unlink(missing_ok=True)
            continue
        if requested.tzinfo is None:
            requested = requested.replace(tzinfo=UTC)
        ttl = float(raw.get("ttl_sec") or WATCH_TTL_SEC)
        if (moment - requested).total_seconds() > ttl:
            path.unlink(missing_ok=True)   # 화면을 닫으면 자동 복귀
            continue
        symbol = str(raw.get("symbol") or "").strip().upper()
        market = str(raw.get("market") or "KR").strip().upper()
        if not symbol:
            continue
        if known_symbols is not None and market == "KR" and symbol not in known_symbols:
            logger.info("quote watch %s skipped — 종목 마스터에 없는 심볼", symbol)
            continue
        dated.append((requested, QuoteTarget(symbol, market, "ACTIVE_VIEW")))
    dated.sort(key=lambda row: row[0], reverse=True)   # 최신 요청 우선
    if len(dated) > max(0, limit):
        dropped = [item.symbol for _stamp, item in dated[limit:]]
        logger.info("quote watch 상한 %d 초과 — 제외 %s", limit, ", ".join(dropped[:8]))
    return [item for _stamp, item in dated[:max(0, limit)]]


# ── 대상 수집 ────────────────────────────────────────────────────────────────


def collect_targets(
    *,
    holdings: Iterable[str] = (),
    targets: Iterable[str] = (),
    watchlist: Iterable[str] = (),
    us_holdings: Iterable[str] = (),
    us_targets: Iterable[str] = (),
    us_watchlist: Iterable[str] = (),
    active: Sequence[QuoteTarget] = (),
    limit: int = MAX_TARGETS,
) -> tuple[list[QuoteTarget], list[str]]:
    """(폴 대상, 제외 사유). 중복 제거 + 우선순위(보유 > 목표 > 관심) + 상한.

    상한 초과분은 조용히 사라지지 않는다 — 몇 건이 왜 빠졌는지 사유로 남겨 화면이 말할 수 있게 한다.
    "보는 중" 종목은 별도 고빈도 폴이라 여기 상한을 소비하지 않는다.
    """
    ordered: dict[tuple[str, str], QuoteTarget] = {}
    market_sources = (
        ("KR", "HOLDING", holdings),
        ("KR", "TARGET", targets),
        ("KR", "WATCHLIST", watchlist),
        ("US", "HOLDING", us_holdings),
        ("US", "TARGET", us_targets),
        ("US", "WATCHLIST", us_watchlist),
    )
    for market, source, symbols in market_sources:
        for raw in symbols:
            code = str(raw or "").strip().upper()
            if not code:
                continue
            item = QuoteTarget(code, market, source)
            current = ordered.get(item.key)
            if current is None or _PRIORITY[source] < _PRIORITY.get(current.source, 9):
                ordered[item.key] = item
    for watch in active:  # 활성 조회 종목은 기본 폴에서 제외(고빈도 경로가 따로 갱신)
        ordered.pop(watch.key, None)
    ranked = sorted(ordered.values(), key=lambda item: (_PRIORITY.get(item.source, 9), item.symbol))
    kept, dropped = ranked[:limit], ranked[limit:]
    reasons: list[str] = []
    if dropped:
        reasons.append(
            f"대상 {len(ranked)}건 중 상한 {limit}건만 폴했습니다 — 제외 {len(dropped)}건"
            f"(우선순위 보유>목표>관심): {', '.join(item.symbol for item in dropped[:8])}"
            + (" 외" if len(dropped) > 8 else "")
        )
    return kept, reasons


# ── 폴 1회 ───────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class QuotePollResult:
    fetched: int
    attempted: int
    active: int
    skipped_reasons: tuple[str, ...]
    kr_session: bool
    us_session: bool


def poll_once(
    *,
    state_dir: str | Path | None = None,
    kr_client: Any | None = None,
    us_fetch_fn: Callable[[str], Any] | None = None,
    holdings: Iterable[str] = (),
    targets: Iterable[str] = (),
    watchlist: Iterable[str] = (),
    us_holdings: Iterable[str] = (),
    us_targets: Iterable[str] = (),
    us_watchlist: Iterable[str] = (),
    include_base: bool = True,
    known_symbols: Container[str] | None = None,
    now: datetime | None = None,
    throttle_fn: Callable[[], None] | None = None,
) -> QuotePollResult:
    """대상 폴 1회 + ``quote_poll.json`` 갱신(부분 갱신 — 못 받은 종목은 이전 값 유지).

    ``include_base=False`` = 활성 조회 종목만 갱신하는 고빈도 틱. 값을 못 받은 종목의 옛 값을
    지우지 않는 이유: 화면이 "N분 전 시세"라고 말할 수 있어야 하고(신선도는 asof 로 판정), 빈칸은
    "값이 없다"는 잘못된 사실을 만든다.
    """
    moment = now or utc_now()
    now_iso = moment.isoformat()
    kr_open = is_kr_manage_session(moment)
    kr_phase = expected_kr_display_session(moment)
    kr_quote_active = kr_phase in {"REGULAR", "NXT"}
    us_open = is_us_regular_session(moment)
    us_expected_session = expected_us_display_session(moment)
    us_quote_active = us_expected_session in {"DAY", "PRE", "REGULAR", "AFTER"}
    active = load_active_watches(state_dir, now=moment, known_symbols=known_symbols)

    # ``Iterable`` 계약에는 generator도 포함된다. 세션별 필터 판정에서 한 번 소비한 뒤 실제 폴 대상이
    # 사라지지 않도록 1회 물질화한다.
    holdings = tuple(holdings)
    targets = tuple(targets)
    watchlist = tuple(watchlist)
    us_holdings = tuple(us_holdings)
    us_targets = tuple(us_targets)
    us_watchlist = tuple(us_watchlist)

    selected: list[QuoteTarget] = list(active)
    reasons: list[str] = []
    kr_base_requested = any((holdings, targets, watchlist))
    us_base_requested = any((us_holdings, us_targets, us_watchlist))
    if include_base and (kr_quote_active or us_quote_active):
        base_targets, base_reasons = collect_targets(
            holdings=holdings if kr_quote_active else (),
            targets=targets if kr_quote_active else (),
            watchlist=watchlist if kr_quote_active else (),
            us_holdings=us_holdings if us_quote_active else (),
            us_targets=us_targets if us_quote_active else (),
            us_watchlist=us_watchlist if us_quote_active else (),
            active=active,
        )
        selected.extend(base_targets)
        reasons.extend(base_reasons)
    if include_base and kr_base_requested and not kr_quote_active:
        reasons.append("KR 장외(지원 세션 밖)라 KR 기본 폴을 돌리지 않았습니다.")
    if include_base and us_base_requested and not us_quote_active:
        reasons.append(
            f"US 지원 세션 밖({us_expected_session})이라 US 기본 폴을 돌리지 않았습니다."
        )
    if include_base and not selected and not reasons:
        reasons.append("지원 세션의 기본 폴 대상이 없습니다(활성 조회 종목만 갱신).")

    existing = read_quotes(state_dir)
    quotes: dict[str, dict[str, Any]] = dict(existing.get("quotes") or {})
    failures: dict[str, dict[str, Any]] = dict(existing.get("failures") or {})
    bulk_kr_items = [
        item for item in selected
        if item.market == "KR" and item.source != "ACTIVE_VIEW"
    ]
    bulk_outcomes: dict[str, QuoteFetchOutcome] = {}
    kr_bulk_batches = 0
    if kr_client is not None and len(bulk_kr_items) >= _KR_BULK_MIN_SYMBOLS:
        market_div = "NX" if kr_phase == "NXT" else _KR_BULK_KRX_MARKET_DIV
        for offset in range(0, len(bulk_kr_items), _KR_BULK_MAX_SYMBOLS):
            batch = bulk_kr_items[offset:offset + _KR_BULK_MAX_SYMBOLS]
            if throttle_fn is not None:
                throttle_fn()
            bulk_outcomes.update(fetch_kr_quotes_bulk(
                kr_client,
                [item.symbol for item in batch],
                session=kr_phase,
                now_iso=now_iso,
                market_div=market_div,
            ))
            kr_bulk_batches += 1
    bulk_kr_keys = {item.key for item in bulk_kr_items} if bulk_outcomes else set()
    fetched = 0
    for item in selected:
        session = (
            us_expected_session
            if item.market == "US"
            else kr_phase
        )
        if throttle_fn is not None and item.key not in bulk_kr_keys:
            throttle_fn()
        failure: QuoteFailure | None = None
        prior_row = quotes.get(f"{item.market}_{item.symbol}")
        regular_seed: dict[str, Any] | None = None
        if item.market == "KR":
            if item.key in bulk_kr_keys:
                outcome = bulk_outcomes[item.symbol]
                quote, failure = outcome.quote, outcome.failure
            elif kr_client is None:
                quote = None
                failure = QuoteFailure(
                    item.symbol, "KR", "PROVIDER_DISABLED",
                    "국내 시세 provider가 기동되지 않았습니다.",
                    session, now_iso, "kis_inquire_price_unified_krx_nxt",
                )
            else:
                local = moment.astimezone(_KR_TZ)
                post_regular_nxt = (
                    session == "NXT"
                    and local.time().replace(tzinfo=None) >= _KR_REGULAR_MANAGE_CLOSE
                )
                if post_regular_nxt and not _has_kr_session_receipt(
                    prior_row, "REGULAR", local.date(),
                ):
                    regular = fetch_kr_quote(
                        kr_client, item.symbol, session="REGULAR", now_iso=now_iso,
                        market_div="J",
                    )
                    if regular is not None:
                        regular_seed = _merge_kr_session_history(
                            regular.to_dict(), prior_row, moment=moment,
                        )
                    if throttle_fn is not None:
                        throttle_fn()
                if session == "CLOSED":
                    # 마감 국면 활성 조회 = KRX 종가(J) + 같은 저녁의 NXT 종가(NX) 조합 —
                    # UN 통합보드 현재가(=NXT 체결)를 정규장 종가로 오기록하지 않는다.
                    quote = fetch_kr_closed_quote(
                        kr_client, item.symbol, now_iso=now_iso, moment=moment,
                        throttle_fn=throttle_fn,
                        prior=prior_row,
                    )
                else:
                    quote = fetch_kr_quote(
                        kr_client, item.symbol, session=session, now_iso=now_iso,
                        market_div=("NX" if session == "NXT" else _KR_MARKET_DIV),
                    )
                if quote is None:
                    failure = QuoteFailure(
                        item.symbol, "KR", "NO_USABLE_QUOTE",
                        "KIS 통합시세에서 검증 가능한 가격을 받지 못했습니다.",
                        session, now_iso, "kis_inquire_price_unified_krx_nxt",
                    )
        else:
            outcome = fetch_us_quote_outcome(
                us_fetch_fn, item.symbol, session=session, now_iso=now_iso,
                prior=quotes.get(f"{item.market}_{item.symbol}"),
            )
            quote, failure = outcome.quote, outcome.failure
        key = f"{item.market}_{item.symbol}"
        if failure is not None:
            failures[key] = failure.to_dict()
        else:
            failures.pop(key, None)
        if (
            quote is None
            and regular_seed is None
            and item.market == "KR"
            and session == "NXT"
            and _has_kr_session_receipt(
                prior_row, "REGULAR", moment.astimezone(_KR_TZ).date(),
            )
        ):
            # NXT 멀티시세는 거래대상이 아닌 종목을 응답에서 생략한다. 이때 당일 정규장 영수증이
            # 있는데도 옛 ``LIVE/REGULAR`` 행을 그대로 두면 화면은 이를 "N분 전 시세"라고
            # 오해한다. 값은 보존하되 타입을 NXT 미체결 참조값으로 명시한다.
            regular_seed = dict(prior_row)
        if quote is None and regular_seed is not None and session == "NXT":
            # NXT-unlisted/illiquid symbols still have a valid completed KRX close.  Surface it as
            # an explicit reference (never LIVE) with the NXT failure receipt beside it.
            regular_prices = regular_seed.get("session_prices", {})
            regular_receipts = regular_seed.get("session_observed_at", {})
            regular_price = (
                regular_prices.get("REGULAR", regular_seed.get("price"))
                if isinstance(regular_prices, dict) else regular_seed.get("price")
            )
            regular_observed_at = (
                regular_receipts.get("REGULAR", regular_seed.get("asof_utc"))
                if isinstance(regular_receipts, dict) else regular_seed.get("asof_utc")
            )
            reference = {
                **regular_seed,
                "price": regular_price,
                "asof_utc": regular_observed_at,
                "session": "NXT_REFERENCE",
                "status": "REFERENCE",
                "expected_session": "NXT",
                "regular_close": regular_price,
                "session_change_pct": None,
                "source": "kis_inquire_price_krx_regular",
                "poll_source": item.source,
            }
            quotes[key] = reference
            fetched += 1
            continue
        if quote is None:
            continue
        row = quote.to_dict()
        if item.market == "KR":
            row = _merge_kr_session_history(
                row, regular_seed or prior_row, moment=moment,
            )
        row["poll_source"] = item.source
        quotes[key] = row
        fetched += 1

    write_json(quote_poll_path(state_dir), {
        "schema_version": QUOTE_POLL_SCHEMA_VERSION,
        "generated_at_utc": now_iso,
        "producer": "stock_analysis_worker.quote_poll",
        "session": {
            "kr_open": kr_open,
            "kr_phase": kr_phase,
            "kr_quote_active": kr_quote_active,
            "us_open": us_open,
            "us_phase": us_expected_session,
            "us_quote_active": us_quote_active,
        },
        "poll": {
            "attempted": len(selected), "fetched": fetched, "active_view": len(active),
            "base_interval_sec": BASE_INTERVAL_SEC, "active_interval_sec": ACTIVE_INTERVAL_SEC,
            "kr_bulk_batches": kr_bulk_batches,
            "kr_bulk_batch_size": _KR_BULK_MAX_SYMBOLS,
            "stale_multiplier": STALE_MULTIPLIER,
            "skipped_reasons": reasons,
        },
        "quotes": quotes,
        "failures": failures,
    })
    return QuotePollResult(
        fetched=fetched, attempted=len(selected), active=len(active),
        skipped_reasons=tuple(reasons), kr_session=kr_quote_active, us_session=us_quote_active,
    )


def read_quotes(state_dir: str | Path | None = None) -> dict[str, Any]:
    """``quote_poll.json`` 판독(부재·손상 = 빈 문서 + 사유). 표면과 폴이 같은 판독기를 쓴다."""
    try:
        raw = read_json_or_none(quote_poll_path(state_dir))
    except JSON_STATE_READ_ERRORS as exc:
        return {"quotes": {}, "blank_reason": f"시세 파일 판독 불가({type(exc).__name__})"}
    if not isinstance(raw, dict) or raw.get("schema_version") != QUOTE_POLL_SCHEMA_VERSION:
        return {
            "quotes": {},
            "blank_reason": (
                "시세 폴 산출이 아직 없습니다 — 분석 워커가 뜨면 관심종목·보유·목표부터 채워집니다."
                if raw is None else "시세 파일 스키마가 맞지 않습니다(구 버전)."
            ),
        }
    return raw


def quotes_snapshot(
    state_dir: str | Path | None = None, *, now: datetime | None = None,
) -> dict[str, Any]:
    """화면용 투영 — 각 행에 나이(초)와 STALE 여부를 붙인다(신선도 판정 SSOT).

    판정 기준은 그 값이 **어느 폴에서 왔는지**를 따른다: 활성 조회 값은 7초 주기라 21초면 낡았고,
    기본 폴 값은 15초 주기라 45초까지는 정상이다.
    """
    document = read_quotes(state_dir)
    moment = now or utc_now()
    rows: dict[str, Any] = {}
    for key, row in (document.get("quotes") or {}).items():
        if not isinstance(row, dict):
            continue
        market = str(row.get("market") or "").upper()
        expected_now = (
            expected_kr_display_session(moment)
            if market == "KR" else expected_us_display_session(moment)
        )
        if market == "KR":
            row = _project_verified_kr_nxt_close(
                dict(row), moment=moment, expected_session=expected_now,
            )
        asof = str(row.get("asof_utc") or "")
        age: float | None = None
        try:
            stamp = datetime.fromisoformat(asof)
            if stamp.tzinfo is None:
                stamp = stamp.replace(tzinfo=UTC)
            age = (moment - stamp).total_seconds()
        except ValueError:
            age = None
        interval = (
            ACTIVE_INTERVAL_SEC if row.get("poll_source") == "ACTIVE_VIEW" else BASE_INTERVAL_SEC
        )
        session = str(row.get("session") or "").upper()
        status = str(row.get("status") or "UNKNOWN").upper()
        closed_session = session in {
            "CLOSED", "CLOSED_REFERENCE", "OFF_HOURS", "NXT_CLOSE",
        }
        if age is None:
            stale = True
        elif expected_now == "CLOSED" and closed_session and status in {
            "CLOSE", "REFERENCE", "LIVE",
        }:
            # A close is not a live tick, but it is the correct latest decision reference through
            # nights/weekends.  It expires after four days rather than every 21/180 seconds.
            stale = age > 4 * 24 * 60 * 60
        elif status != "LIVE":
            stale = True
        else:
            stale = age > interval * STALE_MULTIPLIER or session != expected_now
        rows[key] = {
            **row,
            "age_sec": None if age is None else round(age, 1),
            "stale": stale,
            "display_expected_session": expected_now,
            **_validity(row),
        }
    # 구 워커는 새 세션의 첫 체결 전 최신 행이 직전 세션이면 SESSION_MISMATCH 로 기록했다.
    # 현재 세션과 행의 expected_session 이 같은 경우에만 읽기 투영에서 정상 무체결로 교정한다.
    # 디스크 영수증은 보존하며, 새 워커의 다음 폴이 같은 계약으로 자연스럽게 덮어쓴다.
    failures: dict[str, Any] = {}
    for key, failure in (document.get("failures") or {}).items():
        if not isinstance(failure, dict):
            continue
        projected = dict(failure)
        row = rows.get(key)
        if (
            isinstance(row, dict)
            and str(row.get("market") or "").upper() == "US"
            and str(row.get("session") or "").upper() == "CLOSED_REFERENCE"
            and str(row.get("expected_session") or "").upper()
            == str(row.get("display_expected_session") or "").upper()
            and str(projected.get("code") or "").upper() == "SESSION_MISMATCH"
        ):
            expected = str(row.get("expected_session") or "").upper()
            detail = str(projected.get("detail") or "")
            observed = None
            marker = "provider returned "
            if marker in detail:
                candidate = detail.rsplit(marker, 1)[-1].strip().upper()
                if candidate and candidate != "NO TRADE":
                    observed = candidate
            projected["code"] = "NO_TRADE_THIS_SESSION"
            projected["detail"] = us_no_current_session_trade_reason(expected, observed)
        failures[key] = projected
    return {
        "quotes": rows,
        "failures": failures,
        "session": document.get("session") or {},
        "poll": document.get("poll") or {},
        "generated_at_utc": document.get("generated_at_utc"),
        "blank_reason": document.get("blank_reason"),
    }


def quote_marks_snapshot(
    state_dir: str | Path | None = None, *, now: datetime | None = None,
) -> dict[str, dict[str, Any]]:
    """유효한 KR 폴 시세를 surface ``marks`` 형상으로 투영한다.

    US 시세는 통화·세션 의미가 다른 별도 workspace 소비 경로를 유지한다. 이상치 판정을 통과하지
    못한 값도 현재가 보강에 쓰지 않는다. 이 함수는 quote 파일을 읽기만 하며 ``marks.json`` 을
    덮어쓰지 않으므로 observe runtime writer와 소유권이 충돌하지 않는다.
    """
    rows = quotes_snapshot(state_dir, now=now).get("quotes") or {}
    out: dict[str, dict[str, Any]] = {}
    for row in rows.values():
        if not isinstance(row, dict) or row.get("market") != "KR" or row.get("valid") is not True:
            continue
        symbol = str(row.get("symbol") or "").strip()
        price = row.get("price")
        if not symbol or not isinstance(price, (int, float)) or isinstance(price, bool):
            continue
        age_sec = row.get("age_sec")
        out[symbol] = {
            "price": float(price),
            "asof": row.get("asof_utc") if isinstance(row.get("asof_utc"), str) else None,
            "age_minutes": (
                round(float(age_sec) / 60.0, 3)
                if isinstance(age_sec, (int, float)) and not isinstance(age_sec, bool)
                else None
            ),
            "stale": bool(row.get("stale")),
            "source": "quote_poll",
        }
    return out


def _validity(row: dict[str, Any]) -> dict[str, Any]:
    """시세 1행의 대역 검증 → ``{valid, invalid_reason}``. **값은 고치지 않는다**(라벨만).

    쓰이는 곳이 둘이라 판독 투영이 소유한다: 화면이 이상치를 빨간 값으로 그대로 보여주지 않게,
    그리고 편입 프리필이 이상치를 목표가 후보 계산의 기준으로 쓰지 않게.
    """
    price = row.get("price")
    change_pct = row.get("change_pct")
    if not isinstance(price, (int, float)) or isinstance(price, bool):
        return {"valid": False, "invalid_reason": "현재가가 숫자가 아닙니다"}
    market = str(row.get("market") or "KR").upper()
    if float(price) <= 0 or (market != "US" and not (MIN_PRICE <= float(price) <= MAX_PRICE)):
        return {"valid": False,
                "invalid_reason": f"현재가 {price:g} 가 정상 대역을 벗어났습니다"}
    if (isinstance(change_pct, (int, float)) and not isinstance(change_pct, bool)
            and abs(float(change_pct)) > MAX_ABS_CHANGE_PCT):
        if market == "US":
            return {
                "valid": True,
                "invalid_reason": None,
                "warning_reason": (
                    f"전일 대비 {change_pct:+.2f}% — 미장 급등락·기업행사 가능성을 "
                    "공시와 기준가로 재확인해야 합니다"
                ),
            }
        return {"valid": False,
                "invalid_reason": (
                    f"전일 대비 {change_pct:+.2f}% 가 KRX 일일 변동 한도(±30%)를 크게 벗어났습니다 "
                    "— 기준가·파싱 오류 의심이라 후보에서 제외합니다"
                )}
    return {"valid": True, "invalid_reason": None, "warning_reason": None}


def next_due(last_run: float | None, interval_sec: float, *, monotonic: float) -> bool:
    """폴 주기 도래 여부(워커 틱이 매번 부르는 값싼 시계 검사)."""
    return last_run is None or (monotonic - last_run) >= interval_sec


def stale_after_sec(poll_source: str | None) -> float:
    """그 값의 STALE 임계(초) — 화면·테스트가 같은 상수를 본다."""
    interval = ACTIVE_INTERVAL_SEC if poll_source == "ACTIVE_VIEW" else BASE_INTERVAL_SEC
    return interval * STALE_MULTIPLIER


__all__ = [
    "ACTIVE_INTERVAL_SEC",
    "BASE_INTERVAL_SEC",
    "MAX_ABS_CHANGE_PCT",
    "MAX_ACTIVE_WATCHES",
    "MAX_TARGETS",
    "OFF_HOURS_ACTIVE_INTERVAL_SEC",
    "QUOTE_POLL_SCHEMA_VERSION",
    "STALE_MULTIPLIER",
    "WATCH_TTL_SEC",
    "Quote",
    "QuoteFailure",
    "QuoteFetchOutcome",
    "QuotePollResult",
    "QuoteTarget",
    "collect_targets",
    "expected_us_display_session",
    "fetch_kr_quote",
    "fetch_kr_quotes_bulk",
    "fetch_us_quote_outcome",
    "fetch_us_quote_row",
    "is_us_regular_session",
    "load_active_watches",
    "next_due",
    "parse_kr_quote",
    "poll_once",
    "quote_marks_snapshot",
    "quotes_snapshot",
    "read_quotes",
    "stale_after_sec",
    "write_watch_marker",
]
