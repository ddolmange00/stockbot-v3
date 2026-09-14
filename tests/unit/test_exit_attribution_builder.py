"""flow/10 exit_attribution 순수 슬라이스 — map_exit_reason + build_closed_trades."""

from __future__ import annotations

import pytest

import stockbot.learning.exit_attribution.closed_trade_builder as closed_trade_builder
from stockbot.learning.exit_attribution import build_closed_trades, map_exit_reason
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    TradeStatus,
    make_event_id,
)

# ----------------------------------------------------------------------------- map_exit_reason


def test_stop_hit_protective_when_stop_not_raised():
    c = map_exit_reason("stop_hit", current_stop=9000.0, initial_stop=9000.0)
    assert c is not None
    assert c.exit_reason is ExitReason.PROTECTIVE_STOP_HIT
    assert c.exit_tier is ExitTier.FINAL


def test_stop_hit_trailing_when_stop_raised():
    c = map_exit_reason("stop_hit", current_stop=9500.0, initial_stop=9000.0)
    assert c is not None
    assert c.exit_reason is ExitReason.TRAILING_STOP_HIT
    assert c.exit_tier is ExitTier.FINAL


def test_stop_hit_breakeven_when_armed_in_initial_risk():
    """F8 + W2-1: INITIAL_RISK 에서 올라간 스톱은 **평단 이상일 때만** BREAKEVEN.

    entry_price 미전달 = 구 호출부/구 레코드 하위호환(종전 판정 유지)."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=9500.0, initial_stop=9000.0,
        position_state=PositionState.INITIAL_RISK,
    )
    assert c is not None
    assert c.exit_reason is ExitReason.BREAKEVEN_STOP_HIT
    assert c.exit_tier is ExitTier.FINAL


def test_stop_hit_below_entry_is_not_breakeven_w2_1():
    """W2-1 정직화: 9/4 189300 좌표 — 평단 63,000 아래(62,037.9) 스톱아웃을 BREAKEVEN 이라 부르지 않는다.

    실원장은 이 청산을 BREAKEVEN_STOP_HIT(-0.082R)로 기록해 "본전에서 나왔다"고 거짓말했다. 스톱을
    올린 주체가 구조 트레일(structure_lo_raise)이었기 때문 — INITIAL_RISK 의 유일 stop-raiser 가
    breakeven-arm 이라는 F8 전제가 거짓이었다."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=62_037.9, initial_stop=51_463.96748404835,
        position_state=PositionState.INITIAL_RISK, entry_price=63_000.0,
    )
    assert c is not None
    assert c.exit_reason is ExitReason.TRAILING_STOP_HIT  # 올려둔 스톱에 맞은 손실(사실)
    assert c.exit_tier is ExitTier.FINAL


def test_stop_hit_at_entry_stays_breakeven_w2_1():
    """lock_r=0 arm(스톱 == 평단)은 그대로 BREAKEVEN — 정직화가 진짜 본전 청산을 지우지 않는다."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=63_000.0, initial_stop=51_463.96748404835,
        position_state=PositionState.INITIAL_RISK, entry_price=63_000.0,
    )
    assert c is not None and c.exit_reason is ExitReason.BREAKEVEN_STOP_HIT


def test_stop_hit_above_entry_is_breakeven_w2_1():
    """lock_r>0 arm(평단 위 잠금)도 BREAKEVEN(계약: 청산 주문을 만든 **레벨** 기준)."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=63_100.0, initial_stop=51_463.96748404835,
        position_state=PositionState.INITIAL_RISK, entry_price=63_000.0,
    )
    assert c is not None and c.exit_reason is ExitReason.BREAKEVEN_STOP_HIT


def test_stop_hit_trailing_in_runner_state():
    """RUNNER = trail_stop raised it -> TRAILING (unchanged), not breakeven."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=9500.0, initial_stop=9000.0,
        position_state=PositionState.RUNNER,
    )
    assert c is not None and c.exit_reason is ExitReason.TRAILING_STOP_HIT


def test_stop_hit_tp1_locked_stays_trailing_backward_compat():
    """TP1_LOCKED keeps the legacy TRAILING label (only the INITIAL_RISK arm is reinterpreted)."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=9500.0, initial_stop=9000.0,
        position_state=PositionState.TP1_LOCKED,
    )
    assert c is not None and c.exit_reason is ExitReason.TRAILING_STOP_HIT


def test_stop_hit_protective_ignores_state():
    """current==initial is PROTECTIVE regardless of state (never-raised stop)."""
    from stockbot.position.models import PositionState

    c = map_exit_reason(
        "stop_hit", current_stop=9000.0, initial_stop=9000.0,
        position_state=PositionState.INITIAL_RISK,
    )
    assert c is not None and c.exit_reason is ExitReason.PROTECTIVE_STOP_HIT


def test_stop_hit_protective_within_isclose_tolerance():
    # raise-only invariant: 부동소수 미세차는 "안 올림"으로(보호) 분류.
    c = map_exit_reason("stop_hit", current_stop=9000.0 + 1e-12, initial_stop=9000.0)
    assert c is not None and c.exit_reason is ExitReason.PROTECTIVE_STOP_HIT


def test_tp1_maps_take_profit_tier1():
    c = map_exit_reason("tp1_partial_breakeven_stop", current_stop=9000.0, initial_stop=9000.0)
    assert c is not None
    assert c.exit_reason is ExitReason.TAKE_PROFIT
    assert c.exit_tier is ExitTier.TP1


def test_tp2_maps_take_profit_tier2():
    c = map_exit_reason("tp2_partial_start_trail", current_stop=9500.0, initial_stop=9000.0)
    assert c is not None
    assert c.exit_reason is ExitReason.TAKE_PROFIT
    assert c.exit_tier is ExitTier.TP2


def test_non_exit_reasons_return_none():
    for reason in ("trail_raise", "hold", "data_unreliable_hold", "already_exited"):
        assert map_exit_reason(reason, 9000.0, 9000.0) is None


def test_unmapped_reason_is_honest_unknown_not_fabricated():
    c = map_exit_reason("some_future_reason", 9000.0, 9000.0)
    assert c is not None
    assert c.exit_reason is ExitReason.UNKNOWN_RECONCILED_EXIT
    assert c.exit_tier is ExitTier.NONE


def test_governor_exit_reason_overrides_string():
    # governor(flow/09)가 typed ExitReason 직접 전달 → string 무시·FINAL leg.
    c = map_exit_reason(
        "hold", 9000.0, 9000.0, governor_exit_reason=ExitReason.TIME_STOP
    )
    assert c is not None
    assert c.exit_reason is ExitReason.TIME_STOP
    assert c.exit_tier is ExitTier.FINAL


# ----------------------------------------------------------------------------- build_closed_trades


def _entry(trade_id: str, ts: str = "2026-06-26T01:00:00Z") -> EntrySnapshot:
    return EntrySnapshot(
        trade_id=trade_id,
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts=ts,
        target_qty=10,
        entry_avg_fill_price_krw=10000.0,
        initial_stop_price_krw=9000.0,
        initial_risk_per_share_krw=1000.0,
    )


def _entry_ev(trade_id: str, ts: str = "2026-06-26T01:00:00Z") -> TradeEvent:
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id,
        ts=ts,
        payload=_entry(trade_id, ts).to_dict(),
    )


def _fill_ev(trade_id: str, qty: int, price: float, fill_id: str, ts: str) -> TradeEvent:
    fill = TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price, ts=ts, fill_id=fill_id)
    return TradeEvent(
        event_id=make_event_id("fill", trade_id, fill_id, qty, price, ts),
        event_type=TradeEventType.FILL,
        trade_id=trade_id,
        ts=ts,
        payload=fill.to_dict(),
    )


def _closed_ev(trade_id: str, ts: str) -> TradeEvent:
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10
    )
    return TradeEvent(
        event_id=make_event_id("closed", trade_id, None, 10, 0.0, ts),
        event_type=TradeEventType.TRADE_CLOSED,
        trade_id=trade_id,
        ts=ts,
        payload=outcome.to_dict(),
    )


def test_happy_path_closed_trade():
    events = [
        _entry_ev("t1"),
        _fill_ev("t1", 10, 10000.0, "f1", "2026-06-26T01:00:01Z"),
        _closed_ev("t1", "2026-06-26T02:00:00Z"),
    ]
    trades = build_closed_trades(events)
    assert len(trades) == 1
    t = trades[0]
    assert t.status is TradeStatus.CLOSED
    assert t.entry.trade_id == "t1"
    assert t.outcome is not None and t.outcome.exit_reason is ExitReason.TAKE_PROFIT
    assert t.outcome.exit_decision_ts == "2026-06-26T02:00:00Z"
    assert len(t.fills) == 1 and t.fills[0].qty == 10


def _leg_fill_ev(trade_id, qty, price, fill_id, ts, **leg_meta):
    fill = TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price, ts=ts, fill_id=fill_id, **leg_meta)
    return TradeEvent(
        event_id=make_event_id("fill", trade_id, fill_id, qty, price, ts),
        event_type=TradeEventType.FILL, trade_id=trade_id, ts=ts, payload=fill.to_dict(),
    )


def test_build_closed_trades_preserves_leg_meta():
    """M1 #12t 회귀: 사다리 add·불타기 add FILL 의 leg 메타가 ClosedTrade.fills 까지 살아남는다.

    구 결함: emit 이 ad-hoc payload 키로 넣었으나 _assemble_one 의 TradeFill.from_dict 가 스키마 필드만
    읽어 폐기 → 원장서 add/leg 발화 계수 불가. 이제 1급 필드로 round-trip 되어 발화를 셀 수 있다.
    """
    events = [
        _entry_ev("t1"),
        _leg_fill_ev("t1", 10, 10000.0, "f1", "2026-06-26T01:00:01Z"),                 # 진입 leg1
        _leg_fill_ev("t1", 8, 9500.0, "f2", "2026-06-26T01:30:00Z", tranche_id=2),     # 2차진입 add
        _leg_fill_ev("t1", 6, 10500.0, "f3", "2026-06-26T02:00:00Z",
                     is_pyramid=True, pyramid_count=1),                                 # 불타기 add
    ]
    trades = build_closed_trades(events)
    assert len(trades) == 1
    fills = trades[0].fills
    assert len(fills) == 3
    # 발화 계수 = owner 가 요구한 traceability
    assert sum(1 for f in fills if f.is_pyramid) == 1
    assert {f.tranche_id for f in fills if f.tranche_id is not None} == {2}
    pyr = next(f for f in fills if f.is_pyramid)
    assert pyr.pyramid_count == 1


def test_open_trade_without_close():
    events = [_entry_ev("t1"), _fill_ev("t1", 5, 10000.0, "f1", "2026-06-26T01:00:01Z")]
    trades = build_closed_trades(events)
    assert len(trades) == 1
    assert trades[0].status is TradeStatus.OPEN
    assert trades[0].outcome is None
    assert not trades[0].alpha_eligible  # OPEN → cohort 제외


def test_idempotent_duplicate_events_no_double_fill():
    fill = _fill_ev("t1", 10, 10000.0, "f1", "2026-06-26T01:00:01Z")
    events = [_entry_ev("t1"), fill, fill, _entry_ev("t1")]  # 재수신 중복
    trades = build_closed_trades(events)
    assert len(trades) == 1
    assert len(trades[0].fills) == 1  # 멱등: 같은 event_id 한 번만


def test_conflicting_duplicate_event_id_is_typed_not_silently_deduped() -> None:
    first = _fill_ev("t1", 10, 10000.0, "f1", "2026-06-26T01:00:01Z")
    conflict = TradeEvent(
        event_id=first.event_id,
        event_type=TradeEventType.FILL,
        trade_id="t1",
        ts="2026-06-26T01:00:01Z",
        payload=TradeFill(
            side=TradeSide.LONG, qty=99, price_krw=10000.0,
            ts="2026-06-26T01:00:01Z", fill_id="f1",
        ).to_dict(),
    )

    result = closed_trade_builder.build_closed_trades_with_diagnostics(
        [_entry_ev("t1"), first, conflict]
    )

    assert result.trades[0].fills[0].qty == 10  # 기존 first-occurrence API 보존
    assert result.integrity_counts()["conflicting_event_id_total"] == 1
    diag = next(
        d for d in result.diagnostics
        if d.code is closed_trade_builder.ClosedTradeDiagnosticCode.CONFLICTING_EVENT_ID
    )
    assert diag.event_id == first.event_id


def test_cross_trade_event_id_conflict_stays_inside_group_conservation() -> None:
    first = _entry_ev("t1")
    conflict = TradeEvent(
        event_id=first.event_id,
        event_type=TradeEventType.TRADE_CLOSED,
        trade_id="t2",
        ts="2026-06-26T02:00:00Z",
        payload=ClosedOutcome(
            exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10,
        ).to_dict(),
    )

    result = closed_trade_builder.build_closed_trades_with_diagnostics([first, conflict])

    assert result.group_total == 2
    assert result.assembled_trade_total == 1
    assert result.skipped_trade_total == 1
    assert result.group_total == result.assembled_trade_total + result.skipped_trade_total
    assert result.integrity_counts()["conflicting_event_id_total"] == 1


def test_pairing_two_trades_routes_fills():
    events = [
        _entry_ev("t1", "2026-06-26T01:00:00Z"),
        _entry_ev("t2", "2026-06-26T03:00:00Z"),
        _fill_ev("t1", 10, 10000.0, "f1", "2026-06-26T01:00:01Z"),
        _fill_ev("t2", 7, 20000.0, "f2", "2026-06-26T03:00:01Z"),
    ]
    trades = build_closed_trades(events)
    assert [t.entry.trade_id for t in trades] == ["t1", "t2"]  # 결정론(ts 오름차순)
    by_id = {t.entry.trade_id: t for t in trades}
    assert by_id["t1"].fills[0].qty == 10
    assert by_id["t2"].fills[0].qty == 7


def test_trade_without_entry_snapshot_is_skipped():
    events = [_fill_ev("orphan", 10, 10000.0, "f1", "2026-06-26T01:00:01Z")]
    assert build_closed_trades(events) == []


def test_exit_without_entry_is_typed_and_conserved() -> None:
    """ENTRY 유실 뒤 EXIT만 남은 trade를 경고 문자열이 아니라 promotion 소비 가능 typed 진단으로 보존."""
    result = closed_trade_builder.build_closed_trades_with_diagnostics(
        [_closed_ev("orphan", "2026-06-26T02:00:00Z")]
    )

    assert result.trades == ()
    assert result.group_total == 1
    assert result.assembled_trade_total == 0
    assert result.skipped_trade_total == 1
    assert result.group_total == result.assembled_trade_total + result.skipped_trade_total
    assert result.diagnostics[0].code is closed_trade_builder.ClosedTradeDiagnosticCode.MISSING_ENTRY_SNAPSHOT
    assert result.diagnostics[0].trade_id == "orphan"
    assert result.diagnostics[0].event_types == ("TRADE_CLOSED",)
    assert result.integrity_counts()["missing_entry_snapshot_total"] == 1
    assert result.integrity_counts()["skipped_trade_group_total"] == 1


def test_build_result_rejects_broken_group_conservation() -> None:
    with pytest.raises(ValueError, match="group conservation"):
        closed_trade_builder.ClosedTradeBuildResult(
            trades=(), diagnostics=(), group_total=2,
            assembled_trade_total=0, skipped_trade_total=1,
        )


def test_malformed_entry_and_fill_are_typed_without_changing_legacy_api() -> None:
    bad_entry = TradeEvent(
        event_id="e-bad", event_type=TradeEventType.ENTRY_SNAPSHOT, trade_id="bad",
        ts="2026-06-26T01:00:00Z", payload={"trade_id": "bad"},
    )
    bad_fill = TradeEvent(
        event_id="f-bad", event_type=TradeEventType.FILL, trade_id="good",
        ts="2026-06-26T01:00:01Z", payload={"qty": "not-an-int"},
    )
    events = [bad_entry, _entry_ev("good"), bad_fill]

    result = closed_trade_builder.build_closed_trades_with_diagnostics(events)
    codes = [d.code for d in result.diagnostics]
    assert closed_trade_builder.ClosedTradeDiagnosticCode.MALFORMED_ENTRY_SNAPSHOT in codes
    assert closed_trade_builder.ClosedTradeDiagnosticCode.MALFORMED_FILL in codes
    assert result.group_total == 2
    assert result.assembled_trade_total == 1
    assert result.skipped_trade_total == 1
    assert build_closed_trades(events) == list(result.trades)


def test_correction_supersedes_target_fill():
    bad = _fill_ev("t1", 99, 10000.0, "fbad", "2026-06-26T01:00:01Z")
    good = TradeEvent(
        event_id="corr-1",
        event_type=TradeEventType.FILL,
        trade_id="t1",
        ts="2026-06-26T01:00:02Z",
        payload=TradeFill(
            side=TradeSide.LONG, qty=10, price_krw=10000.0, ts="2026-06-26T01:00:02Z", fill_id="fgood"
        ).to_dict(),
        correction_of=bad.event_id,
    )
    trades = build_closed_trades([_entry_ev("t1"), bad, good])
    assert len(trades) == 1
    qtys = sorted(f.qty for f in trades[0].fills)
    assert qtys == [10]  # superseded bad(99) 제외, good(10)만


def test_determinism_sorted_by_ts_then_id():
    events = [
        _entry_ev("z", "2026-06-26T05:00:00Z"),
        _entry_ev("a", "2026-06-26T01:00:00Z"),
        _entry_ev("m", "2026-06-26T01:00:00Z"),
    ]
    trades = build_closed_trades(events)
    assert [t.entry.trade_id for t in trades] == ["a", "m", "z"]


def test_malformed_entry_payload_skipped_not_crash():
    bad_entry = TradeEvent(
        event_id="e-bad",
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id="t1",
        ts="2026-06-26T01:00:00Z",
        payload={"trade_id": "t1"},  # required 필드 누락
    )
    # 크래시 없이 skip.
    assert build_closed_trades([bad_entry]) == []
