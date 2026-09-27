"""``acc_inputs.v1`` — the per-instrument inputs of ``STRATEGY.md`` §3-2 HIDDEN_GEM, one immutable
snapshot per producer run (``jobs/ingest_acc_inputs.py``).

The host reads these files (``rust/stock-host/src/composition/acc_inputs.rs`` — that module's doc is
the wire contract) and grades them with the Rust kernel ``stock_strategy::accumulate``. **Nothing here
judges a condition**: the producer transports dated facts (statements, report dates, disclosures,
flows, releases) and the span over which each source is complete; windows, thresholds and the
readings the canon leaves open are the kernel's.

Every input is one of::

    {"status": "PRESENT", "quality": "HEALTHY" | "DEGRADED", ...}
    {"status": "MISSING", "reason": "..."}        # the producer ran and could not produce it
    {"status": "UNSUPPORTED", "reason": "..."}    # no source exists for it in this market

— an absent value is a status, never a zero. Amounts are whole units of the statement currency
(``int``), EPS is exact ``{"raw": int, "scale": int}``.
"""

from __future__ import annotations

from collections.abc import Mapping
from decimal import Decimal
from typing import Any

SCHEMA = "acc_inputs.v1"
SUFFIX = ".acc_inputs.v1.json"
PRODUCER = "stockbot_io.jobs.ingest_acc_inputs"
VERSION = "1.0.0"
QUALITIES = frozenset({"HEALTHY", "DEGRADED"})


def present(quality: str, **body: Any) -> dict[str, Any]:
    if quality not in QUALITIES:
        raise ValueError(f"a present input is HEALTHY or DEGRADED, not {quality!r}")
    return {"status": "PRESENT", "quality": quality, **body}


def missing(reason: str) -> dict[str, Any]:
    if not reason.strip():
        raise ValueError("a missing input states why")
    return {"status": "MISSING", "reason": reason}


def unsupported(reason: str) -> dict[str, Any]:
    if not reason.strip():
        raise ValueError("an unsupported input states why")
    return {"status": "UNSUPPORTED", "reason": reason}


def feed(
    complete_from: str, complete_through: str, records: list[Any], quality: str = "HEALTHY"
) -> dict[str, Any]:
    """A dated feed complete over ``[complete_from, complete_through]``."""
    if complete_from > complete_through:
        raise ValueError("complete_from is after complete_through")
    return present(
        quality, complete_from=complete_from, complete_through=complete_through, records=records
    )


def exact_eps(value: Decimal | None) -> dict[str, int] | None:
    """An EPS as ``{"raw", "scale"}`` exactly (``Decimal("1234.5")`` → raw 12345, scale 1)."""
    if value is None or not value.is_finite():
        return None
    exponent = value.normalize().as_tuple().exponent
    scale = max(0, -int(exponent))
    raw = int(value.scaleb(scale).to_integral_exact())
    if scale > 18 or not -(2**63) <= raw < 2**63:
        return None
    return {"raw": raw, "scale": scale}


def document(
    *,
    market: str,
    as_of_date: str,
    as_of_ns: int,
    produced_at_ns: int,
    sources: list[Mapping[str, Any]],
    defaults: Mapping[str, Any],
    instruments: Mapping[str, Mapping[str, Any]],
) -> dict[str, Any]:
    if market not in {"KR", "US"}:
        raise ValueError(f"market {market!r}")
    if produced_at_ns < as_of_ns or as_of_ns <= 0:
        raise ValueError("produced_at_ns precedes as_of_ns")
    return {
        "schema": SCHEMA,
        "market": market,
        "as_of_date": as_of_date,
        "as_of_ns": as_of_ns,
        "produced_at_ns": produced_at_ns,
        "producer": {"job": PRODUCER, "version": VERSION},
        "sources": [dict(source) for source in sources],
        "defaults": dict(defaults),
        "instruments": {key: dict(value) for key, value in sorted(instruments.items())},
    }


def file_name(as_of_date: str, produced_at_ns: int) -> str:
    """``<as_of_date>.<produced_at_ns>.acc_inputs.v1.json`` — the reader checks this name."""
    return f"{as_of_date}.{produced_at_ns}{SUFFIX}"


__all__ = [
    "SCHEMA",
    "SUFFIX",
    "document",
    "exact_eps",
    "feed",
    "file_name",
    "missing",
    "present",
    "unsupported",
]
