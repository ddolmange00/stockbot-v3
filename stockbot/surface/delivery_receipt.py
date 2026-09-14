"""Append-only terminal delivery evidence for operator-facing messages."""
from __future__ import annotations

from pathlib import Path
from typing import Protocol

from stockbot.shared.utils.atomic_json import append_jsonl, read_jsonl
from stockbot.shared.utils.time_utils import utc_now_iso


class DeliveryOutcomeLike(Protocol):
    message_id: str
    status: str
    attempt: int
    detail: str


def record_delivery_receipt(
    path: str | Path,
    *,
    message_id: str,
    status: str,
    attempt: int,
    detail: str = "",
) -> None:
    append_jsonl(
        path,
        {
            "at_utc": utc_now_iso(),
            "message_id": message_id,
            "status": status,
            "attempt": attempt,
            "detail": detail,
        },
    )


def read_delivery_receipts(path: str | Path) -> list[dict]:
    try:
        rows = read_jsonl(path)
    except (OSError, ValueError, TypeError):
        return []
    return [row for row in rows if isinstance(row, dict)]


def make_delivery_receipt_sink(path: str | Path):
    """Adapt structured notifier outcomes to the append-only receipt ledger."""

    def _sink(outcome: DeliveryOutcomeLike) -> None:
        record_delivery_receipt(
            path,
            message_id=outcome.message_id,
            status=outcome.status,
            attempt=outcome.attempt,
            detail=outcome.detail,
        )

    return _sink
