"""Operator-typed manual holdings and capital context for advisory-only position review.

This is a **separate lane** from :mod:`trade.infra.external_position_annotations` /
``external_broker_snapshot``:

* key = ``symbol`` (there is no broker ``position_id`` — nothing here was observed at a broker),
* the record is what a person typed on the desk screen, so it is *claimed* cost basis, not a
  fill receipt; consumers must label it accordingly and never treat it as execution evidence,
* no account, no credential, no order field can enter this file.

Storage = one atomic JSON document (``data/state/manual_positions.json``) written through
:func:`trade.shared.utils.atomic_json.write_json`.  Decimal strings are preserved verbatim so a
hand-typed 평단 never round-trips through ``float``.  A damaged file fails loud (ValueError) —
it is never degraded to "no holdings", because silently forgetting a position the operator
entered would erase the very input the review depends on.
"""
from __future__ import annotations

import re
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path
from typing import Any

# 운영자 입력 검증기(finite>0 decimal 문자열·비어있지 않은 문자열·timezone 포함 ISO)는 같은
# stockbot.app operator-state 계열인 external_position_annotations 가 이미 소유한다 — 사본을 만들지
# 않고 그대로 재사용한다(원칙 3: 동일 기능 중복 생성 금지).
from stockbot.portfolio.external_position_annotations import _aware_iso, _decimal, _non_empty
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

_SCHEMA_VERSION = "manual_positions.v1"
_SYMBOL = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,31}")
_MARKETS = frozenset({"KR", "US"})


def normalize_symbol(value: object) -> str:
    """Return the canonical store key for *value* (uppercased, traversal/JSON-key safe).

    KR codes are digits and US tickers are uppercase, so uppercasing makes ``aapl`` and ``AAPL``
    the same holding instead of two silently divergent records.
    """
    text = _non_empty(value, "symbol").strip().upper()
    if _SYMBOL.fullmatch(text) is None:
        raise ValueError(f"unsafe manual position symbol: {value!r}")
    return text


def _market(value: object) -> str:
    text = _non_empty(value, "market").strip().upper()
    if text not in _MARKETS:
        raise ValueError(f"market must be one of {sorted(_MARKETS)}")
    return text


def _required_decimal(value: object, name: str) -> Decimal:
    """평단·수량은 없으면 판정 자체가 성립하지 않는다 — 빈 값을 0 으로 강등하지 않고 거절한다."""
    if value is None:
        raise ValueError(f"{name} is required")
    parsed = _decimal(value, name)
    if parsed is None:  # pragma: no cover -- _decimal only returns None for a None input
        raise ValueError(f"{name} is required")
    return parsed


def _optional_nonnegative_decimal(value: object, name: str) -> Decimal | None:
    """Parse optional decimal text that may be zero but never negative/non-finite."""
    if value is None:
        return None
    if not isinstance(value, str):
        raise ValueError(f"{name} must be a decimal string")
    try:
        parsed = Decimal(value)
    except ArithmeticError as exc:
        raise ValueError(f"{name} must be a decimal string") from exc
    if not parsed.is_finite() or parsed < 0:
        raise ValueError(f"{name} must be finite and non-negative")
    return parsed


@dataclass(frozen=True)
class ManualPosition:
    """One symbol's hand-entered holding.  Advisory input only — it grants no execution power."""

    symbol: str
    market: str
    avg_entry: Decimal
    quantity: Decimal
    stop: Decimal | None
    target: Decimal | None
    note: str | None
    updated_at: str
    # Account-level context for capital-aware advice.  Optional only for v1 records written before
    # this additive contract; the LLM advice route requires both before generating a new brief.
    capital_base: Decimal | None = None
    available_cash: Decimal | None = None

    def __post_init__(self) -> None:
        if self.symbol != normalize_symbol(self.symbol):
            raise ValueError("symbol must be the normalized store key")
        _market(self.market)
        for name in ("avg_entry", "quantity"):
            value = getattr(self, name)
            if not isinstance(value, Decimal) or not value.is_finite() or value <= 0:
                raise ValueError(f"{name} must be a finite positive Decimal")
        for name in ("stop", "target"):
            value = getattr(self, name)
            if value is not None and (
                not isinstance(value, Decimal) or not value.is_finite() or value <= 0
            ):
                raise ValueError(f"{name} must be a finite positive Decimal")
        if self.note is not None:
            _non_empty(self.note, "note")
        if (self.capital_base is None) != (self.available_cash is None):
            raise ValueError("capital_base and available_cash must be provided together")
        if self.capital_base is not None:
            if (
                not isinstance(self.capital_base, Decimal)
                or not self.capital_base.is_finite()
                or self.capital_base <= 0
            ):
                raise ValueError("capital_base must be a finite positive Decimal")
            if (
                not isinstance(self.available_cash, Decimal)
                or not self.available_cash.is_finite()
                or self.available_cash < 0
            ):
                raise ValueError("available_cash must be a finite non-negative Decimal")
            if self.available_cash > self.capital_base:
                raise ValueError("available_cash cannot exceed capital_base")
        _aware_iso(self.updated_at)

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "market": self.market,
            "avg_entry": str(self.avg_entry),
            "quantity": str(self.quantity),
            "stop": None if self.stop is None else str(self.stop),
            "target": None if self.target is None else str(self.target),
            "note": self.note,
            "updated_at": self.updated_at,
            "capital_base": (
                None if self.capital_base is None else str(self.capital_base)
            ),
            "available_cash": (
                None if self.available_cash is None else str(self.available_cash)
            ),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ManualPosition:
        if not isinstance(raw, dict):
            raise ValueError("manual position must be an object")
        return cls(
            symbol=normalize_symbol(raw.get("symbol")),
            market=_market(raw.get("market") or "KR"),
            avg_entry=_required_decimal(raw.get("avg_entry"), "avg_entry"),
            quantity=_required_decimal(raw.get("quantity"), "quantity"),
            stop=_decimal(raw.get("stop"), "stop"),
            target=_decimal(raw.get("target"), "target"),
            note=raw.get("note"),
            updated_at=_aware_iso(raw.get("updated_at")),
            capital_base=_decimal(raw.get("capital_base"), "capital_base"),
            available_cash=_optional_nonnegative_decimal(
                raw.get("available_cash"), "available_cash",
            ),
        )


class ManualPositionStore:
    """Atomic local state; no broker client, credential, or order capability."""

    def __init__(self, path: str | Path) -> None:
        self._path = Path(path)

    def _load(self) -> dict[str, ManualPosition]:
        raw = read_json_or_none(self._path)  # 손상 JSON = ValueError(fail-loud, 정상 강등 금지)
        if raw is None:
            return {}
        if not isinstance(raw, dict) or raw.get("schema_version") != _SCHEMA_VERSION:
            raise ValueError("unsupported manual position schema")
        records = raw.get("records")
        if not isinstance(records, dict):
            raise ValueError("manual position records must be an object")
        parsed = {key: ManualPosition.from_dict(item) for key, item in records.items()}
        if any(key != item.symbol for key, item in parsed.items()):
            raise ValueError("manual position record key does not match symbol")
        return parsed

    def _write(self, records: dict[str, ManualPosition]) -> None:
        write_json(self._path, {
            "schema_version": _SCHEMA_VERSION,
            "records": {key: records[key].to_dict() for key in sorted(records)},
        })

    def get(self, symbol: str) -> ManualPosition | None:
        return self._load().get(normalize_symbol(symbol))

    def all(self) -> tuple[ManualPosition, ...]:
        records = self._load()
        return tuple(records[key] for key in sorted(records))

    def put(self, position: ManualPosition) -> ManualPosition:
        records = self._load()
        records[position.symbol] = position
        self._write(records)
        return position

    def remove(self, symbol: str) -> bool:
        """Delete the record; return whether one existed (idempotent — repeat delete is False)."""
        key = normalize_symbol(symbol)
        records = self._load()
        if key not in records:
            return False
        records.pop(key)
        self._write(records)
        return True
