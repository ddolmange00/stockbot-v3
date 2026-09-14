"""flow/10 sink writer — TradeJournalWriter (append-only·세션 멱등·builder round-trip)."""

from __future__ import annotations

from stockbot.learning.exit_attribution import (
    TRADE_EVENTS_LOG,
    TradeJournalWriter,
    build_closed_trades,
)
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
    TradeStatus,
    make_event_id,
)
from stockbot.shared.utils.atomic_json import read_jsonl


def _entry_ev(trade_id: str, ts: str = "2026-06-26T01:00:00Z") -> TradeEvent:
    entry = EntrySnapshot(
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
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id,
        ts=ts,
        payload=entry.to_dict(),
    )


def _closed_ev(trade_id: str, ts: str = "2026-06-26T02:00:00Z") -> TradeEvent:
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


def test_emit_appends_line(tmp_path):
    w = TradeJournalWriter(tmp_path)
    assert w.emit(_entry_ev("t1")) is True
    lines = read_jsonl(tmp_path / TRADE_EVENTS_LOG)
    assert len(lines) == 1
    assert lines[0]["event_type"] == "ENTRY_SNAPSHOT"
    assert lines[0]["trade_id"] == "t1"


def test_emit_idempotent_within_session(tmp_path):
    w = TradeJournalWriter(tmp_path)
    ev = _entry_ev("t1")
    assert w.emit(ev) is True
    assert w.emit(ev) is False  # 같은 event_id 재emit = no-op
    assert len(read_jsonl(tmp_path / TRADE_EVENTS_LOG)) == 1


def test_distinct_events_all_written(tmp_path):
    w = TradeJournalWriter(tmp_path)
    w.emit(_entry_ev("t1"))
    w.emit(_closed_ev("t1"))
    assert len(read_jsonl(tmp_path / TRADE_EVENTS_LOG)) == 2


def test_round_trip_writer_to_builder(tmp_path):
    # sink writer → 파일 → read → TradeEvent → builder = 학습루프 물리 경로 end-to-end.
    w = TradeJournalWriter(tmp_path)
    w.emit(_entry_ev("t1"))
    w.emit(_closed_ev("t1"))

    raw = read_jsonl(tmp_path / TRADE_EVENTS_LOG)
    events = [TradeEvent.from_dict(r) for r in raw]
    trades = build_closed_trades(events)

    assert len(trades) == 1
    assert trades[0].status is TradeStatus.CLOSED
    assert trades[0].entry.trade_id == "t1"
    assert trades[0].outcome is not None
    assert trades[0].outcome.exit_reason is ExitReason.TAKE_PROFIT
