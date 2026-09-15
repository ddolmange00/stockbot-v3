"""세션 인지 절전 정책(trade/infra/runtime/idle_policy.py) — 순수 판정·경계 대기 테스트.

네트워크 0(US 캘린더는 규칙 계산, KR 캘린더는 주입 stub). 검증 축:
  · 국면 분류(주말/평일 장중/평일 장외 KR·US 열림/공휴일)
  · 절전 tick 과 활성 tick 의 분리(장중 거동 변경 0)
  · 경계(개장·스캔 슬롯) 직전 대기 단축 — 절전 tick 이 경계를 건너뛰지 않는다
  · 로컬 LLM 재생성 보류는 '둘 다 닫힘'에서만
"""
from __future__ import annotations

from datetime import UTC, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.app.runtime.idle_policy import (
    DEFAULT_IDLE_TICK_SEC,
    MAX_IDLE_TICK_SEC,
    MIN_IDLE_TICK_SEC,
    IdleModeLogger,
    IdlePhase,
    clamp_idle_tick,
    load_idle_policy,
    load_idle_tick_sec,
    resolve_idle_plan,
)
from stockbot.shared.utils.env_loader import Settings

KST = ZoneInfo("Asia/Seoul")

# 2026-07-29 = 수요일(평일) · 2026-08-01 = 토요일 · 2026-08-02 = 일요일
WED = (2026, 7, 29)
SAT = (2026, 8, 1)
SUN = (2026, 8, 2)
MON = (2026, 7, 27)

# 스캔 슬롯 시작(runner._SCAN_SLOTS 와 같은 KST HHMM 표기 — 아래 미러 대조 테스트가 잠근다)
SLOTS = (700, 830, 906, 1000, 1130, 2100, 1610, 1000)


def _kst(day: tuple[int, int, int], hh: int, mm: int, ss: int = 0) -> datetime:
    return datetime(day[0], day[1], day[2], hh, mm, ss, tzinfo=KST)


def _plan(now: datetime, **kw):
    return resolve_idle_plan(now, **kw)


def _wait(now: datetime, **kw) -> float:
    return _plan(now, **kw).wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC)


# --------------------------- 국면 분류 ---------------------------

def test_weekend_is_all_closed_and_idles():
    plan = _plan(_kst(SAT, 23, 58))
    assert plan.phase is IdlePhase.ALL_CLOSED
    assert (plan.kr_open, plan.us_open) == (False, False)
    assert plan.idle is True
    assert plan.skip_interpretation is True
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == DEFAULT_IDLE_TICK_SEC


def test_sunday_noon_is_all_closed():
    assert _plan(_kst(SUN, 12, 0)).phase is IdlePhase.ALL_CLOSED


def test_weekday_continuous_session_keeps_active_cadence():
    """장중 거동 변경 0: 활성 tick 그대로 · 어떤 skip 도 걸리지 않는다."""
    plan = _plan(_kst(WED, 12, 0))
    assert plan.phase is IdlePhase.KR_ACTIVE
    assert plan.kr_open is True
    assert plan.idle is False
    assert plan.skip_interpretation is False
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == 2.0


@pytest.mark.parametrize(
    ("hh", "mm", "active"),
    [
        (7, 59, False),   # NXT 프리마켓 직전
        (8, 0, True),     # NXT 프리마켓 개시 = 깨어 있어야 하는 창의 시작
        (8, 59, True),    # KRX 콜옥션
        (9, 0, True),     # 접속매매 개시
        (15, 19, True),   # 단타 EOD flatten 컷오프 직전
        (15, 25, True),   # 마감 동시호가
        (15, 39, True),   # NXT 단일가
        (15, 40, False),  # NXT 애프터 시작 = 절전 진입
    ],
)
def test_kr_active_window_boundaries(hh, mm, active):
    assert _plan(_kst(WED, hh, mm)).kr_open is active


def test_weekday_night_us_open_idles_kr_but_keeps_interpretation():
    """KR 닫힘·US 열림: KR 축만 절전하고 미장 해석(LLM)은 계속 돈다."""
    plan = _plan(_kst(WED, 23, 30))  # 09:30 ET = 미국 정규장 개장
    assert plan.phase is IdlePhase.US_ONLY
    assert (plan.kr_open, plan.us_open) == (False, True)
    assert plan.idle is True
    assert plan.skip_interpretation is False


def test_weekday_after_close_before_us_open_is_all_closed():
    plan = _plan(_kst(WED, 16, 30))  # 03:30 ET — 미장 프리마켓(04:00 ET) 전
    assert plan.phase is IdlePhase.ALL_CLOSED
    assert plan.skip_interpretation is True


# --------------------------- 공휴일 ---------------------------

class _StubCalendar:
    """TradingDayCalendar Protocol stub — 날짜별 개장 판정을 주입한다."""

    def __init__(self, verdicts: dict[str, bool | None]) -> None:
        self._verdicts = verdicts
        self.calls: list[str] = []

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        self.calls.append(yyyymmdd)
        return self._verdicts.get(yyyymmdd)


def test_kr_holiday_calendar_forces_idle_on_a_weekday():
    cal = _StubCalendar({"20260729": False})
    plan = _plan(_kst(WED, 12, 0), kr_calendar=cal)
    assert plan.kr_open is False
    assert plan.phase is IdlePhase.ALL_CLOSED
    assert cal.calls  # 실제로 캘린더에 물었다


def test_kr_calendar_unknown_falls_back_to_weekday_never_fabricates_holiday():
    cal = _StubCalendar({})  # None = 모름
    assert _plan(_kst(WED, 12, 0), kr_calendar=cal).kr_open is True


def test_kr_calendar_failure_is_fail_soft_unknown():
    class _Boom:
        def is_open_day(self, yyyymmdd: str) -> bool | None:
            raise RuntimeError("KIS down")

    assert _plan(_kst(WED, 12, 0), kr_calendar=_Boom()).kr_open is True


def test_us_holiday_is_closed_by_rule_calendar():
    # 2026-07-04(독립기념일)이 토요일 → NYSE 는 전일 금요일(07-03) 휴장(Rule 7.2).
    # 07-03 23:30 KST = 07-03 10:30 ET(정규장 시간대이나 휴장일).
    plan = _plan(datetime(2026, 7, 3, 10, 30, tzinfo=ZoneInfo("America/New_York")))
    assert plan.us_open is False


def test_us_regular_hours_open_on_a_normal_weekday():
    plan = _plan(datetime(2026, 7, 29, 10, 30, tzinfo=ZoneInfo("America/New_York")))
    assert plan.us_open is True


# --------------------------- 경계 인지 대기 ---------------------------

def test_sleep_is_shortened_to_the_session_boundary():
    """개장 50초 전이면 절전 tick(120s) 대신 50초만 잔다 — 개장을 건너뛰지 않는다."""
    now = _kst(MON, 7, 59, 10)
    plan = _plan(now)
    assert plan.next_boundary_utc == _kst(MON, 8, 0).astimezone(UTC)
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == pytest.approx(50.0)


def test_the_slot_mirror_matches_the_runner_table():
    """이 파일의 SLOTS 는 러너 표의 거울이다 — 슬롯이 늘면(US 21:00·일요일 회고) wake 시각도 함께 늘어야 한다.

    ⚠️ 마지막 1000 은 일요일 회고 슬롯이다. idle_policy 의 wake 판정은 **평일만** 보므로
    (``k.weekday() < 5``) 이 값이 주말 절전을 깨우지 않는다 — 회고 슬롯을 여는 것은 스캔
    스케줄러의 요일 게이트이고 그 스레드는 고정 60초 tick 이라 절전 대상이 아니다.
    """
    from stockbot.app import runner

    assert tuple(start for _key, _mode, start, _expiry in runner._SCAN_SLOTS) == SLOTS


def test_sleep_is_shortened_to_a_us_scan_slot_start():
    """US 주 스캔 슬롯(21:00) 30초 전 — 절전 대기가 그 경계를 넘기지 않는다."""
    now = _kst(MON, 20, 59, 30)
    plan = _plan(now, wake_hhmm_kst=SLOTS)
    assert plan.next_boundary_utc == _kst(MON, 21, 0).astimezone(UTC)
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == pytest.approx(30.0)


def test_sleep_is_shortened_to_a_scan_slot_start():
    """KR 주 스캔 슬롯(07:00) 30초 전 — 절전 대기가 슬롯 경계를 넘기지 않는다."""
    now = _kst(MON, 6, 59, 30)
    plan = _plan(now, wake_hhmm_kst=SLOTS)
    assert plan.next_boundary_utc == _kst(MON, 7, 0).astimezone(UTC)
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == pytest.approx(30.0)


def test_scan_slot_wake_is_weekday_only():
    """주말에는 매매 슬롯이 돌지 않으므로(일요일 회고 슬롯은 표면 export 와 무관) 깨울 이유가 없다."""
    plan = _plan(_kst(SAT, 6, 59, 30), wake_hhmm_kst=SLOTS)
    assert plan.next_boundary_utc is None
    assert plan.wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) == DEFAULT_IDLE_TICK_SEC


def test_no_boundary_within_horizon_keeps_full_idle_tick():
    assert _wait(_kst(SAT, 3, 0)) == DEFAULT_IDLE_TICK_SEC


def test_wait_never_returns_zero_at_the_boundary_instant():
    """경계 직전 0.1초 전이라도 최소 대기를 보장(바쁜 회전 금지)."""
    now = _kst(MON, 7, 59, 59).replace(microsecond=900_000)
    assert _plan(now).wait_seconds(active=2.0, idle=DEFAULT_IDLE_TICK_SEC) >= 0.5


def test_shorter_consumer_period_wins_over_the_boundary():
    """소비자 주기가 경계보다 짧으면 그대로 쓴다(단축은 상한 역할)."""
    now = _kst(MON, 7, 59, 10)
    assert _plan(now).wait_seconds(active=2.0, idle=10.0) == 10.0


def test_naive_datetime_is_rejected():
    with pytest.raises(ValueError, match="timezone-aware"):
        resolve_idle_plan(datetime(2026, 8, 1, 23, 0))


# --------------------------- env 구성 ---------------------------

def test_policy_disabled_returns_none_so_consumers_keep_current_cadence():
    assert load_idle_policy(Settings({"OFF_SESSION_IDLE_ENABLED": "false"}, "t")) is None


def test_policy_enabled_by_default():
    fn = load_idle_policy(Settings({}, "t"))
    assert fn is not None
    assert fn(_kst(SAT, 23, 0)).phase is IdlePhase.ALL_CLOSED


def test_idle_tick_env_is_clamped():
    assert load_idle_tick_sec(Settings({}, "t")) == DEFAULT_IDLE_TICK_SEC
    assert load_idle_tick_sec(Settings({"OFF_SESSION_IDLE_TICK_SEC": "300"}, "t")) == 300.0
    assert load_idle_tick_sec(Settings({"OFF_SESSION_IDLE_TICK_SEC": "9999"}, "t")) == MAX_IDLE_TICK_SEC
    assert load_idle_tick_sec(Settings({"OFF_SESSION_IDLE_TICK_SEC": "0"}, "t")) == MIN_IDLE_TICK_SEC


def test_idle_tick_floor_never_drops_below_the_active_tick():
    assert clamp_idle_tick(5.0, floor=45.0) == 45.0


# --------------------------- 전이 로깅 ---------------------------

def test_idle_transitions_log_once_each(caplog):
    logger = IdleModeLogger("observe")
    idle_plan = _plan(_kst(SAT, 23, 0))
    active_plan = _plan(_kst(WED, 12, 0))
    with caplog.at_level("INFO"):
        logger.observe(idle_plan, tick_seconds=120.0)
        logger.observe(idle_plan, tick_seconds=120.0)  # 같은 국면 반복 = 무로그(스팸 금지)
        logger.observe(active_plan, tick_seconds=2.0)
        logger.observe(active_plan, tick_seconds=2.0)
    messages = [r.getMessage() for r in caplog.records]
    assert messages.count("idle_mode_enter") == 1
    assert messages.count("idle_mode_exit") == 1


def test_first_observation_in_active_phase_logs_nothing(caplog):
    """부팅이 장중이면 '해제' 로그가 뜰 이유가 없다(전이가 없었으므로)."""
    with caplog.at_level("INFO"):
        IdleModeLogger("observe").observe(_plan(_kst(WED, 12, 0)), tick_seconds=2.0)
    assert [r.getMessage() for r in caplog.records] == []


class TestXkrxHolidayCalendar:
    """XKRX 어댑터 — 런타임 KRX 무접촉·실패 시 None(요일 폴백 유지).

    구현은 2026-08-17 에 ``trade.shared.kr_calendar`` 로 이관했다(기저 계층 — 시세 폴 표시 세션도
    같은 사실을 물어야 하는데 그쪽은 ``trade.infra.runtime`` 을 import 할 수 없다). 여기서 계속
    idle_policy 경유로 부르는 것은 **그 경로가 살아 있는지**(구 소비자 무회귀)까지 함께 잠그기 위함이다.
    """

    def test_known_holiday_weekday_and_weekend(self):
        from stockbot.app.runtime.idle_policy import xkrx_calendar_or_none

        cal = xkrx_calendar_or_none()
        assert cal is not None  # 의존성은 pyproject 선언(대표님 승인) — 부재면 배선 회귀
        assert cal.is_open_day("20260803") is True    # 평일(월)
        assert cal.is_open_day("20260802") is False   # 일요일
        assert cal.is_open_day("20260525") is False   # 석탄일 대체휴일(요일 폴백은 True 라 할 판정)
        assert cal.is_open_day("20261005") is False   # 추석 연휴
        # 실측 3소스 0행 휴장(패키지 4.13.2 미반영) — KR_AD_HOC_CLOSURES 가 먼저 본다.
        assert cal.is_open_day("20260603") is False   # 지방선거
        assert cal.is_open_day("20260717") is False   # 거래 부재 실측(사유 미확인)

    def test_load_idle_policy_auto_backfills_kr_calendar(self, monkeypatch):
        from datetime import UTC, datetime

        from stockbot.app.runtime import idle_policy as ip

        class _S:
            def get_bool(self, key, default):
                return True

        plan_fn = ip.load_idle_policy(_S())
        assert plan_fn is not None
        # 석탄일 대체휴일(2026-05-25 월) 장중 시각 — 요일 폴백이면 kr_active 로 오판할 시각
        holiday_noon = datetime(2026, 5, 25, 3, 0, tzinfo=UTC)  # KST 12:00
        assert plan_fn(holiday_noon).phase.value != "kr_active"
