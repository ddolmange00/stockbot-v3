"""STR-16 — 거래일 축(TTL·보유 거래일 수·진입 거래일) 회귀.

커버:
  ① ``trading_days_between`` 계약 (KR/US) — start 제외·end 포함·휴장일 건너뜀·역행 fail-loud
  ② ``add_trading_days`` 가 ``trading_days_between`` 의 역함수
  ③ 시나리오 큐 TTL 이 달력시간이 아니라 **5 거래일** (금요일 적재 → 다음 금요일 · 휴장 주는 밀림)
  ④ ``entry_trading_date`` 가 leg1 발주 커밋에 각인되고 leg2 가 덮어쓰지 않으며 왕복 직렬화 보존

캘린더 사실은 실제 XKRX/NYSE 캘린더로 **검증**한다(픽스처 날조 금지 — 이 테스트가 붙잡으려는
결함이 정확히 "달력일로 셌다"이므로 캘린더를 모의하면 테스트가 무의미해진다).
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.markets.kr.calendar.kr_calendar import (
    KR_MARKET,
    kr_is_open_day,
)
from stockbot.markets.kr.calendar.kr_calendar import (
    add_trading_days as kr_add_trading_days,
)
from stockbot.markets.kr.calendar.kr_calendar import (
    trading_days_between as kr_trading_days_between,
)
from stockbot.markets.us.calendar.us_calendar import (
    US_MARKET,
)
from stockbot.markets.us.calendar.us_calendar import (
    add_trading_days as us_add_trading_days,
)
from stockbot.markets.us.calendar.us_calendar import (
    trading_days_between as us_trading_days_between,
)
from stockbot.scenario.scenario_queue import (
    LEG1,
    LEG2,
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

# 2026-06-03 = 제9회 지방선거(KR_AD_HOC_CLOSURES 등재 휴장). 이 테스트의 "휴장 건너뜀" 축.
_KR_HOLIDAY = "2026-06-03"


def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _record(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "SWING_BREAKOUT",
        "archetype": Archetype.BREAKOUT,
        "entry1": 200.0,
        "stop": 180.0,
        "candidate_view": _view(),
        "target": 260.0,
        "zone_lo": 190.0,
        "zone_hi": 205.0,
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


# ── ① trading_days_between 계약 ─────────────────────────────────────────────────
def test_kr_calendar_precondition_holiday_is_closed():
    """이 파일의 휴장 축이 실제 캘린더 사실인지 먼저 확인(픽스처가 아니라 실측)."""
    assert kr_is_open_day("20260603") is False
    assert kr_is_open_day("20260602") is True
    assert kr_is_open_day("20260604") is True


def test_kr_trading_days_between_excludes_start_includes_end():
    # 2026-09-11(금) → 2026-09-18(금): 14·15·16·17·18 = 5 거래일(주말 2일 제외).
    assert kr_trading_days_between(KR_MARKET, "2026-09-11", "2026-09-18") == 5
    # 같은 날 = 보유 0 거래일(진입 당일).
    assert kr_trading_days_between(KR_MARKET, "2026-09-11", "2026-09-11") == 0
    # 금 → 월: 주말을 세지 않는다.
    assert kr_trading_days_between(KR_MARKET, "2026-09-11", "2026-09-14") == 1


def test_kr_trading_days_between_skips_holiday():
    # 2026-06-01(월) → 06-05(금): 02·04·05 = 3 (06-03 지방선거 휴장 제외).
    assert kr_trading_days_between(KR_MARKET, "2026-06-01", "2026-06-05") == 3
    # 휴장일이 end 여도 세지 않는다.
    assert kr_trading_days_between(KR_MARKET, "2026-06-02", _KR_HOLIDAY) == 0


def test_trading_days_between_rejects_wrong_market_and_reversed_span():
    with pytest.raises(ValueError, match="market must be 'KR'"):
        kr_trading_days_between("US", "2026-09-11", "2026-09-18")
    with pytest.raises(ValueError, match="market must be 'US'"):
        us_trading_days_between("KR", "2026-09-11", "2026-09-18")
    with pytest.raises(ValueError, match="precedes"):
        kr_trading_days_between(KR_MARKET, "2026-09-18", "2026-09-11")
    with pytest.raises(ValueError, match="YYYY-MM-DD"):
        kr_trading_days_between(KR_MARKET, "2026/09/11", "2026-09-18")


def test_us_trading_days_between_skips_thanksgiving():
    # 2026-11-23(월) → 11-30(월): 24·25·27·30 = 4 (11-26 Thanksgiving 제외).
    assert us_trading_days_between(US_MARKET, "2026-11-23", "2026-11-30") == 4
    assert us_trading_days_between(US_MARKET, "2026-11-23", "2026-11-23") == 0


# ── ② add_trading_days = 역함수 ─────────────────────────────────────────────────
@pytest.mark.parametrize("start", ["2026-09-11", "2026-06-01", "2026-01-30"])
@pytest.mark.parametrize("n", [1, 5, 20])
def test_kr_add_trading_days_is_inverse(start: str, n: int):
    landed = kr_add_trading_days(KR_MARKET, start, n)
    assert landed is not None
    assert kr_trading_days_between(KR_MARKET, start, landed) == n
    assert kr_is_open_day(landed.replace("-", "")) is True


def test_us_add_trading_days_is_inverse():
    landed = us_add_trading_days(US_MARKET, "2026-11-23", 5)
    assert landed is not None
    assert us_trading_days_between(US_MARKET, "2026-11-23", landed) == 5


def test_add_trading_days_non_positive_is_identity():
    assert kr_add_trading_days(KR_MARKET, "2026-09-11", 0) == "2026-09-11"
    assert kr_add_trading_days(KR_MARKET, "2026-09-11", -3) == "2026-09-11"


# ── ③ 큐 TTL = 5 거래일 ─────────────────────────────────────────────────────────
def _queue(tmp_path) -> ScenarioQueueStore:
    """거래일 TTL 기본값으로 구성(시간 축을 주입하지 않는다 = 권위 축 사용)."""
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json", cooldown_hours=24.0, approach_pct=0.01,
    )


def test_swing_ttl_is_five_trading_days_not_120_calendar_hours(tmp_path):
    store = _queue(tmp_path)
    # 2026-09-11(금) 15:00 KST = 06:00 UTC.
    created = datetime(2026, 9, 11, 6, 0, tzinfo=UTC)
    expires = store._compute_expires(created, "SWING")
    # 달력시간 120h 였다면 09-16(수). 거래일 5 = 09-18(금).
    assert expires.startswith("2026-09-18")
    assert not expires.startswith("2026-09-16")
    # 시각은 적재 시각 그대로(= "N 거래일 뒤 같은 시각").
    assert datetime.fromisoformat(expires).time() == created.time()


def test_swing_ttl_skips_market_holiday(tmp_path):
    store = _queue(tmp_path)
    # 2026-06-01(월) 적재 → 02·04·05·08·09 = 5 거래일(06-03 휴장 건너뜀) → 06-09.
    created = datetime(2026, 6, 1, 6, 0, tzinfo=UTC)
    assert store._compute_expires(created, "SWING").startswith("2026-06-09")


def test_unknown_style_falls_back_to_one_trading_day(tmp_path):
    """미상 style = 보수(가장 짧은) 축 1 거래일. STR-3 로 ``DAY`` 어휘 자체가 없으므로 그 행은 없다."""
    store = _queue(tmp_path)
    created = datetime(2026, 9, 11, 6, 0, tzinfo=UTC)
    assert store._compute_expires(created, None).startswith("2026-09-14")


def test_accumulate_ttl_is_the_ninety_trading_day_reassessment(tmp_path):
    """``ACCUMULATE`` = ``STRATEGY.md`` §4·§7-2 재평가 90 거래일(SWING 5 와 같은 표에 선언)."""
    store = _queue(tmp_path)
    created = datetime(2026, 9, 11, 6, 0, tzinfo=UTC)
    assert store._ttl_days_by_style["ACCUMULATE"] == 90
    assert store._compute_expires(created, "ACCUMULATE") > store._compute_expires(created, "SWING")


def test_swing_ttl_trading_days_env_reaches_the_swing_row(monkeypatch, tmp_path):
    """구 코드는 이 env 를 style **미상 폴백**에만 실어 SWING(유일 실 style)에 닿지 않는 무효 노브였다."""
    monkeypatch.setenv("SCENARIO_TTL_TRADING_DAYS", "2")
    store = ScenarioQueueStore(tmp_path / "q.json")
    assert store._ttl_days_by_style["SWING"] == 2
    created = datetime(2026, 9, 11, 6, 0, tzinfo=UTC)   # 금요일
    assert store._compute_expires(created, "SWING").startswith("2026-09-15")  # 2 거래일


# ── ④ entry_trading_date 각인 ───────────────────────────────────────────────────
def test_entry_trading_date_stamped_on_leg1_fire_and_frozen_on_leg2(tmp_path):
    store = _queue(tmp_path)
    now = datetime(2026, 9, 11, 3, 0, tzinfo=UTC)  # 12:00 KST 금요일
    rec = store.enqueue(_record(), now=now)
    assert rec.entry_trading_date is None  # 미진입 = 부재

    store.mark_triggered(rec.scenario_id, at=now.isoformat())
    fired, newly = store.record_fire(rec.scenario_id, LEG1, now=now)
    assert newly is True
    assert fired.state is ScenarioState.SUBMITTED_LEG1
    assert fired.entry_trading_date == "2026-09-11"

    # leg2 는 다음 거래일에 체결돼도 기준점을 옮기지 않는다(보유 거래일의 축은 최초 진입).
    later = datetime(2026, 9, 14, 3, 0, tzinfo=UTC)
    fired2, _ = store.record_fire(rec.scenario_id, LEG2, now=later)
    assert fired2.entry_trading_date == "2026-09-11"

    # 왕복 직렬화 보존 + 관리층 인계가 축을 운반.
    reloaded = ScenarioQueueStore(store.path).active_records()
    assert [r.entry_trading_date for r in reloaded] == ["2026-09-11"]
    transition = store.handoff_to_manage(rec.scenario_id, now=later)
    assert transition.entry_trading_date == "2026-09-11"


def test_held_trading_days_from_entry_trading_date():
    """B(포지션 관리층)가 소비하는 계약: 진입 거래일 + 오늘 → 보유 거래일 수."""
    # 금요일 진입 → 다음 금요일 = 5 거래일 보유.
    assert kr_trading_days_between(KR_MARKET, "2026-09-11", "2026-09-18") == 5
    # 주말 동안은 보유 거래일이 늘지 않는다(달력일 축이었다면 +2).
    assert kr_trading_days_between(KR_MARKET, "2026-09-11", "2026-09-13") == 0


# ── ⑤ 거래일 술어 memo (캘린더 조회 비용) ────────────────────────────────────────
def test_kr_is_open_day_memoizes_per_date(monkeypatch):
    """거래일 축 루프는 날짜 하나당 이 술어를 1회씩 부른다 — 같은 날짜 재조회는 캐시가 먹는다.

    60 거래일 보유 상한 판정 한 번이 ~90 일을 스캔하고, 그게 포지션·틱마다 돈다.
    """
    from stockbot.markets.kr.calendar import kr_calendar as _cal

    calls: list[str] = []

    class _Counting:
        def is_open_day(self, yyyymmdd: str) -> bool:
            calls.append(yyyymmdd)
            return True

    _cal.kr_is_open_day.cache_clear()
    monkeypatch.setattr(_cal, "_cached_calendar", lambda: _Counting())
    try:
        assert _cal.kr_is_open_day("20260915") is True
        assert _cal.kr_is_open_day("20260915") is True
        assert _cal.kr_is_open_day("20260916") is True
        assert calls == ["20260915", "20260916"]      # 중복 조회 0
        # 거래일 축 함수도 같은 캐시를 탄다(구간 재계산이 캘린더를 다시 훑지 않는다).
        before = len(calls)
        _cal.trading_days_between("KR", "2026-10-01", "2026-10-05")   # 10-02~10-05 = 4 일
        assert len(calls) - before == 4
        _cal.trading_days_between("KR", "2026-10-01", "2026-10-05")   # 재계산 = 전부 hit
        assert len(calls) - before == 4
    finally:
        _cal.kr_is_open_day.cache_clear()
