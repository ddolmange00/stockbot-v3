from __future__ import annotations

from stockbot.analysis.build_trade_timeline import build_trade_timeline
from stockbot.shared.contracts.trade_journal import TradeEvent, TradeEventType


def _event(event_id: str, event_type: TradeEventType, ts: str, payload=None) -> TradeEvent:
    return TradeEvent(
        event_id=event_id,
        event_type=event_type,
        trade_id="trade-1",
        ts=ts,
        payload=payload or {},
    )


def test_trade_timeline_uses_durable_events_only_and_preserves_event_identity():
    events = [
        _event(
            "entry-1", TradeEventType.ENTRY_SNAPSHOT, "2026-07-30T00:00:00+00:00",
            {"symbol": "005930", "entry_avg_fill_price_krw": 100.0},
        ),
        _event(
            "fill-1", TradeEventType.FILL, "2026-07-30T00:00:01+00:00",
            {"side": "LONG", "qty": 3, "price_krw": 100.0},
        ),
        _event(
            "stop-1", TradeEventType.STOP_MOVED, "2026-07-30T00:03:00+00:00",
            {"old_stop": 90.0, "new_stop": 95.0, "reason": "protect profit"},
        ),
    ]

    movie = build_trade_timeline("trade-1", events)

    assert movie["status"] == "OPEN"
    assert movie["missing_event_types"] == []
    assert [item["event_id"] for item in movie["events"]] == ["entry-1", "fill-1", "stop-1"]
    assert movie["events"][2]["source"] == "TRADE_EVENT"
    assert movie["events"][2]["payload"]["new_stop"] == 95.0


def test_trade_timeline_reports_missing_required_events_without_inference():
    movie = build_trade_timeline(
        "trade-1",
        [_event("fill-1", TradeEventType.FILL, "2026-07-30T00:00:01+00:00")],
    )

    assert movie["status"] == "MISSING"
    assert movie["missing_event_types"] == ["ENTRY_SNAPSHOT"]
    assert movie["events"][0]["event_type"] == "FILL"


def test_trade_timeline_does_not_mix_other_trade_or_conflicting_replay():
    first = _event(
        "entry-1", TradeEventType.ENTRY_SNAPSHOT, "2026-07-30T00:00:00+00:00",
        {"entry_avg_fill_price_krw": 100.0},
    )
    conflicting = _event(
        "entry-1", TradeEventType.ENTRY_SNAPSHOT, "2026-07-30T00:00:00+00:00",
        {"entry_avg_fill_price_krw": 999.0},
    )
    other = TradeEvent(
        event_id="other", event_type=TradeEventType.TRADE_CLOSED, trade_id="trade-2",
        ts="2026-07-30T01:00:00+00:00", payload={},
    )

    movie = build_trade_timeline("trade-1", [first, conflicting, other])

    assert len(movie["events"]) == 1
    assert movie["events"][0]["payload"]["entry_avg_fill_price_krw"] == 100.0
    assert movie["integrity"]["conflicting_event_id_total"] == 1

