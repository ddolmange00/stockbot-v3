"""Isolated producer for redacted Toss manual-position snapshots."""
from __future__ import annotations

import hashlib
import hmac
import json
from collections.abc import Callable
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path
from typing import Protocol

from stockbot.integrations.toss.read_only_client import TossApiError
from stockbot.shared.contracts.external_broker_snapshot import (
    ExternalBrokerCash,
    ExternalBrokerSnapshot,
    ExternalBrokerSyncReceipt,
    ExternalBrokerTotals,
    ExternalPosition,
    ExternalPositionEvent,
    TossAccount,
    TossHoldingsOverview,
)
from stockbot.shared.utils.atomic_json import read_json, read_json_or_none, write_json


class TossPositionReader(Protocol):
    def accounts(self) -> tuple[TossAccount, ...]: ...

    def holdings(self, account_seq: int) -> TossHoldingsOverview: ...


def pseudonymous_account_id(account_no: str, local_salt: bytes) -> str:
    """Return a non-reversible, local-installation-scoped account identifier."""
    if not isinstance(account_no, str) or not account_no:
        raise ValueError("account_no must be non-empty")
    if not isinstance(local_salt, bytes) or len(local_salt) < 16:
        raise ValueError("local_salt must contain at least 16 bytes")
    digest = hmac.new(local_salt, account_no.encode(), hashlib.sha256).hexdigest()
    return f"toss_acct_{digest[:24]}"


def _digest(prefix: str, payload: object) -> str:
    canonical = json.dumps(
        payload, ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode()
    return f"{prefix}_{hashlib.sha256(canonical).hexdigest()[:24]}"


def _position(account_id: str, holding) -> ExternalPosition:
    position_id = _digest(
        "external_pos", ["TOSS", account_id, holding.market_country, holding.symbol]
    )
    return ExternalPosition(
        position_id=position_id,
        symbol=holding.symbol,
        name=holding.name,
        market=holding.market_country,
        currency=holding.currency,
        quantity=holding.quantity,
        current_price=holding.last_price,
        actual_avg_entry=holding.average_purchase_price,
        market_value=holding.market_value,
        profit_loss=holding.profit_loss,
        daily_profit_loss=holding.daily_profit_loss,
        cost=holding.cost,
    )


def _prior_positions(raw: dict | None) -> dict[str, dict]:
    if not isinstance(raw, dict) or not isinstance(raw.get("positions"), list):
        return {}
    return {
        row["position_id"]: row
        for row in raw["positions"]
        if isinstance(row, dict) and isinstance(row.get("position_id"), str)
    }


def _event(
    event_type: str,
    position_id: str,
    symbol: str,
    before: dict | None,
    after: dict | None,
    previous_snapshot_id: str | None,
    snapshot_id: str,
) -> ExternalPositionEvent:
    event_id = _digest(
        "external_event",
        [previous_snapshot_id, snapshot_id, position_id, event_type],
    )
    return ExternalPositionEvent(
        event_id=event_id,
        event_type=event_type,
        position_id=position_id,
        symbol=symbol,
        before_quantity=None if before is None else str(before.get("quantity")),
        after_quantity=None if after is None else str(after.get("quantity")),
        before_avg_entry=None if before is None else str(before.get("actual_avg_entry")),
        after_avg_entry=None if after is None else str(after.get("actual_avg_entry")),
    )


def _diff(
    previous: dict | None, snapshot: ExternalBrokerSnapshot
) -> tuple[ExternalPositionEvent, ...]:
    old = _prior_positions(previous)
    new = {position.position_id: position.to_dict() for position in snapshot.positions}
    previous_id = previous.get("snapshot_id") if isinstance(previous, dict) else None
    events: list[ExternalPositionEvent] = []
    for position_id in sorted(old.keys() | new.keys()):
        before = old.get(position_id)
        after = new.get(position_id)
        symbol = str((after or before or {}).get("symbol") or "UNKNOWN")
        if before is None:
            events.append(
                _event("NEW", position_id, symbol, None, after, previous_id, snapshot.snapshot_id)
            )
            continue
        if after is None:
            events.append(
                _event(
                    "CLOSED", position_id, symbol, before, None, previous_id, snapshot.snapshot_id
                )
            )
            continue
        before_qty = Decimal(str(before.get("quantity")))
        after_qty = Decimal(str(after.get("quantity")))
        if after_qty > before_qty:
            events.append(
                _event(
                    "INCREASED", position_id, symbol, before, after,
                    previous_id, snapshot.snapshot_id,
                )
            )
        elif after_qty < before_qty:
            events.append(
                _event(
                    "REDUCED", position_id, symbol, before, after,
                    previous_id, snapshot.snapshot_id,
                )
            )
        if str(after.get("actual_avg_entry")) != str(before.get("actual_avg_entry")):
            events.append(
                _event(
                    "AVG_PRICE_CHANGED", position_id, symbol, before, after,
                    previous_id, snapshot.snapshot_id,
                )
            )
    return tuple(events)


def _recorded_event_ids(receipts_dir: Path, *, exclude_path: Path) -> frozenset[str]:
    event_ids: set[str] = set()
    if not receipts_dir.exists():
        return frozenset()
    for path in receipts_dir.glob("external_sync_*.json"):
        if path == exclude_path:
            continue
        receipt = read_json(path)
        events = receipt.get("events")
        if not isinstance(events, list):
            raise ValueError(f"external sync receipt events malformed: {path.name}")
        for event in events:
            if not isinstance(event, dict) or not isinstance(event.get("event_id"), str):
                raise ValueError(f"external sync receipt event malformed: {path.name}")
            event_ids.add(event["event_id"])
    return frozenset(event_ids)


def _read_cash(client: TossPositionReader, account_seq: int) -> ExternalBrokerCash | None:
    """Cash is official buying-power. Missing reader or USD is not invented as 0."""
    reader = getattr(client, "buying_power", None)
    if not callable(reader):
        return None
    krw = Decimal(str(reader(account_seq, "KRW")))
    usd: Decimal | None = None
    try:
        usd = Decimal(str(reader(account_seq, "USD")))
    except (TossApiError, ValueError, ArithmeticError, TypeError):
        usd = None
    return ExternalBrokerCash(krw=krw, usd=usd)


@dataclass(frozen=True)
class TossSyncResult:
    snapshot: ExternalBrokerSnapshot
    receipt: ExternalBrokerSyncReceipt


class TossPositionSync:
    """One-shot snapshot producer; it never imports or calls any order component."""

    def __init__(
        self,
        *,
        client: TossPositionReader,
        account_seq: int,
        local_salt: bytes,
        snapshot_path: str | Path,
        receipts_dir: str | Path,
        precommit_guard: Callable[[], None] | None = None,
        precommit_hook: (
            Callable[[ExternalBrokerSnapshot, ExternalBrokerSyncReceipt], None] | None
        ) = None,
    ) -> None:
        self._client = client
        self._account_seq = account_seq
        self._local_salt = local_salt
        self._snapshot_path = Path(snapshot_path)
        self._receipts_dir = Path(receipts_dir)
        self._precommit_guard = precommit_guard
        self._precommit_hook = precommit_hook

    def run(self, *, observed_at: str) -> TossSyncResult:
        accounts = self._client.accounts()
        account = next(
            (item for item in accounts if item.account_seq == self._account_seq), None
        )
        if account is None:
            raise ValueError("configured account_seq was not returned by Toss accounts")
        account_id = pseudonymous_account_id(account.account_no, self._local_salt)
        overview = self._client.holdings(self._account_seq)
        positions = tuple(
            sorted(
                (_position(account_id, holding) for holding in overview.items),
                key=lambda item: item.position_id,
            )
        )
        cash = _read_cash(self._client, self._account_seq)
        totals = ExternalBrokerTotals(
            purchase_krw=overview.total_purchase_amount.krw,
            market_krw=overview.market_value.amount.krw,
            pnl_krw=overview.profit_loss.amount.krw,
            pnl_rate=overview.profit_loss.rate,
            daily_pnl_krw=overview.daily_profit_loss.amount.krw,
            daily_pnl_rate=overview.daily_profit_loss.rate,
        )
        identity = {
            "broker": "TOSS",
            "account_id": account_id,
            "positions": [position.to_dict() for position in positions],
            "cash": None if cash is None else cash.to_dict(),
            "totals": totals.to_dict(),
        }
        snapshot = ExternalBrokerSnapshot(
            schema_version="external_broker_snapshot.v1",
            snapshot_id=_digest("external_snapshot", identity),
            broker="TOSS",
            account_id=account_id,
            observed_at=observed_at,
            status="LIVE",
            positions=positions,
            cash=cash,
            totals=totals,
        )
        previous = read_json_or_none(self._snapshot_path)
        events = _diff(previous, snapshot)
        previous_id = previous.get("snapshot_id") if isinstance(previous, dict) else None
        sync_id = _digest(
            "external_sync", [account_id, observed_at, previous_id, snapshot.snapshot_id]
        )
        receipt_path = self._receipts_dir / f"{sync_id}.json"
        recorded_event_ids = _recorded_event_ids(
            self._receipts_dir, exclude_path=receipt_path
        )
        events = tuple(event for event in events if event.event_id not in recorded_event_ids)
        receipt = ExternalBrokerSyncReceipt(
            schema_version="external_broker_sync_receipt.v1",
            sync_id=sync_id,
            broker="TOSS",
            account_id=account_id,
            observed_at=observed_at,
            previous_snapshot_id=previous_id,
            snapshot_id=snapshot.snapshot_id,
            events=events,
        )
        if self._precommit_guard is not None:
            self._precommit_guard()
        if self._precommit_hook is not None:
            self._precommit_hook(snapshot, receipt)
        # Receipt first: a crash after it cannot lose the position-change event.  Restart sees the
        # durable event_id and filters it before replacing the snapshot, so it also cannot duplicate.
        write_json(receipt_path, receipt.to_dict())
        write_json(self._snapshot_path, snapshot.to_dict())
        return TossSyncResult(snapshot=snapshot, receipt=receipt)
