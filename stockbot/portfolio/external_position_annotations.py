"""Local-only operator annotations for manual external positions."""
from __future__ import annotations

import hashlib
import json
import re
from dataclasses import dataclass
from datetime import datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

_SCHEMA_VERSION = "external_position_annotations.v1"
_REQUEST_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}")


def _decimal(value: object, name: str) -> Decimal | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise ValueError(f"{name} must be a decimal string")
    try:
        parsed = Decimal(value)
    except InvalidOperation as exc:
        raise ValueError(f"{name} must be a decimal string") from exc
    if not parsed.is_finite() or parsed <= 0:
        raise ValueError(f"{name} must be finite and positive")
    return parsed


def _non_empty(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{name} must be non-empty")
    return value


def _aware_iso(value: object, name: str = "updated_at") -> str:
    parsed_value = _non_empty(value, name)
    try:
        parsed = datetime.fromisoformat(parsed_value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ValueError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError(f"{name} must include timezone")
    return parsed_value


@dataclass(frozen=True)
class ExternalPositionAnnotation:
    position_id: str
    symbol: str
    thesis: str
    strategy_tag: str | None
    stop: Decimal | None
    target: Decimal | None
    horizon: str | None
    updated_at: str

    def __post_init__(self) -> None:
        for name in ("position_id", "symbol", "thesis"):
            _non_empty(getattr(self, name), name)
        for name in ("strategy_tag", "horizon"):
            value = getattr(self, name)
            if value is not None and (not isinstance(value, str) or not value.strip()):
                raise ValueError(f"{name} must be non-empty when present")
        for name in ("stop", "target"):
            value = getattr(self, name)
            if value is not None and (
                not isinstance(value, Decimal) or not value.is_finite() or value <= 0
            ):
                raise ValueError(f"{name} must be a finite positive Decimal")
        _aware_iso(self.updated_at)

    def to_dict(self) -> dict[str, Any]:
        return {
            "position_id": self.position_id,
            "symbol": self.symbol,
            "thesis": self.thesis,
            "strategy_tag": self.strategy_tag,
            "stop": None if self.stop is None else str(self.stop),
            "target": None if self.target is None else str(self.target),
            "horizon": self.horizon,
            "updated_at": self.updated_at,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExternalPositionAnnotation:
        if not isinstance(raw, dict):
            raise ValueError("annotation must be an object")
        return cls(
            position_id=raw.get("position_id"),
            symbol=raw.get("symbol"),
            thesis=raw.get("thesis"),
            strategy_tag=raw.get("strategy_tag"),
            stop=_decimal(raw.get("stop"), "stop"),
            target=_decimal(raw.get("target"), "target"),
            horizon=raw.get("horizon"),
            updated_at=raw.get("updated_at"),
        )


class ExternalPositionAnnotationStore:
    """Atomic local state; no broker client or credential dependency."""

    def __init__(self, path: str | Path) -> None:
        self._path = Path(path)

    def _load_state(self) -> tuple[dict[str, ExternalPositionAnnotation], list[dict[str, Any]]]:
        raw = read_json_or_none(self._path)
        if raw is None:
            return {}, []
        if raw.get("schema_version") != _SCHEMA_VERSION:
            raise ValueError("unsupported external annotation schema")
        records = raw.get("records")
        if not isinstance(records, dict):
            raise ValueError("annotation records must be an object")
        parsed = {
            position_id: ExternalPositionAnnotation.from_dict(item)
            for position_id, item in records.items()
        }
        if any(key != item.position_id for key, item in parsed.items()):
            raise ValueError("annotation record key does not match position_id")
        history = raw.get("history", [])
        if not isinstance(history, list) or any(not isinstance(item, dict) for item in history):
            raise ValueError("annotation history must be an array of objects")
        seen_request_ids: set[str] = set()
        for item in history:
            request_id = self._request_id(item.get("request_id"))
            if request_id in seen_request_ids:
                raise ValueError("duplicate annotation request_id in history")
            seen_request_ids.add(request_id)
            action = item.get("action")
            if action not in {"UPSERT", "REMOVE"}:
                raise ValueError("unsupported annotation history action")
            _aware_iso(item.get("at"), "annotation history at")
            position_id = _non_empty(item.get("position_id"), "annotation history position_id")
            symbol = _non_empty(item.get("symbol"), "annotation history symbol")
            _non_empty(item.get("actor"), "annotation history actor")
            payload = item.get("annotation")
            if action == "REMOVE":
                if payload is not None:
                    raise ValueError("REMOVE annotation history must not contain annotation")
                continue
            annotation = ExternalPositionAnnotation.from_dict(payload)
            if annotation.position_id != position_id or annotation.symbol != symbol:
                raise ValueError("annotation history identity mismatch")
        return parsed, history

    def _write(
        self,
        records: dict[str, ExternalPositionAnnotation],
        history: list[dict[str, Any]],
    ) -> None:
        write_json(self._path, {
            "schema_version": _SCHEMA_VERSION,
            "records": {key: records[key].to_dict() for key in sorted(records)},
            "history": history,
        })

    @staticmethod
    def _request_id(value: str) -> str:
        if not isinstance(value, str) or _REQUEST_ID.fullmatch(value) is None:
            raise ValueError("unsafe annotation request_id")
        return value

    def get(self, position_id: str) -> ExternalPositionAnnotation | None:
        return self._load_state()[0].get(position_id)

    def all(self) -> tuple[ExternalPositionAnnotation, ...]:
        records, _history = self._load_state()
        return tuple(records[key] for key in sorted(records))

    def put(
        self,
        annotation: ExternalPositionAnnotation,
        *,
        request_id: str | None = None,
        actor: str = "local_operator",
    ) -> dict[str, Any]:
        records, history = self._load_state()
        actor = _non_empty(actor, "actor")
        default_id = "annotation-" + hashlib.sha256(
            json.dumps(annotation.to_dict(), sort_keys=True, separators=(",", ":")).encode()
        ).hexdigest()[:24]
        identity = self._request_id(request_id or default_id)
        existing = next((item for item in history if item.get("request_id") == identity), None)
        event = {
            "request_id": identity,
            "action": "UPSERT",
            "at": annotation.updated_at,
            "position_id": annotation.position_id,
            "symbol": annotation.symbol,
            "actor": actor,
            "annotation": annotation.to_dict(),
        }
        if existing is not None:
            if existing != event:
                raise ValueError("annotation request_id already exists with different payload")
            return existing
        records[annotation.position_id] = annotation
        history.append(event)
        self._write(records, history)
        return event

    def remove(
        self,
        position_id: str,
        *,
        symbol: str,
        updated_at: str,
        request_id: str,
        actor: str = "local_operator",
    ) -> dict[str, Any]:
        records, history = self._load_state()
        identity = self._request_id(request_id)
        position_id = _non_empty(position_id, "position_id")
        symbol = _non_empty(symbol, "symbol")
        updated_at = _aware_iso(updated_at)
        actor = _non_empty(actor, "actor")
        event = {
            "request_id": identity,
            "action": "REMOVE",
            "at": updated_at,
            "position_id": position_id,
            "symbol": symbol,
            "actor": actor,
            "annotation": None,
        }
        existing = next((item for item in history if item.get("request_id") == identity), None)
        if existing is not None:
            if existing != event:
                raise ValueError("annotation request_id already exists with different payload")
            return existing
        current = records.get(position_id)
        if current is not None and current.symbol != symbol:
            raise ValueError("annotation symbol does not match position")
        records.pop(position_id, None)
        history.append(event)
        self._write(records, history)
        return event
