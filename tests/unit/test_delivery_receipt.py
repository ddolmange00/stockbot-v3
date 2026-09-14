from __future__ import annotations

from stockbot.surface.delivery_receipt import (
    make_delivery_receipt_sink,
    read_delivery_receipts,
)
from stockbot.surface.telegram.notifier import DeliveryOutcome


def test_structured_outcome_sink_persists_terminal_fields(tmp_path):
    path = tmp_path / "receipts.jsonl"
    sink = make_delivery_receipt_sink(path)
    sink(DeliveryOutcome("stable-id", "FAILED", 2, "TimeoutError"))
    rows = read_delivery_receipts(path)
    assert rows[0]["message_id"] == "stable-id"
    assert rows[0]["status"] == "FAILED"
    assert rows[0]["attempt"] == 2
    assert rows[0]["detail"] == "TimeoutError"
