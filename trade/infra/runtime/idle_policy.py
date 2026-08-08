"""세션 인지 절전(off-session idle) 정책 — 순수 판정 + 대기시간 계산.

owner 2026-08-01: *"어차피 변동성은 평일에 나오니까 주말에는 계속 실시간 데이터 안가져와도되는거
아니야? 장마감 데이터만 들고있어도 cpu가 과부화걸릴일 없는거 아니야? 최적화 시키면서 동작하게.
필요한 기능을 없애라는게 아니라."*

**기능 제거가 아니라 스케줄만 세션 인지로 바꾼다.** 장이 닫혀 시세가 한 틱도 움직이지 않는 동안
같은 판정을 9초마다 반복하는 것이 낭비의 정체다(2026-08-01 토요일 밤 실측: observe_pass 9.3s 주기 ·
매 패스 scenario_queue 재로드 · position_action · 로컬 LLM 브리핑 재생성 5분 주기).

세션 판정은 **기존 SSOT 를 재사용**한다(새 시간표 하드코딩 = 이원화 금지):
  - KR = :func:`trade.shared.market_session.session_phase` (NXT 08:00 ~ 마감 15:40)
  - US = :func:`trade.shared.us_session.us_session_phase` (04:00~20:00 ET) +
    :class:`trade.shared.us_calendar.UsTradingCalendar`(규칙 계산·네트워크 0)
공휴일 = KR 은 주입된 캘린더(:class:`trade.shared.kis.holiday_calendar.KrTradingCalendar` — KIS 조회·
day-cached·미주입/모름이면 요일 폴백), US 는 규칙 캘린더. **모름을 휴장으로 날조하지 않는다**(원칙 A).

세 국면(phase):
  ``kr_active``   KR 세션 창(평일 08:00-15:40 KST) — 현행 케이던스 그대로. 절전 발동 0.
  ``us_only``     KR 닫힘 · US 열림(평일 밤) — KR 축만 절전. 미장 enrichment/해석은 그대로 돈다.
  ``all_closed``  둘 다 닫힘(주말·평일 15:40~미장 개장 전) — 최대 절전 + 로컬 LLM 재생성 skip.

경계 인지 대기: :meth:`IdlePlan.wait_seconds` 는 소비자의 주기를 **다음 세션/슬롯 경계까지로 단축**한다
— 절전 tick 이 개장/슬롯 시각을 건너뛰어 늦게 깨는 일이 없다.

⚠️ 이 모듈은 **루프 전체의 케이던스**를 다룬다. 후보 개별 폴 주기(HOT/WARM/COLD tier)는 별개 층인
:mod:`trade.infra.runtime.observe_scheduler` 소관이며 여기서 손대지 않는다.
"""
from __future__ import annotations

import logging
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from enum import StrEnum

from trade.shared.market_session import KST, SessionPhase, TradingDayCalendar, session_phase
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import ET, UsSessionPhase, us_session_phase

log = logging.getLogger(__name__)

# KR "깨어 있어야 하는" 세션 국면. NXT 프리마켓(08:00)부터 KRX 마감 동시호가 + NXT 단일가(~15:40)까지 —
# 진입 게이트(09:00-15:20 · time_utils.is_kr_continuous_session)와 장전 준비·마감 확정 판정을 전부 덮는다.
# NXT_AFTER(15:40-20:00)는 제외한다: 우리 스캔 슬롯은 15:20 에 끝나고 단타는 15:19 에 EOD flatten 되며,
# 봇의 시세 소스(KIS 국내 현물)는 마감 후 종가로 고정돼 재판정할 새 사실이 없다.
KR_ACTIVE_PHASES: frozenset[SessionPhase] = frozenset({
    SessionPhase.NXT_PRE,
    SessionPhase.PRE_OPEN,
    SessionPhase.CONTINUOUS,
    SessionPhase.CLOSING,
})

# 절전 tick 기본(초). owner 요구 범위 120~300s 의 하단 — 120s 는 marks.json 신선도 임계
# (trade.shared.market_freshness.MARK_STALE_AFTER_SECONDS = 300s) 안이라 절전 중에도 표면 관측가가
# "stale" 로 뒤집히지 않는다. kill/pause/청산 마커 반응성도 이 주기 안에서 보장된다.
DEFAULT_IDLE_TICK_SEC = 120.0
# env 로 조정할 때의 상·하한. 상한 300s = owner 요구 상단 + marks 신선도 임계와 동률.
MIN_IDLE_TICK_SEC = 10.0
MAX_IDLE_TICK_SEC = 300.0
# 대기 최소값(경계 직전 0 초 대기 = 바쁜 회전 방지).
_MIN_WAIT_SEC = 0.5
# 경계 탐색 지평(초). 어떤 소비자의 절전 주기보다 길어야 그 주기가 경계에서 정확히 잘린다
# (현재 최장 = 해석 브리핑 절전 폴 300s).
_BOUNDARY_HORIZON_SEC = 600.0

IDLE_ENABLED_ENV = "OFF_SESSION_IDLE_ENABLED"
IDLE_TICK_SEC_ENV = "OFF_SESSION_IDLE_TICK_SEC"


class IdlePhase(StrEnum):
    """지금 무엇이 열려 있는가 — 절전 강도의 단일 축."""

    KR_ACTIVE = "kr_active"     # KR 세션 창: 현행 케이던스(절전 0)
    US_ONLY = "us_only"         # KR 닫힘 · US 열림: KR 축만 절전
    ALL_CLOSED = "all_closed"   # 둘 다 닫힘: 최대 절전 + LLM 재생성 skip


@dataclass(frozen=True)
class IdlePlan:
    """``now`` 시점의 절전 판정 + 다음 경계. 순수값(부작용 0)."""

    phase: IdlePhase
    kr_open: bool
    us_open: bool
    next_boundary_utc: datetime | None
    seconds_to_boundary: float | None

    @property
    def idle(self) -> bool:
        """KR 세션이 닫혀 절전 케이던스를 써야 하는가."""
        return self.phase is not IdlePhase.KR_ACTIVE

    @property
    def skip_interpretation(self) -> bool:
        """로컬 LLM 해석 브리핑 재생성을 건너뛰는가(마지막 산출물은 그대로 유지 — 삭제 아님).

        US 가 열려 있으면(``us_only``) 미장 사실이 실제로 움직이므로 재생성을 유지한다."""
        return self.phase is IdlePhase.ALL_CLOSED

    def wait_seconds(self, *, active: float, idle: float) -> float:
        """이 소비자의 다음 대기(초). 국면별 주기를 고르고 **다음 경계까지로 단축**한다.

        경계 단축이 없으면 절전 tick 이 개장 시각·스캔 슬롯 시작을 건너뛰어 그만큼 늦게 깬다.
        """
        period = idle if self.idle else active
        if self.seconds_to_boundary is None:
            return period
        return max(_MIN_WAIT_SEC, min(period, self.seconds_to_boundary))


def _weekday_fallback(day_verdict: bool | None, moment: datetime) -> bool:
    """캘린더가 모름(None)이면 요일만으로 판정 — 휴장을 날조하지 않는다(TradingDayCalendar 규약)."""
    return moment.weekday() < 5 if day_verdict is None else day_verdict


def _calendar_verdict(calendar: TradingDayCalendar | None, yyyymmdd: str) -> bool | None:
    """캘린더 조회의 total wrapper. 어떤 실패도 None(모름) — 절전 판정이 루프를 죽이면 본말전도."""
    if calendar is None:
        return None
    try:
        return calendar.is_open_day(yyyymmdd)
    except Exception as exc:  # 판정 실패는 '모름'으로 강등(fail-soft) — 절전 판정이 루프를 죽이지 않는다
        log.debug(
            "idle_policy_calendar_failed",
            extra={"error": type(exc).__name__, "detail": str(exc)[:120]},
        )
        return None


def kr_session_open(now: datetime, *, calendar: TradingDayCalendar | None = None) -> bool:
    """``now`` 가 KR 세션 창(:data:`KR_ACTIVE_PHASES`) 안인가. tz-aware 필수(market_session 규약)."""
    k = now.astimezone(KST)
    verdict = _calendar_verdict(calendar, k.strftime("%Y%m%d"))
    is_trading_day = _weekday_fallback(verdict, k)
    return session_phase(now, is_trading_day=is_trading_day) in KR_ACTIVE_PHASES


def us_session_open(now: datetime, *, calendar: UsTradingCalendar | None = None) -> bool:
    """``now`` 가 US 세션(pre/regular/after — 04:00~20:00 ET) 안인가. 캘린더 = 규칙 계산(네트워크 0)."""
    cal = calendar if calendar is not None else UsTradingCalendar()
    e = now.astimezone(ET)
    is_trading_day = _weekday_fallback(_calendar_verdict(cal, e.strftime("%Y%m%d")), e)
    early_close = bool(is_trading_day and cal.is_early_close_day(e.date()))
    phase = us_session_phase(now, is_trading_day=is_trading_day, early_close=early_close)
    return phase is not UsSessionPhase.CLOSED


def _phase_of(kr_open: bool, us_open: bool) -> IdlePhase:
    if kr_open:
        return IdlePhase.KR_ACTIVE
    return IdlePhase.US_ONLY if us_open else IdlePhase.ALL_CLOSED


def _next_boundary(
    now: datetime,
    *,
    state: tuple[bool, bool],
    kr_calendar: TradingDayCalendar | None,
    us_calendar: UsTradingCalendar | None,
    wake_hhmm_kst: tuple[int, ...],
    horizon_sec: float,
) -> datetime | None:
    """``[now, now+horizon]`` 안에서 (KR·US 개장상태)가 바뀌거나 wake 시각이 오는 첫 순간.

    세션 경계와 스캔 슬롯 시작은 전부 **분 단위**라 1분 격자 탐색이면 정확하다(지평 600s = 최대 11회).
    """
    end = now + timedelta(seconds=horizon_sec)
    moment = now.replace(second=0, microsecond=0) + timedelta(minutes=1)
    while moment <= end:
        if (
            kr_session_open(moment, calendar=kr_calendar),
            us_session_open(moment, calendar=us_calendar),
        ) != state:
            return moment
        if wake_hhmm_kst:
            k = moment.astimezone(KST)
            if k.weekday() < 5 and (k.hour * 100 + k.minute) in wake_hhmm_kst:
                return moment
        moment += timedelta(minutes=1)
    return None


def resolve_idle_plan(
    now: datetime,
    *,
    kr_calendar: TradingDayCalendar | None = None,
    us_calendar: UsTradingCalendar | None = None,
    wake_hhmm_kst: tuple[int, ...] = (),
    horizon_sec: float = _BOUNDARY_HORIZON_SEC,
) -> IdlePlan:
    """``now`` 의 절전 국면 + 다음 경계를 판정한다(순수 — 시계·IO 없음, 캘린더만 주입).

    ``wake_hhmm_kst`` = 평일 KST ``HHMM`` 정수 집합(예: 스캔 슬롯 시작 630·830·906). 절전 대기가
    이 시각을 건너뛰지 않도록 경계로 취급한다.
    """
    if now.tzinfo is None:
        raise ValueError("resolve_idle_plan requires a timezone-aware datetime")
    kr_open = kr_session_open(now, calendar=kr_calendar)
    us_open = us_session_open(now, calendar=us_calendar)
    boundary = _next_boundary(
        now,
        state=(kr_open, us_open),
        kr_calendar=kr_calendar,
        us_calendar=us_calendar,
        wake_hhmm_kst=wake_hhmm_kst,
        horizon_sec=horizon_sec,
    )
    return IdlePlan(
        phase=_phase_of(kr_open, us_open),
        kr_open=kr_open,
        us_open=us_open,
        next_boundary_utc=boundary.astimezone(UTC) if boundary is not None else None,
        seconds_to_boundary=(
            (boundary - now).total_seconds() if boundary is not None else None
        ),
    )


def clamp_idle_tick(value: float, *, floor: float = 0.0) -> float:
    """절전 tick 을 [max(MIN, floor), MAX] 로 클램프(오타 env 가 케이던스를 망가뜨리지 않게)."""
    return max(max(MIN_IDLE_TICK_SEC, floor), min(MAX_IDLE_TICK_SEC, float(value)))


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


def load_idle_policy(
    settings,
    *,
    kr_calendar: TradingDayCalendar | None = None,
    us_calendar: UsTradingCalendar | None = None,
    wake_hhmm_kst: tuple[int, ...] = (),
) -> Callable[[datetime], IdlePlan] | None:
    """env 로 구성한 plan 팩토리. 비활성(``OFF_SESSION_IDLE_ENABLED=false``)이면 ``None``.

    ``None`` 을 받은 소비자는 **기존 주기를 그대로** 쓴다(절전 배선 전 거동과 byte-identical).
    env 키는 여기 한 곳에만 존재한다(소비자별 재선언 금지).
    ``kr_calendar`` 미주입 시 XKRX 휴장 캘린더로 자동 보강한다(실패 시 요일 폴백 — 기존 거동).
    """
    if not settings.get_bool(IDLE_ENABLED_ENV, True):
        return None

    if kr_calendar is None:
        kr_calendar = xkrx_calendar_or_none()

    def _plan(now: datetime) -> IdlePlan:
        return resolve_idle_plan(
            now,
            kr_calendar=kr_calendar,
            us_calendar=us_calendar,
            wake_hhmm_kst=wake_hhmm_kst,
        )

    return _plan


def load_idle_tick_sec(settings, *, floor: float = 0.0) -> float:
    """관측 루프의 절전 tick(초) — env ``OFF_SESSION_IDLE_TICK_SEC``(기본 120s·클램프)."""
    return clamp_idle_tick(
        settings.get_float(IDLE_TICK_SEC_ENV, DEFAULT_IDLE_TICK_SEC), floor=floor
    )


class IdleModeLogger:
    """절전 진입/해제를 **국면이 바뀔 때 1줄씩만** 기록한다(절전 중 매 tick 로깅 = 그 자체가 낭비).

    ``component`` 로 어느 데몬의 전이인지 구분한다(관측 루프·표면 export·해석 브리핑이 각자 보유).
    """

    def __init__(self, component: str, logger: logging.Logger | None = None) -> None:
        self._component = component
        self._log = logger if logger is not None else log
        self._phase: IdlePhase | None = None

    def observe(self, plan: IdlePlan, *, tick_seconds: float) -> None:
        if plan.phase is self._phase:
            return
        was_idle = self._phase is not None and self._phase is not IdlePhase.KR_ACTIVE
        self._phase = plan.phase
        extra = {
            "component": self._component,
            "phase": str(plan.phase),
            "tick_sec": round(float(tick_seconds), 1),
            "kr_open": plan.kr_open,
            "us_open": plan.us_open,
            "next_boundary_utc": (
                plan.next_boundary_utc.isoformat() if plan.next_boundary_utc else None
            ),
        }
        if plan.idle:
            self._log.info("idle_mode_enter", extra=extra)
        elif was_idle:
            self._log.info("idle_mode_exit", extra=extra)
