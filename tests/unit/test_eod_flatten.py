"""S01-Q2 (flow/13) — 단타 전략 장마감 강제청산 (EodFlattenParams·ShadowBook.consider_eod).

순수 판정 + shadow book-level sweep: 컷오프(15:19) 이후 eod 전략 포지션 flatten(SESSION_FORCED_FLAT·
alpha_eligible 유지)·pending reap. 스윙/이벤트·strategy_id 미상은 무접촉. unpriced는 다음 패스.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, time
from zoneinfo import ZoneInfo

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.position.eod_flatten import (
    EodFlattenParams,
    eod_flatten_due,
    parse_eod_flatten_params,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.time_utils import market_trading_date

from ._shadow_keys import _has_pend, _has_pos

_KST = ZoneInfo("Asia/Seoul")


# ----------------------------------------------------------------- 순수 판정
def test_eod_flatten_due_boundary():
    p = EodFlattenParams()
    assert p.cutoff == time(15, 19)
    assert eod_flatten_due(datetime(2026, 7, 6, 15, 18, 59, tzinfo=_KST), p) is False
    assert eod_flatten_due(datetime(2026, 7, 6, 15, 19, 0, tzinfo=_KST), p) is True
    # UTC 입력도 KST 변환(15:19 KST = 06:19 UTC)
    assert eod_flatten_due(datetime(2026, 7, 6, 6, 19, tzinfo=UTC), p) is True
    assert eod_flatten_due(datetime(2026, 7, 6, 6, 18, tzinfo=UTC), p) is False


def test_parse_eod_flatten_params():
    assert parse_eod_flatten_params(None).cutoff == time(15, 19)
    assert parse_eod_flatten_params("1510").cutoff == time(15, 10)
    with pytest.raises(ValueError):
        parse_eod_flatten_params("1530")  # >= 15:20 종료
    with pytest.raises(ValueError):
        parse_eod_flatten_params("0800")  # < 09:00
    with pytest.raises(ValueError):
        parse_eod_flatten_params("bad")


# ----------------------------------------------------------------- shadow sweep
def _cand(symbol: str, playbook: str) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, orb_low=70000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=68000.0, scenario_target=80000.0,
    )


def _snap(symbol: str, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso="2026-07-06T05:00:00+00:00", price=price)


def _book(tmp_path) -> ShadowBook:
    # P0-4: 픽스처 scenario_stop(68000 vs entry 72000 = 5.56%)이 DAY 상한(3%)에 걸리므로 넓게 열어
    # (0.49) EOD 강제청산 로직만 검증한다(손절폭 게이트는 test_shadow_stop_width.py 별도).
    return ShadowBook(
        tmp_path, run_id="counterfactual-20260706-eod",
        session_date=market_trading_date("KR", datetime(2026, 7, 6, 5, 0, tzinfo=UTC)),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
    )


_ENTRY_NOW = datetime(2026, 7, 6, 5, 0, 0, tzinfo=UTC)   # 14:00 KST — 진입
_CUT_NOW = datetime(2026, 7, 6, 6, 30, 0, tzinfo=UTC)    # 15:30 KST — 컷오프 지남
_PRE_NOW = datetime(2026, 7, 6, 6, 10, 0, tzinfo=UTC)    # 15:10 KST — 컷오프 전


def _enter(book, symbol, playbook, now=_ENTRY_NOW):
    return book.consider_entry(
        _cand(symbol, playbook), _snap(symbol), would_trigger=True, now=now,
    )


def test_eod_flattens_day_strategy_position(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "005930", "INTRADAY_ORB")  # S01_orb eod_flatten=True
    book.consider_eod(_CUT_NOW, {"005930": _snap("005930", 71000.0)})
    assert not _has_pos(book, "005930")  # 강제청산됨
    # SESSION_FORCED_FLAT·alpha_eligible 유지 확인
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    closed = next(e for e in events if e["event_type"] == "TRADE_CLOSED")
    assert closed["payload"]["exit_reason"] == "SESSION_FORCED_FLAT"


def test_eod_untouches_swing_strategy(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")  # S04 eod_flatten=False
    book.consider_eod(_CUT_NOW, {"000660": _snap("000660")})
    assert _has_pos(book, "000660")  # 스윙은 오버나이트 허용


def test_eod_noop_before_cutoff(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "005930", "INTRADAY_ORB")
    book.consider_eod(_PRE_NOW, {"005930": _snap("005930")})  # 15:10 — 아직
    assert _has_pos(book, "005930")


def test_eod_unpriced_position_deferred(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "005930", "INTRADAY_ORB")
    book.consider_eod(_CUT_NOW, {"005930": None})  # 가격 결손 → 다음 패스
    assert _has_pos(book, "005930")


def test_eod_lower_limit_lock_keeps_position_and_defers_fill(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "005930", "INTRADAY_ORB")
    locked = PriceSnapshot(
        symbol="005930",
        ts_iso="2026-07-06T06:30:00+00:00",
        price=50000.0,
        session_upper_limit=92000.0,
        session_lower_limit=50000.0,
        session_reference_price=71000.0,
        best_bid_qty=0.0,
        best_ask_qty=100.0,
    )

    book.consider_eod(_CUT_NOW, {"005930": locked})

    assert _has_pos(book, "005930")
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert len([e for e in events if e["event_type"] == "FILL"]) == 1
    assert not any(e["event_type"] == "TRADE_CLOSED" for e in events)


def test_eod_reaps_day_pending_limit(tmp_path):
    book = _book(tmp_path)
    # 단타 눌림(S03d) resting limit 무장
    armed = book.consider_entry(
        _cand("005930", "INTRADAY_PULLBACK_RETEST"), _snap("005930"), would_trigger=True,
        now=_ENTRY_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=71000.0,
    )
    assert armed and _has_pend(book, "005930")
    book.consider_eod(_CUT_NOW, {"005930": _snap("005930")})
    assert not _has_pend(book, "005930")  # reaped


def test_eod_untouches_swing_pending(tmp_path):
    book = _book(tmp_path)
    armed = book.consider_entry(
        _cand("000660", "SWING_PULLBACK_BUY"), _snap("000660"), would_trigger=True,
        now=_ENTRY_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=71000.0,
    )
    assert armed and _has_pend(book, "000660")
    book.consider_eod(_CUT_NOW, {"000660": _snap("000660")})
    assert _has_pend(book, "000660")  # 스윙 눌림은 유지


def test_eod_flatten_spread_aware_slippage(tmp_path):
    # Q2 검수 S3 fidelity: priced EOD 청산은 호가(bid/ask) 있으면 spread-aware slippage(flat 아님).
    book = ShadowBook(
        tmp_path, run_id="counterfactual-20260706-eodslip",
        session_date=market_trading_date("KR", _ENTRY_NOW), apply_slippage=True,
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,  # P0-4: 손절폭 게이트 격리(픽스처 5.56%)
    )
    assert _enter(book, "005930", "INTRADAY_ORB")
    # 호가 있는 스냅샷(bid 70900/ask 71100 → half-spread 100/71000 ≈ 14bps + taker)
    snap = PriceSnapshot(
        symbol="005930", ts_iso="2026-07-06T06:30:00+00:00", price=71000.0, bid=70900.0, ask=71100.0,
    )
    book.consider_eod(_CUT_NOW, {"005930": snap})
    assert not _has_pos(book, "005930")
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    # FILL 2개(진입 ~72000↑·청산 <71000). 청산 = 최저가 fill: 매도 체결가 < 관측가(71000)
    # → spread-aware slippage(half-spread+taker) 적용 확인.
    fill_prices = [e["payload"]["price_krw"] for e in events if e["event_type"] == "FILL"]
    assert len(fill_prices) == 2
    assert min(fill_prices) < 71000.0  # 청산(매도·관측가 아래)
    assert max(fill_prices) >= 72000.0  # 진입(매수·관측가 위)


def test_eod_carryover_day_position_flattened_next_session(tmp_path):
    """SH-10 A1(safety 감사): flatten 창(15:19-15:40)을 러너 부재로 놓친 단타는 다음 세션 첫 priced
    패스에서 컷오프 전이라도 그 세션 실가격으로 정리된다(오버나이트 carry 방치 금지). 당일 진입분은
    종전대로 컷오프 전 무접촉·스윙은 이월이어도 무접촉."""
    book = _book(tmp_path)
    # 금 7/3 진입(창을 놓쳤다고 가정) — 월 7/6 10:00 KST 첫 패스.
    fri_entry = datetime(2026, 7, 3, 5, 0, 0, tzinfo=UTC)
    assert _enter(book, "005930", "INTRADAY_ORB", now=fri_entry)
    assert _enter(book, "000660", "SWING_BREAKOUT", now=fri_entry)   # 스윙 대조군
    mon_10am = datetime(2026, 7, 6, 1, 0, 0, tzinfo=UTC)
    book.consider_eod(mon_10am, {"005930": _snap("005930", 71000.0), "000660": _snap("000660")})
    assert not _has_pos(book, "005930")   # 이월 단타 = catch-up 정리
    assert _has_pos(book, "000660")       # 스윙 무접촉
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    closed = [e for e in events if e["event_type"] == "TRADE_CLOSED"]
    assert closed and closed[-1]["payload"]["exit_reason"] == "SESSION_FORCED_FLAT"


def test_eod_same_day_position_untouched_before_cutoff(tmp_path):
    """당일 진입 단타는 컷오프(15:19) 전 무접촉 — catch-up 이 당일 관리를 침범하지 않는다."""
    book = _book(tmp_path)
    assert _enter(book, "005930", "INTRADAY_ORB")            # 7/6 14:00 진입
    book.consider_eod(_PRE_NOW, {"005930": _snap("005930")})  # 7/6 15:10 — 아직
    assert _has_pos(book, "005930")
