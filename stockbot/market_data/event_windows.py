"""이벤트 창(event window) 커널 — 결정 시각이 "알려진 일정 이벤트의 창 안"인지 판정. 순수·무IO.

**무엇을 하나**: 결정 시각(UTC) + 시장(KR/US) + 이미 수집된 거시 발표 원장 행을 받아 그 시각에
**활성인 이벤트 창 목록**을 낸다. 창은 두 출처로 나뉜다.

* **원장 유래**(``source="LEDGER:<event_id>"``) — 미 공식 발표(BLS/BEA: FOMC·CPI·CORE_CPI·NFP·PPI·
  PCE·GDP)와 KR 발표(mods.go.kr: CPI·EMPLOYMENT·INDUSTRIAL_ACTIVITY).  행 어휘의 SSOT 는 수집기
  (``us_trade.observe.providers.official_macro_releases`` · ``trade.observe.providers.
  kr_macro_calendar``)이고 이 커널은 ``kind``/``country``/``scheduled_at_utc`` 만 읽는다.
* **규칙 유래**(``source="RULE:<kind>"``) — 원장이 없는 KR 고유 일정: 옵션 만기(매월 둘째 목요일)·
  선물옵션 동시만기(3·6·9·12월)·MSCI 분기 리뷰 발효일(MSCI 공표 날짜 표)·분기 실적시즌
  (법정 제출기한 앞 2주).  휴장 판정은 저장소 KR 캘린더 SSOT(``trade.shared.kr_calendar.
  kr_is_open_day``)를 **주입**받는다 — 이 커널은 달력을 소유하지 않는다.

**⛔ 게이트가 아니다(현 국면)**: 산출은 관측 태그(가중 0)와 진입 1건 단위의 ``would_block`` 기록용
이다.  "이벤트 창 안 진입의 net R 이 창 밖보다 나쁜가"를 **실측한 뒤에** 차단 게이트 승격을 판정한다
(원칙 G measure-then-weight).  이미 가동 중인 유일한 이벤트-기반 거래 동작 변경은 US shadow 러너의
``read_us_event_soon`` 보류(W11-A)이며 이 커널은 **그것을 대체하지도 호출하지도 않는다**.

**측정 단위 = DAY_LEVEL**: 창의 활성 여부는 그 시각 시장 전체에 대해 하나다 — 후보별
``engine_votes`` 태그로 만들면 within-day 대조가 없어 day-stratified 측정이 무효가 된다
(``trade.learn.measurement.reject_tracker.signal_unit_registry`` 서두 규율).  그래서 태그 어휘는
같은 등록부의 **DAY_LEVEL 구획**에 등록하고(PER_STOCK 측정 family 에서 구조적으로 제외), 진입
1건 단위 기록은 ``trade.infra.runtime.event_window_stamp`` 이 담당한다.

창 폭의 근거(원칙 E — 새 수치는 근거를 각인한다)
------------------------------------------------
아래 :data:`WINDOW_SPECS` 의 분(minute) 값은 **UNMEASURED_PRIOR** 다.  기전(발표 전 포지션 정리 →
발표 직후 가격 발견 → 회견/후속 문답)은 문헌이 일관되게 보고하지만(예: 예정된 거시 발표 직후의
급격한 가격 발견 — Andersen·Bollerslev·Diebold·Vega 2003 AER; 예정 FOMC 발표 전 초과수익 —
Lucca·Moench 2015 JF), **이 저장소의 KR/US 원장으로 폭을 측정한 적은 0 건**이다.  그래서 값은
env 노브가 아니라 이 표의 상수이며(운영자가 조용히 돌리는 다이얼이 아니다), 교정은 측정 결과로
이 표를 고치는 방식으로만 한다.

* FOMC = 결정 14:00 ET + 의장 회견(통상 14:30~15:00 ET) 이라 사후 폭이 다른 지표보다 길다.
* 나머지 미 지표 = 08:30 ET 발표(장전) · KR 지표 = 08:00 KST 발표(장전) → 좌우 60 분.
* KR 세션 규칙 창(만기·MSCI·실적시즌)은 분 단위가 아니라 **세션 구간**이다.

경계 계약: 창은 **양끝 포함**(``starts_at <= now <= ends_at``).  경계에서의 애매함을 남기지 않기
위해 명시하며 테스트가 고정한다.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, time, timedelta

from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE, KST

MARKET_KR = "KR"
MARKET_US = "US"

#: 창 종류.  PRE/POST = 예정 시각 기준 앞뒤 구간(원장 유래) · SESSION = 거래 세션 구간(규칙 유래
#: KR 일정 + 미 발표를 밤사이 소화하는 국장 개장 구간).
WINDOW_PRE = "PRE"
WINDOW_POST = "POST"
WINDOW_SESSION = "SESSION"

# ── 원장 kind → 이 커널의 정규 event_kind ────────────────────────────────────────────────
# 원장은 국가별로 같은 ``kind`` 문자열을 쓴다(US "CPI" 와 KR "CPI").  국가 접두를 붙여 두 사실을
# 갈라 놓는다 — 태그가 겹치면 측정에서 미 CPI 와 한 CPI 가 한 처치군으로 섞인다.
LEDGER_KINDS_US: tuple[str, ...] = ("FOMC", "CPI", "CORE_CPI", "NFP", "PPI", "PCE", "GDP")
LEDGER_KINDS_KR: tuple[str, ...] = ("CPI", "EMPLOYMENT", "INDUSTRIAL_ACTIVITY")

# 규칙 유래 KR 일정(원장 없음 — 날짜 규칙 + 휴장 캘린더로 계산).
KIND_KR_OPTION_EXPIRY = "KR_OPTION_EXPIRY"
KIND_KR_QUAD_WITCHING = "KR_QUAD_WITCHING"
KIND_KR_MSCI_REBALANCE = "KR_MSCI_REBALANCE"
KIND_KR_EARNINGS_SEASON = "KR_EARNINGS_SEASON"

EVENT_KINDS: tuple[str, ...] = (
    *(f"US_{kind}" for kind in LEDGER_KINDS_US),
    *(f"KR_{kind}" for kind in LEDGER_KINDS_KR),
    KIND_KR_OPTION_EXPIRY,
    KIND_KR_QUAD_WITCHING,
    KIND_KR_MSCI_REBALANCE,
    KIND_KR_EARNINGS_SEASON,
)

TAG_PREFIX = "EVENT_WINDOW_"


def event_window_tag(event_kind: str) -> str:
    """이벤트 종류 → 관측 태그 문자열(``EVENT_WINDOW_<KIND>``)."""
    return f"{TAG_PREFIX}{event_kind}"


#: 등록부(DAY_LEVEL 구획)가 import 로 집어 가는 태그 어휘.  리터럴 재작성 0(원칙 A).
EVENT_WINDOW_TAGS: tuple[str, ...] = tuple(event_window_tag(kind) for kind in EVENT_KINDS)


@dataclass(frozen=True)
class WindowSpec:
    """원장 유래 창의 좌우 폭(분). 전부 UNMEASURED_PRIOR — 위 모듈 도크스트링의 근거 절 참조."""

    pre_minutes: int
    post_minutes: int


#: 지표별 창 폭.  키 = 정규 event_kind.  목록에 없는 kind 는 창을 만들지 않는다(지어내지 않는다).
WINDOW_SPECS: dict[str, WindowSpec] = {
    # 결정(14:00 ET) + 의장 회견(~15:00 ET): 사후가 길다.
    "US_FOMC": WindowSpec(pre_minutes=180, post_minutes=120),
    "US_CPI": WindowSpec(pre_minutes=60, post_minutes=60),
    "US_CORE_CPI": WindowSpec(pre_minutes=60, post_minutes=60),
    "US_NFP": WindowSpec(pre_minutes=60, post_minutes=60),
    "US_PPI": WindowSpec(pre_minutes=60, post_minutes=60),
    "US_PCE": WindowSpec(pre_minutes=60, post_minutes=60),
    "US_GDP": WindowSpec(pre_minutes=60, post_minutes=60),
    "KR_CPI": WindowSpec(pre_minutes=60, post_minutes=60),
    "KR_EMPLOYMENT": WindowSpec(pre_minutes=60, post_minutes=60),
    "KR_INDUSTRIAL_ACTIVITY": WindowSpec(pre_minutes=60, post_minutes=60),
}

#: KR 만기일·MSCI 발효일의 세션 꼬리 창 시작(KST).  종료 = 마감 동시호가 완료(15:30·
#: :data:`stockbot.markets.kr.calendar.market_session.KR_SESSION_COMPLETE`) — 프로그램 매물·리밸런싱 체결이
#: 종가 단일가에 몰리는 구간이 이 축의 대상이다.  14:50 = 접속매매 종료(15:20) 30 분 전
#: (UNMEASURED_PRIOR).
KR_SESSION_TAIL_START = time(14, 50)

#: 국장이 밤사이 미 발표를 소화하는 개장 구간(KST 09:00~10:00).  미 지표는 KR 정규장 밖에서
#: 나오므로 PRE/POST 창만으로는 국장 진입이 **구조적으로 한 번도 안 걸린다** — 실제 전달 경로는
#: 다음 국장 개장이다.  폭 = UNMEASURED_PRIOR.
KR_OVERNIGHT_CARRY_END = time(10, 0)

#: 분기·반기보고서 법정 제출기한(일) / 사업보고서(4Q) 법정 제출기한(일).  같은 법정 수치를
#: ``stockbot.markets.kr.sources.kr_earnings_calendar`` 가 **종목별 마감일** 용도로 들고 있었는데,
#: 그 provider 가 이 상수를 import 해 쓰도록 바꿔 소유를 한 곳으로 모았다(원칙 3).
STATUTORY_QUARTER_DAYS = 45
STATUTORY_ANNUAL_DAYS = 90
#: 실적시즌 창 = 법정기한 직전 N 일(공시가 마감에 몰리는 구간). UNMEASURED_PRIOR.
EARNINGS_SEASON_LEAD_DAYS = 14


@dataclass(frozen=True)
class EventWindow:
    """활성 창 1건. 시각은 전부 tz-aware UTC."""

    event_kind: str
    window_kind: str
    starts_at: datetime
    ends_at: datetime
    source: str

    @property
    def tag(self) -> str:
        return event_window_tag(self.event_kind)

    def to_dict(self) -> dict[str, str]:
        return {
            "event_kind": self.event_kind,
            "window_kind": self.window_kind,
            "starts_at_utc": self.starts_at.isoformat(),
            "ends_at_utc": self.ends_at.isoformat(),
            "source": self.source,
        }


@dataclass(frozen=True)
class EventWindowScan:
    """한 결정 시각의 판정 결과.

    ``unresolved`` = **못 만든 창의 사유**다(휴장 캘린더 미상·원장 행 파손 등).  창 0 건과 "판정
    불가"를 같은 빈 목록으로 접으면 이벤트 근처 진입이 조용히 창 밖으로 기록된다(원칙 D).
    """

    windows: tuple[EventWindow, ...] = ()
    unresolved: tuple[str, ...] = ()

    @property
    def event_kinds(self) -> tuple[str, ...]:
        """활성 창의 이벤트 종류(중복 제거·정렬)."""
        return tuple(sorted({window.event_kind for window in self.windows}))

    @property
    def tags(self) -> tuple[str, ...]:
        return tuple(event_window_tag(kind) for kind in self.event_kinds)


def _as_utc(value: datetime) -> datetime:
    return value.astimezone(UTC) if value.tzinfo is not None else value.replace(tzinfo=UTC)


def _parse_instant(raw: object) -> datetime | None:
    """ISO 8601 문자열 → tz-aware UTC. 파싱 불가/naive 는 ``None``(추정 금지)."""
    if isinstance(raw, datetime):
        return _as_utc(raw)
    if not isinstance(raw, str) or not raw.strip():
        return None
    text = raw.strip().replace("Z", "+00:00")
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError:
        return None
    if parsed.tzinfo is None:
        # 원장 계약상 ``scheduled_at_utc`` 는 오프셋을 갖는다. 오프셋 없는 문자열을 UTC 로
        # 가정하면 시간대만큼 틀린 창이 생기므로 사실로 받지 않는다.
        return None
    return parsed.astimezone(UTC)


def _kst_date(instant: datetime) -> date:
    return _as_utc(instant).astimezone(KST).date()


def _kst_window(day: date, start: time, end: time) -> tuple[datetime, datetime]:
    starts = datetime.combine(day, start, tzinfo=KST).astimezone(UTC)
    ends = datetime.combine(day, end, tzinfo=KST).astimezone(UTC)
    return starts, ends


def _nth_weekday(year: int, month: int, weekday: int, nth: int) -> date:
    """그 달의 n 번째 ``weekday``(월=0). ``trade.shared.us_calendar`` 의 NYSE 판을 KR 파생상품
    만기 규칙에 맞춰 같은 산식으로 계산한다(달력 데이터가 아니라 3 줄 산술이라 공유 대상이 아님)."""
    first = date(year, month, 1)
    offset = (weekday - first.weekday()) % 7
    return first + timedelta(days=offset + 7 * (nth - 1))


def _previous_open_day(
    day: date, is_open_day: Callable[[str], bool | None], *, max_back: int = 10
) -> tuple[date | None, str | None]:
    """``day`` 부터 거슬러 첫 개장일. 캘린더가 미상(None)이면 ``(None, 사유)``.

    KRX 만기 규칙 = "만기일이 휴장일이면 직전 거래일".  미상을 개장일로 접으면 만기 창이 하루
    어긋난 채 조용히 발화하므로 여기서 판정을 포기하고 사유를 올린다(원칙 D).
    """
    cursor = day
    for _ in range(max_back):
        verdict = is_open_day(cursor.strftime("%Y%m%d"))
        if verdict is None:
            return None, f"KR_CALENDAR_UNKNOWN: {cursor.isoformat()} 개장 여부가 KR 거래일 달력에 없음"
        if verdict:
            return cursor, None
        cursor -= timedelta(days=1)
    return None, f"KR_CALENDAR_NO_OPEN_DAY: {day.isoformat()} 이전 {max_back}일 내 개장일 없음"


#: MSCI 분기 리뷰 발효일 = **MSCI 가 공표한 날짜**("as of the close of").  1차 출처 = MSCI 보도자료
#: "MSCI Announces the Next Eight Index Review Dates"(2026-08-12, ir_dates.pdf) + 2026-08 리뷰 보도자료
#: ("implemented as of the close of August 31, 2026").  규칙("2·5·8·11월 마지막 영업일")은 실물과
#: 어긋난다 — 2025-08 리뷰는 8/26 발효, 2026-11 리뷰는 12/01 발효.  그래서 규칙 fallback 을 두지 않고
#: 표 밖 날짜는 unresolved 로 낸다(틀린 창을 조용히 여는 것보다 "모른다"가 낫다).  다음 8회 공표가
#: 나오면 이 표를 갱신한다(각 리뷰 보도자료가 다음 8회를 다시 싣는다).
MSCI_ANNOUNCED_EFFECTIVE_DATES: tuple[date, ...] = (
    date(2026, 8, 31),   # August 2026 review
    date(2026, 12, 1),   # November 2026 review
    date(2027, 3, 1),    # February 2027 review
    date(2027, 5, 28),   # May 2027 review
    date(2027, 9, 1),    # August 2027 review
    date(2027, 12, 1),   # November 2027 review
    date(2028, 3, 1),    # February 2028 review
    date(2028, 6, 1),    # May 2028 review
    date(2028, 9, 1),    # August 2028 review
)
MSCI_DATES_SOURCE = "MSCI press release 2026-08-12 (ir_dates.pdf) + Aug-2026 review release"


def _next_open_day(
    day: date, is_open_day: Callable[[str], bool | None], *, max_forward: int = 10
) -> tuple[date | None, str | None]:
    """``day`` 부터 앞으로 첫 개장일.  MSCI 공지 정책 = 발효일에 해당 시장이 휴장이면 다음 거래일에
    직전 종가로 반영되므로, 그 리밸런스 체결 세션은 **다음 개장일**이다(직전 거래일이 아니다)."""
    cursor = day
    for _ in range(max_forward):
        verdict = is_open_day(cursor.strftime("%Y%m%d"))
        if verdict is None:
            return None, f"KR_CALENDAR_UNKNOWN: {cursor.isoformat()} 개장 여부가 KR 거래일 달력에 없음"
        if verdict:
            return cursor, None
        cursor += timedelta(days=1)
    return None, f"KR_CALENDAR_NO_OPEN_DAY: {day.isoformat()} 이후 {max_forward}일 내 개장일 없음"


def msci_rebalance_session(
    today: date, is_open_day: Callable[[str], bool | None]
) -> tuple[bool, str | None]:
    """``today`` 가 MSCI 리밸런스 체결 세션인지.  공표 지평 밖이면 ``(False, 사유)``."""
    if today > MSCI_ANNOUNCED_EFFECTIVE_DATES[-1]:
        return False, (
            f"MSCI_DATES_BEYOND_ANNOUNCED_HORIZON: {today.isoformat()} > "
            f"{MSCI_ANNOUNCED_EFFECTIVE_DATES[-1].isoformat()} — 다음 8회 공표로 표 갱신 필요"
        )
    for effective in MSCI_ANNOUNCED_EFFECTIVE_DATES:
        if effective > today:
            break
        session, reason = _next_open_day(effective, is_open_day)
        if reason is not None:
            return False, reason
        if session == today:
            return True, None
    return False, None


def quarter_end_on_or_before(day: date) -> date:
    """``day`` 이전(포함) 가장 최근 분기말. 실적시즌 창과 실적 캘린더 provider 의 공통 기준일."""
    for month, last in ((12, 31), (9, 30), (6, 30), (3, 31)):
        candidate = date(day.year, month, last)
        if candidate <= day:
            return candidate
    return date(day.year - 1, 12, 31)


def statutory_filing_days(quarter_end: date) -> int:
    """그 분기말 보고서의 법정 제출기한(일). 4Q(사업보고서) 90일 · 나머지 45일.

    ``trade.observe.providers.kr_earnings_calendar`` 의 종목별 마감일 계산과 **같은 함수**를 쓴다
    (법정 수치 사본 금지 — 소유는 이 커널).
    """
    return STATUTORY_ANNUAL_DAYS if quarter_end.month == 12 else STATUTORY_QUARTER_DAYS


def _ledger_windows(
    now: datetime, market: str, rows: Sequence[Mapping[str, object]]
) -> tuple[list[EventWindow], list[str]]:
    """원장 행 → 활성 PRE/POST 창 + 국장 개장 이월(SESSION) 창."""
    windows: list[EventWindow] = []
    unresolved: list[str] = []
    unparsed = 0
    for row in rows:
        if not isinstance(row, Mapping):
            unparsed += 1
            continue
        kind = str(row.get("kind") or "").strip()
        # country 없는 구 행 = US(수집기 계보상 US 전용이던 시절의 행 — surface_export 의 같은
        # 폴백과 동일 규약).
        country = str(row.get("country") or "US").strip().upper()
        if not kind or country not in (MARKET_KR, MARKET_US):
            continue
        event_kind = f"{country}_{kind}"
        spec = WINDOW_SPECS.get(event_kind)
        if spec is None:
            continue  # 추적 어휘 밖 발표 — 창을 지어내지 않는다
        scheduled = _parse_instant(row.get("scheduled_at_utc"))
        if scheduled is None:
            unparsed += 1
            continue
        # 시장별 적용: 국장은 미 발표도 본다(밤사이 소화 = 아래 이월 창), 미장은 KR 발표를 보지
        # 않는다(전달 경로가 없다 — 근거 없는 창을 만들지 않는다).
        if market == MARKET_US and country != MARKET_US:
            continue
        event_id = str(row.get("event_id") or event_kind)
        source = f"LEDGER:{event_id}"
        pre_start = scheduled - timedelta(minutes=spec.pre_minutes)
        post_end = scheduled + timedelta(minutes=spec.post_minutes)
        if pre_start <= now <= scheduled:
            windows.append(EventWindow(event_kind, WINDOW_PRE, pre_start, scheduled, source))
        elif scheduled < now <= post_end:
            windows.append(EventWindow(event_kind, WINDOW_POST, scheduled, post_end, source))
        if market == MARKET_KR:
            carry = _overnight_carry_window(now, scheduled, event_kind, source)
            if carry is not None:
                windows.append(carry)
    if unparsed:
        unresolved.append(f"LEDGER_ROW_UNUSABLE: 예정 시각을 못 읽은 발표 행 {unparsed}건")
    return windows, unresolved


def _overnight_carry_window(
    now: datetime, scheduled: datetime, event_kind: str, source: str
) -> EventWindow | None:
    """미/한 발표가 **직전 국장 마감 이후**에 나왔다면 오늘 국장 개장 구간을 창으로 본다.

    국장 진입 결정은 09:00~15:30 KST 안에서만 일어나므로 03:00 KST 의 FOMC 는 PRE/POST 창으로는
    영원히 안 걸린다.  실제 전달 경로(밤사이 소화 → 개장 갭)를 창으로 만든 것이 이 구간이다.
    """
    today = _kst_date(now)
    starts, ends = _kst_window(today, KR_CONTINUOUS_OPEN, KR_OVERNIGHT_CARRY_END)
    if not (starts <= now <= ends):
        return None
    # 직전 세션 마감(전일 15:30 KST) 이후 ~ 오늘 개장 사이에 나온 발표만.  전일이 휴장이면 그
    # 구간이 길어지지만(연휴 뒤 첫 장) 그것이 사실이므로 캘린더 없이도 정직하다.
    prev_close = datetime.combine(
        today - timedelta(days=1), KR_SESSION_COMPLETE, tzinfo=KST
    ).astimezone(UTC)
    if not (prev_close < scheduled <= starts):
        return None
    return EventWindow(event_kind, WINDOW_SESSION, starts, ends, source)


def _kr_rule_windows(
    now: datetime, is_open_day: Callable[[str], bool | None] | None
) -> tuple[list[EventWindow], list[str]]:
    """KR 고유 일정(만기·동시만기·MSCI·실적시즌)의 **활성** 세션 창.

    창은 "그 날 창이 있다"가 아니라 "**지금 그 창 안이다**"만 낸다 — 만기일 정오는 만기일이지만
    동시호가 꼬리 창(14:50~) 안이 아니다.  같은 활성 판정을 원장 창과 한 규약으로 쓴다(양끝 포함).
    """
    if is_open_day is None:
        return [], ["KR_CALENDAR_NOT_INJECTED: 휴장 캘린더 미주입 — 규칙 창 판정 보류"]
    windows: list[EventWindow] = []
    unresolved: list[str] = []
    today = _kst_date(now)

    def add(kind: str, start: time, end: time, source: str) -> None:
        starts, ends = _kst_window(today, start, end)
        if starts <= now <= ends:
            windows.append(EventWindow(kind, WINDOW_SESSION, starts, ends, source))

    open_today = is_open_day(today.strftime("%Y%m%d"))
    if open_today is None:
        return [], [f"KR_CALENDAR_UNKNOWN: {today.isoformat()} 개장 여부가 KR 거래일 달력에 없음 — 규칙 창 판정 보류"]
    if not open_today:
        return [], []  # 휴장일엔 세션 창이 없다(사유 아님 = 사실)

    # ① 옵션 만기 = 매월 둘째 목요일(휴장이면 직전 거래일) · ② 3·6·9·12월은 선물 동시만기.
    second_thursday = _nth_weekday(today.year, today.month, 3, 2)
    expiry, reason = _previous_open_day(second_thursday, is_open_day)
    if reason is not None:
        unresolved.append(reason)
    elif expiry == today:
        if today.month in (3, 6, 9, 12):
            # 선물·옵션 동시만기는 지수차익 청산이 장 전체에 걸리므로 세션 전체가 창이다.
            add(
                KIND_KR_QUAD_WITCHING, KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE,
                f"RULE:{KIND_KR_QUAD_WITCHING}",
            )
        add(
            KIND_KR_OPTION_EXPIRY, KR_SESSION_TAIL_START, KR_SESSION_COMPLETE,
            f"RULE:{KIND_KR_OPTION_EXPIRY}",
        )

    # ③ MSCI 분기 리뷰 발효 = MSCI 가 공표한 날짜(표 ``MSCI_ANNOUNCED_EFFECTIVE_DATES``).  발효일이
    #    휴장이면 다음 개장일이 체결 세션.  공표 지평 밖은 창을 열지 않고 사유를 올린다.
    is_msci, msci_reason = msci_rebalance_session(today, is_open_day)
    if msci_reason is not None:
        unresolved.append(msci_reason)
    elif is_msci:
        add(
            KIND_KR_MSCI_REBALANCE, KR_SESSION_TAIL_START, KR_SESSION_COMPLETE,
            f"ANNOUNCED:{MSCI_DATES_SOURCE}",
        )

    # ④ 실적시즌 = 직전 분기말의 법정 제출기한 앞 2주(공시 집중 구간).  종목별 발표 예정일은
    #    별 축이며 이미 ``kr_earnings_calendar.load_kr_earnings_soon`` 이 소유한다(PER_STOCK) —
    #    여기서는 시장 전체 국면(DAY_LEVEL)만 만든다.
    quarter_end = quarter_end_on_or_before(today)
    deadline = quarter_end + timedelta(days=statutory_filing_days(quarter_end))
    if deadline - timedelta(days=EARNINGS_SEASON_LEAD_DAYS) <= today <= deadline:
        add(
            KIND_KR_EARNINGS_SEASON, KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE,
            f"RULE:{KIND_KR_EARNINGS_SEASON}:{quarter_end.isoformat()}",
        )
    return windows, unresolved


def active_event_windows(
    *,
    now: datetime,
    market: str,
    macro_rows: Sequence[Mapping[str, object]] = (),
    is_open_day: Callable[[str], bool | None] | None = None,
) -> EventWindowScan:
    """결정 시각에 활성인 이벤트 창 전량(양끝 포함).

    ``market`` = 이 결정이 서는 시장 축(:data:`MARKET_KR`/:data:`MARKET_US`).  모르는 시장은 창을
    만들지 않고 사유만 남긴다 — 시장을 KR 로 가정하면 미장 진입에 KR 만기 창이 붙는다.
    ``macro_rows`` = ``MacroReleaseStore`` 행 모양(``kind``·``country``·``scheduled_at_utc``·
    ``event_id``).  빈 목록은 "창 없음"이 아니라 "원장 입력 0"이며, 그 사실의 표기는 판독 계층
    (:mod:`trade.infra.runtime.event_window_stamp`)이 ``macro_ledger_status`` 로 낸다.
    ``is_open_day`` = KR 휴장 술어(기본 미주입 = 규칙 창 판정 보류 + 사유).
    """
    axis = str(market or "").strip().upper()
    if axis not in (MARKET_KR, MARKET_US):
        return EventWindowScan(unresolved=(f"UNKNOWN_MARKET: {market!r} — 창 판정 불가",))
    instant = _as_utc(now)
    windows, unresolved = _ledger_windows(instant, axis, macro_rows)
    if axis == MARKET_KR:
        rule_windows, rule_unresolved = _kr_rule_windows(instant, is_open_day)
        windows.extend(rule_windows)
        unresolved.extend(rule_unresolved)
    windows.sort(key=lambda window: (window.starts_at, window.event_kind, window.window_kind))
    return EventWindowScan(tuple(windows), tuple(dict.fromkeys(unresolved)))


__all__ = [
    "EARNINGS_SEASON_LEAD_DAYS",
    "EVENT_KINDS",
    "EVENT_WINDOW_TAGS",
    "KIND_KR_EARNINGS_SEASON",
    "KIND_KR_MSCI_REBALANCE",
    "KIND_KR_OPTION_EXPIRY",
    "KIND_KR_QUAD_WITCHING",
    "KR_OVERNIGHT_CARRY_END",
    "KR_SESSION_TAIL_START",
    "LEDGER_KINDS_KR",
    "LEDGER_KINDS_US",
    "MARKET_KR",
    "MARKET_US",
    "MSCI_ANNOUNCED_EFFECTIVE_DATES",
    "STATUTORY_ANNUAL_DAYS",
    "STATUTORY_QUARTER_DAYS",
    "TAG_PREFIX",
    "WINDOW_POST",
    "WINDOW_PRE",
    "WINDOW_SESSION",
    "WINDOW_SPECS",
    "EventWindow",
    "EventWindowScan",
    "WindowSpec",
    "active_event_windows",
    "event_window_tag",
    "msci_rebalance_session",
    "quarter_end_on_or_before",
    "statutory_filing_days",
]
