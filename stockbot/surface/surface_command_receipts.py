"""Durable typed request/receipt ledger for operator surface commands."""
from __future__ import annotations

from dataclasses import dataclass, replace
from datetime import datetime
from enum import StrEnum
from pathlib import Path

from stockbot.shared.contracts.watchlist import WatchlistRegistrationProvenance
from stockbot.shared.paths import surface_command_receipt_path, surface_command_receipts_dir
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

SCHEMA_VERSION = "surface_command_receipt.v1"


class CommandReceiptError(ValueError):
    pass


class CommandAction(StrEnum):
    ADD_WATCHLIST = "ADD_WATCHLIST"
    REMOVE_WATCHLIST_ONLY = "REMOVE_WATCHLIST_ONLY"
    REMOVE_WATCHLIST = "REMOVE_WATCHLIST_ONLY"  # source-compatible alias; persisted value is explicit
    UPDATE_WATCHLIST_NOTE = "UPDATE_WATCHLIST_NOTE"
    SET_WATCHLIST_CLASSIFICATION = "SET_WATCHLIST_CLASSIFICATION"
    SET_WATCHLIST_ACTION_STATE = "SET_WATCHLIST_ACTION_STATE"


class CommandReceiptStatus(StrEnum):
    PENDING = "PENDING"
    APPLIED = "APPLIED"
    REJECTED = "REJECTED"
    DROPPED = "DROPPED"
    UNKNOWN = "UNKNOWN"  # projection-only timeout state; never persisted by transition()


_TERMINAL = frozenset({
    CommandReceiptStatus.APPLIED,
    CommandReceiptStatus.REJECTED,
    CommandReceiptStatus.DROPPED,
})


def _aware_iso(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise CommandReceiptError(f"{name} must be a non-empty ISO-8601 string")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise CommandReceiptError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise CommandReceiptError(f"{name} must include timezone")
    return value


@dataclass(frozen=True)
class SurfaceCommandReceipt:
    request_id: str
    action: CommandAction
    actor: str
    symbol: str
    created_at: str
    status: CommandReceiptStatus = CommandReceiptStatus.PENDING
    reason: str | None = None
    note: str | None = None
    classification: str | None = None
    action_state: str | None = None
    registration_provenance: WatchlistRegistrationProvenance | None = None
    completed_at: str | None = None
    detail: str | None = None
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.schema_version != SCHEMA_VERSION:
            raise CommandReceiptError("unsupported command receipt schema")
        try:
            surface_command_receipt_path(Path("."), self.request_id)
        except ValueError as exc:
            raise CommandReceiptError(str(exc)) from exc
        if not isinstance(self.action, CommandAction):
            raise CommandReceiptError("action must be CommandAction")
        if not isinstance(self.status, CommandReceiptStatus):
            raise CommandReceiptError("status must be CommandReceiptStatus")
        if not self.actor.strip() or not self.symbol.strip():
            raise CommandReceiptError("actor and symbol are required")
        _aware_iso(self.created_at, "created_at")
        if self.status is CommandReceiptStatus.PENDING:
            if self.completed_at is not None:
                raise CommandReceiptError("PENDING receipt cannot have completed_at")
        elif self.status in _TERMINAL:
            _aware_iso(self.completed_at, "completed_at")
        else:
            raise CommandReceiptError("UNKNOWN is projection-only and cannot be persisted")
        if self.note is not None and len(self.note) > 1000:
            raise CommandReceiptError("note exceeds 1000 characters")
        if self.classification is not None and len(self.classification) > 64:
            raise CommandReceiptError("classification exceeds 64 characters")
        if self.action_state is not None and len(self.action_state) > 64:
            raise CommandReceiptError("action_state exceeds 64 characters")
        if self.registration_provenance is not None:
            if self.action is not CommandAction.ADD_WATCHLIST:
                raise CommandReceiptError(
                    "registration provenance is only valid for ADD_WATCHLIST"
                )
            if self.registration_provenance.symbol != self.symbol:
                raise CommandReceiptError(
                    "registration provenance symbol must match command symbol"
                )

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "request_id": self.request_id,
            "action": self.action.value,
            "actor": self.actor,
            "symbol": self.symbol,
            "created_at": self.created_at,
            "status": self.status.value,
            "reason": self.reason,
            "note": self.note,
            "classification": self.classification,
            "action_state": self.action_state,
            "registration_provenance": (
                self.registration_provenance.to_dict()
                if self.registration_provenance is not None else None
            ),
            "completed_at": self.completed_at,
            "detail": self.detail,
        }

    @classmethod
    def from_dict(cls, raw: object) -> SurfaceCommandReceipt:
        if not isinstance(raw, dict):
            raise CommandReceiptError("command receipt must be an object")
        try:
            return cls(
                schema_version=raw.get("schema_version"),
                request_id=str(raw["request_id"]),
                action=CommandAction(str(raw["action"])),
                actor=str(raw["actor"]),
                symbol=str(raw["symbol"]),
                created_at=str(raw["created_at"]),
                status=CommandReceiptStatus(str(raw["status"])),
                reason=None if raw.get("reason") is None else str(raw["reason"]),
                note=None if raw.get("note") is None else str(raw["note"]),
                classification=(
                    None if raw.get("classification") is None else str(raw["classification"])
                ),
                action_state=(
                    None if raw.get("action_state") is None else str(raw["action_state"])
                ),
                registration_provenance=(
                    None
                    if raw.get("registration_provenance") is None
                    else WatchlistRegistrationProvenance.from_dict(raw["registration_provenance"])
                ),
                completed_at=(
                    None if raw.get("completed_at") is None else str(raw["completed_at"])
                ),
                detail=None if raw.get("detail") is None else str(raw["detail"]),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise CommandReceiptError(f"corrupt command receipt: {exc}") from exc


@dataclass(frozen=True)
class SurfaceCommandReceiptCatalog:
    receipts: tuple[SurfaceCommandReceipt, ...]
    errors: tuple[tuple[str, str], ...]


class SurfaceCommandReceiptStore:
    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)

    def load(self, request_id: str) -> SurfaceCommandReceipt | None:
        raw = read_json_state(surface_command_receipt_path(self._state_dir, request_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise CommandReceiptError(f"unreadable receipt: {request_id}")
        receipt = SurfaceCommandReceipt.from_dict(raw)
        if receipt.request_id != request_id:
            raise CommandReceiptError("receipt request_id does not match filename")
        return receipt

    def create_pending(self, receipt: SurfaceCommandReceipt) -> SurfaceCommandReceipt:
        if receipt.status is not CommandReceiptStatus.PENDING:
            raise CommandReceiptError("create_pending requires PENDING")
        existing = self.load(receipt.request_id)
        if existing is not None:
            request_fields = (
                "request_id", "action", "actor", "symbol", "created_at",
                "reason", "note", "classification", "action_state", "schema_version",
                "registration_provenance",
            )
            if any(getattr(existing, name) != getattr(receipt, name) for name in request_fields):
                raise CommandReceiptError("request_id already exists with different payload")
            return existing
        write_json(surface_command_receipt_path(self._state_dir, receipt.request_id), receipt.to_dict())
        return receipt

    def transition(
        self,
        request_id: str,
        status: CommandReceiptStatus,
        *,
        completed_at: str,
        detail: str | None = None,
    ) -> SurfaceCommandReceipt:
        if status not in _TERMINAL:
            raise CommandReceiptError("transition status must be terminal")
        current = self.load(request_id)
        if current is None:
            raise CommandReceiptError(f"receipt not found: {request_id}")
        if current.status in _TERMINAL:
            return current
        updated = replace(current, status=status, completed_at=completed_at, detail=detail)
        write_json(surface_command_receipt_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def load_all(self) -> SurfaceCommandReceiptCatalog:
        root = surface_command_receipts_dir(self._state_dir)
        if not root.exists():
            return SurfaceCommandReceiptCatalog((), ())
        receipts: list[SurfaceCommandReceipt] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("*.json")):
            try:
                receipt = self.load(path.stem)
            except (CommandReceiptError, ValueError) as exc:
                errors.append((path.name, str(exc)[:300]))
                continue
            if receipt is not None:
                receipts.append(receipt)
        return SurfaceCommandReceiptCatalog(tuple(receipts), tuple(errors))


__all__ = [
    "CommandAction",
    "CommandReceiptError",
    "CommandReceiptStatus",
    "SurfaceCommandReceipt",
    "SurfaceCommandReceiptCatalog",
    "SurfaceCommandReceiptStore",
]
