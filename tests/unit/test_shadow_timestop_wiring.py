"""S0D M-7 — shadow(consider_manage) time-stop 배선 + 세션 카운트 + D7 영속 round-trip.

bars_held = 관측된 서로 다른 KR trading_date 수 - 1(진입일=bar 0). 5봉(stall_bars) 넘기고 dead money
(MFE < min_mfe)면 FULL_EXIT time_stop → TRADE_CLOSED(ExitReason.TIME_STOP). 진입가 72000·stop 70000·
R 2000 fixture(_cand). dead money 유지 = price ∈ (stop, entry] 로 high_water 정체(MFE 0).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import DEFAULT_SHADOW_RISK_BUDGET_KRW, ShadowBook
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.feed_models import PriceSnapshot

from ._shadow_keys import _has_pos, _pos

_RUN_ID = "counterfactual-20260626010000-ts01"
_TS = "2026-06-26T01:00:00+00:00"


def _cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _snap(price: float = 71000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso=_TS, price=price)


def _kst_10am(y: int, m: int, d: int) -> datetime:
    """KST 10:00 = UTC 01:00 그날."""
    return datetime(y, m, d, 1, 0, 0, tzinfo=UTC)


def _events(tmp_path) -> list[dict]:
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return out


def test_bars_held_counts_distinct_sessions_and_fires_time_stop(tmp_path):
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    entry_now = _kst_10am(2026, 6, 26)
    assert book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=entry_now) is True

    # 진입일(6/27) = bar 0(첫 관측). bars_held = len(seen)-1(진입일 이후 완료 세션 수). stall_bars 5 →
    # 진입일 뒤 5 세션 완료 = 6번째 distinct 관측일에 발화. dead money(price ∈ (70000,72000], high_water
    # 정체 72000 → MFE 0 < 0.5). 6/27,29,30,7/1,2 = 5 distinct(bars_held 4) → 여전히 held.
    for y, m, d in [(2026, 6, 26), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]:
        book.consider_manage("005930", _snap(71000.0), now=_kst_10am(y, m, d))
        assert _has_pos(book, "005930"), f"still held at {y}-{m}-{d} (bars_held < stall)"

    # 6번째 distinct 세션(7/3) → bars_held 5 >= stall 5 → time_stop FULL_EXIT.
    book.consider_manage("005930", _snap(71000.0), now=_kst_10am(2026, 7, 3))
    assert not _has_pos(book, "005930")  # 청산됨

    evs = _events(tmp_path)
    closed = [e for e in evs if e["event_type"] == "TRADE_CLOSED"]
    assert closed, "TRADE_CLOSED emitted"
    assert closed[-1]["payload"]["exit_reason"] == "TIME_STOP"
    exit_sig = [e for e in evs if e["event_type"] == "EXIT_SIGNAL"]
    assert exit_sig and exit_sig[-1]["payload"]["reason"] == "time_stop"


def test_intraday_ticks_same_session_do_not_advance_bars(tmp_path):
    # 같은 날 여러 틱 = 같은 trading_date → bars_held 0 유지 → time_stop 발화 안 함(세션-일 단위).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    now = _kst_10am(2026, 6, 26)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=now)
    for _ in range(20):  # 같은 날 20 틱
        book.consider_manage("005930", _snap(71000.0), now=now)
    assert _has_pos(book, "005930")  # 여전히 held(하루=1 세션)
    assert _pos(book, "005930").seen_trading_dates == {"2026-06-26"}


def test_seen_trading_dates_survives_persist_restore(tmp_path):
    # D7 round-trip: 5 세션(bars_held 4) 관측 후 재시작 → seen_trading_dates 복원 → 6번째 세션 발화.
    _five = {"2026-06-26", "2026-06-29", "2026-06-30", "2026-07-01", "2026-07-02"}
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    for y, m, d in [(2026, 6, 26), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]:
        book.consider_manage("005930", _snap(71000.0), now=_kst_10am(y, m, d))
    assert _pos(book, "005930").seen_trading_dates == _five

    # 새 book = 재시작(같은 dir → _restore). seen 복원 확인.
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert _has_pos(book2, "005930")
    assert _pos(book2, "005930").seen_trading_dates == _five
    # 6번째 세션 → bars_held 5 → time_stop.
    book2.consider_manage("005930", _snap(71000.0), now=_kst_10am(2026, 7, 3))
    assert not _has_pos(book2, "005930")


# ── SH-10 회귀(2026-08-03 자정 오청산 실사고): 장외 관리 패스 완전 차단 ─────────────────────────
# 실사고: 24시간 폴링이 주말·자정에도 동결 가격(finite)을 관측 → 달력 자정마다 유령 거래일이
# seen_trading_dates 에 가산 → bars_held 조기 도달 → 일요일 자정 00:01 KST 에 TIME_STOP 합성 체결
# (439960 · 그 전주 332570). 아래 테스트가 그 시나리오를 그대로 재현해 클래스째 잠근다.


def _utc_of_kst(y: int, m: int, d: int, hh: int, mm: int) -> datetime:
    """KST 시각 → UTC aware(사고 시각 표현용 — KST=UTC+9)."""
    from zoneinfo import ZoneInfo
    return datetime(y, m, d, hh, mm, tzinfo=ZoneInfo("Asia/Seoul")).astimezone(UTC)


def _book_one_bar_from_stall(tmp_path):
    """진입 + 4 distinct 실세션 관측(bars_held 4 = stall-1) 상태의 book. 다음 distinct 세션이면 발화."""
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    for y, m, d in [(2026, 6, 26), (2026, 6, 29), (2026, 6, 30), (2026, 7, 1), (2026, 7, 2)]:
        book.consider_manage("005930", _snap(71000.0), now=_kst_10am(y, m, d))
    assert _has_pos(book, "005930")
    assert len(_pos(book, "005930").seen_trading_dates) == 5  # bars_held 4 < stall 5
    return book


def test_midnight_rollover_tick_is_inert_and_session_tick_still_fires(tmp_path):
    """실사고 재현: 자정 직후 동결-가격 틱은 완전 무위(no exit·no 유령 거래일·no 이벤트).
    이후 실제 세션 틱에서는 정상 발화한다(게이트 = 지연이지 비활성화가 아님)."""
    book = _book_one_bar_from_stall(tmp_path)
    n_events_before = len(_events(tmp_path))
    seen_before = set(_pos(book, "005930").seen_trading_dates)

    # 토 7/4 00:01 · 일 7/5 12:00 · 월 7/6 00:01(사고와 동일한 자정 롤오버) — 전부 무위여야 한다.
    for y, m, d, hh, mm in [(2026, 7, 4, 0, 1), (2026, 7, 5, 12, 0), (2026, 7, 6, 0, 1)]:
        book.consider_manage("005930", _snap(71000.0), now=_utc_of_kst(y, m, d, hh, mm))
        assert _has_pos(book, "005930"), f"{y}-{m}-{d} {hh}:{mm} KST 장외 청산 발생(사고 재발)"

    assert _pos(book, "005930").seen_trading_dates == seen_before  # 유령 거래일 0
    assert len(_events(tmp_path)) == n_events_before  # 장외 이벤트 0(원장 무오염)

    # 월 7/6 10:00 KST 실세션 틱 → 6번째 distinct 세션 → 정상 time_stop 발화.
    book.consider_manage("005930", _snap(71000.0), now=_kst_10am(2026, 7, 6))
    assert not _has_pos(book, "005930")
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert closed and closed[-1]["payload"]["exit_reason"] == "TIME_STOP"


def test_preopen_and_postclose_weekday_ticks_are_inert(tmp_path):
    """평일이라도 세션 창 [09:00, 15:40) 밖(개장 전 08:30·마감 후 16:00)은 관리 무위."""
    book = _book_one_bar_from_stall(tmp_path)
    seen_before = set(_pos(book, "005930").seen_trading_dates)
    for hh, mm in [(8, 30), (16, 0), (23, 59)]:
        book.consider_manage("005930", _snap(71000.0), now=_utc_of_kst(2026, 7, 6, hh, mm))
        assert _has_pos(book, "005930")
    assert _pos(book, "005930").seen_trading_dates == seen_before


def test_holiday_calendar_blocks_manage_pass(tmp_path):
    """휴장 확정(달력 False) 평일 낮 틱도 무위 — 유령 거래일·체결 없음(달력 주입 시)."""

    class _ClosedCal:
        def is_open_day(self, yyyymmdd):
            return False

    # 진입의 세션 게이트는 observe_loop 소관(consider_entry 는 lifecycle 계층 무게이트)이라 직접 진입.
    book = ShadowBook(
        tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW,
        trading_calendar=_ClosedCal(),
    )
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    assert _has_pos(book, "005930")
    seen_before = set(_pos(book, "005930").seen_trading_dates)
    book.consider_manage("005930", _snap(60000.0), now=_kst_10am(2026, 6, 29))  # 스톱 아래 가격조차
    assert _has_pos(book, "005930")  # 휴장일엔 체결이 존재할 수 없다
    assert _pos(book, "005930").seen_trading_dates == seen_before


def test_manage_window_reopen_reanchors_blind_episodes(tmp_path):
    """SH-10 적대검수 S2 수리: 장외 동결된 blind 에피소드는 재개장 전이에서 재앵커된다 —
    주말 벽시계 경과(~65h)가 세션-blind 로 오독돼 재개장 첫 패스에 직전 세션 종가로
    DATA_STALE_FORCED_EXIT 를 날조하는 것 차단. 세션 내 지속 blind 는 종전대로 발화한다."""
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW,
                      unpriced_grace_sec=60.0)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    # danger zone 조건을 위해 last_seen 을 스톱 바로 위로(70000 < 70100 <= 70000+0.5R).
    book.consider_manage("005930", _snap(70100.0), now=_utc_of_kst(2026, 6, 26, 15, 30))
    # 금 15:39 blind 에피소드 시작(가격결손).
    book.consider_stale("005930", now=_utc_of_kst(2026, 6, 26, 15, 39))
    assert _has_pos(book, "005930")
    assert _pos(book, "005930").blind_since is not None

    # 주말: 관리 창 닫힘 통지만(스텝 조기 반환 미러) — 에피소드 동결.
    book.note_manage_window(False, _utc_of_kst(2026, 6, 27, 12, 0))
    book.note_manage_window(False, _utc_of_kst(2026, 6, 28, 12, 0))

    # 월 09:00 재개장 전이 → 재앵커. 직후 stale 판정은 blind_sec≈0 이라 무발화여야 한다.
    reopen = _utc_of_kst(2026, 6, 29, 9, 0)
    book.note_manage_window(True, reopen)
    assert _pos(book, "005930").blind_since == reopen.isoformat()
    book.consider_stale("005930", now=_utc_of_kst(2026, 6, 29, 9, 0))
    assert _has_pos(book, "005930"), "재개장 첫 패스 유령 stale-flatten(사고 재발)"

    # 세션 내에서 grace(60s) 를 실제로 넘기면 종전대로 발화(게이트 = 지연이지 비활성화가 아님).
    book.consider_stale("005930", now=_utc_of_kst(2026, 6, 29, 9, 2))
    assert not _has_pos(book, "005930")


def test_manage_window_reopen_after_restart_also_reanchors(tmp_path):
    """재시작(prev=None) 후 첫 열림 통지도 전이로 취급 — durable blind_since 가 낡아 있어도
    fresh grace 로 시작한다(보수 방향)."""
    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    book.consider_stale("005930", now=_utc_of_kst(2026, 6, 26, 15, 39))
    old_anchor = _pos(book, "005930").blind_since
    # 재시작 = 새 인스턴스(_restore) → prev None.
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    reopen = _utc_of_kst(2026, 6, 29, 9, 0)
    book2.note_manage_window(True, reopen)
    assert _pos(book2, "005930").blind_since == reopen.isoformat() != old_anchor


def test_voided_close_does_not_swallow_future_real_close(tmp_path):
    """SH-10 safety 감사 E2 회귀: 청산 무효화(CORRECTION) 후 포지션을 원복하고 나중에 **정상**
    청산하면, 새 TRADE_CLOSED 의 event_id 가 무효화된 옛 id 와 달라야 하고 builder 는 CLOSED 로
    조립해야 한다(옛 공식은 leg-무관이라 id 가 재생성돼 CORRECTION 에 영구 삼켜졌다)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.learning.exit_attribution.cohort_report import read_trade_events_span
    from stockbot.shared.contracts.trade_journal import (
        TradeEvent,
        TradeEventType,
        TradeStatus,
        make_event_id,
    )

    book = ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_kst_10am(2026, 6, 26))
    key = next(iter(book.positions))
    sp = book.positions[key]
    trade_id = sp.trade_id
    # 1차 청산(스톱 아래 관측 → 전량 청산).
    book.consider_manage("005930", _snap(60000.0), now=_kst_10am(2026, 6, 26))
    assert not _has_pos(book, "005930")
    evs = _events(tmp_path)
    old_close = [e for e in evs if e["event_type"] == "TRADE_CLOSED"][-1]

    # 오청산 정정 시나리오 재현: CORRECTION 으로 무효화 + 포지션 원복(closed_qty_sum=0·exit_leg_seq 보존).
    corr = TradeEvent(
        event_id=make_event_id("sh10_e2_test", None, old_close["event_id"], 0, 0, "t"),
        event_type=TradeEventType.CORRECTION, trade_id=trade_id,
        ts="2026-06-26T02:00:00+00:00",
        payload={"reason": "test void"}, correction_of=old_close["event_id"],
    )
    book._writer.emit(corr)
    sp.closed_qty_sum = 0
    sp.exit_notional_sum = 0.0
    sp.exit_arrival_notional_sum = 0.0
    book.positions[key] = sp

    # 2차(정상) 청산 — 같은 수량 전량.
    book.consider_manage("005930", _snap(60000.0), now=_kst_10am(2026, 6, 29))
    assert not _has_pos(book, "005930")
    events, _m = read_trade_events_span(tmp_path)  # 날짜 파티션 회전(6/26→6/29) 전체 span
    closes = [e for e in events if e.event_type is TradeEventType.TRADE_CLOSED]
    assert len({e.event_id for e in closes}) == len(closes) >= 2, "재청산 id 가 옛 id 와 충돌(재생성)"
    trades = [t for t in build_closed_trades(events) if t.entry.trade_id == trade_id]
    assert trades and trades[0].status is TradeStatus.CLOSED, "정상 청산이 CORRECTION 에 삼켜짐(영구 OPEN)"
