"""The runner's HOT demand (``hot_demand.v1.json``) — the one Python reader of the intraday-needed set.

The Shadow runner writes ``<state-dir>/hot_demand.v1.json`` (``stock-host`` ``composition/hot_set.rs``,
atomic, rewritten on change and every 30 s): one entry per claim, ``{market, instrument_id, reason,
priority?, …}`` with the instrument as its venue symbol (``005930``, ``AAPL``). The set the intraday
consumers read is the minute-lane contract's: **holdings, orders, waiting entries and imminent
candidates** —

* ``OPEN_POSITION`` · ``PENDING_ORDER`` · ``PENDING_ENTRY`` (:data:`CORE_REASONS` — a lot, a working
  order, an entry being decided), and
* ``ENTRY_NEAR_CANDIDATE`` or ``STARTER_ENTRY`` whose scenario is ready (``priority`` 1 —
  :data:`READY_REASONS`); an observing candidate (``priority`` 2) is not in the set.

Callers: ``poll_adverse_disclosures`` (its targets), ``ingest_symbol_features`` (``kr_status_hot``) and
``scripts/ops/backfill_minute_bars.py`` (``--hot-demand``).

**As-of and staleness.** Every document's ``produced_at_ns`` is the as-of of what it states and is kept
(:attr:`HotDemand.produced_at_ns`, :attr:`HotDemand.as_of_ns`). A document older than :data:`STALE_NS`
(the producer went quiet — the runner is stopped) is still followed, never dropped: dropping the
protection of open positions because the producer stopped would be the worse error. It is said
(:attr:`HotDemand.notes`). An unreadable document or one that is not ``hot_demand.v1`` is an error
(:class:`HotDemandError`), never an empty set.
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from .fsio import read_json

SCHEMA = "hot_demand.v1"
#: Claims that hold or can take risk: a lot, a working order, an entry being decided.
CORE_REASONS = frozenset({"OPEN_POSITION", "PENDING_ORDER", "PENDING_ENTRY"})
#: Candidate claims that count only when the scenario is ready (``priority`` :data:`SCENARIO_READY`).
READY_REASONS = frozenset({"ENTRY_NEAR_CANDIDATE", "STARTER_ENTRY"})
SCENARIO_READY = 1
#: The runner rewrites the document every 30 s; older than this, its producer went quiet.
STALE_NS = 120 * 1_000_000_000


class HotDemandError(ValueError):
    """A ``--hot-demand`` path that is unreadable or not a ``hot_demand.v1`` document."""


def _check(doc: Mapping[str, Any]) -> None:
    if doc.get("schema") != SCHEMA:
        raise ValueError(f"not a {SCHEMA} document")


def targets_of(documents: Iterable[Mapping[str, Any]], market: str) -> list[str]:
    """The intraday-needed set of ``market`` (module doc): core claims and ready candidates, sorted."""
    out: set[str] = set()
    for doc in documents:
        _check(doc)
        for entry in doc.get("entries") or []:
            if entry.get("market") != market:
                continue
            reason = entry.get("reason")
            ready = reason in READY_REASONS and entry.get("priority") == SCENARIO_READY
            if reason in CORE_REASONS or ready:
                out.add(str(entry["instrument_id"]))
    return sorted(out)


def core_targets_of(documents: Iterable[Mapping[str, Any]], market: str) -> list[str]:
    """The :func:`targets_of` claims that hold risk or are being entered (:data:`CORE_REASONS`), sorted."""
    return sorted(
        {
            str(entry["instrument_id"])
            for doc in documents
            for entry in doc.get("entries") or []
            if entry.get("market") == market and entry.get("reason") in CORE_REASONS
        }
    )


def iso_ns(ns: int | None) -> str | None:
    """Nanoseconds since the epoch → UTC ISO (microseconds, no float rounding)."""
    if ns is None:
        return None
    return (datetime(1970, 1, 1, tzinfo=UTC) + timedelta(microseconds=ns // 1000)).isoformat()


@dataclass(frozen=True)
class HotDemand:
    """The documents read, in argument order, with each one's ``produced_at_ns`` and the staleness notes."""

    documents: tuple[Mapping[str, Any], ...]
    sources: tuple[str, ...]
    #: Per document (``None`` = the document states none — counted as stale).
    produced_at_ns: tuple[int | None, ...]
    notes: tuple[str, ...]

    @property
    def as_of_ns(self) -> int | None:
        """The newest ``produced_at_ns`` of the documents (``None`` = none states one)."""
        known = [ns for ns in self.produced_at_ns if ns is not None]
        return max(known) if known else None

    @property
    def as_of_utc(self) -> str | None:
        return iso_ns(self.as_of_ns)

    def targets(self, market: str) -> list[str]:
        return targets_of(self.documents, market)

    def core(self, market: str) -> list[str]:
        return core_targets_of(self.documents, market)

    def describe(self) -> str:
        """One log line: the documents and their as-of."""
        parts = [f"{source} produced_at {iso_ns(ns) or '없음'}" for source, ns in zip(
            self.sources, self.produced_at_ns, strict=True)]
        return "hot demand " + (" · ".join(parts) or "없음")


def read_hot_demand(paths: Iterable[str | Path], *, now_ns: int) -> HotDemand:
    """Reads every ``paths`` document (module doc). Raises :class:`HotDemandError` naming the path."""
    documents: list[Mapping[str, Any]] = []
    sources: list[str] = []
    produced: list[int | None] = []
    notes: list[str] = []
    for path in paths:
        doc = read_json(Path(path))
        if not isinstance(doc, dict):
            raise HotDemandError(f"hot demand unreadable: {path}")
        try:
            _check(doc)
        except ValueError as exc:
            raise HotDemandError(f"{path}: {exc}") from exc
        stamp = doc.get("produced_at_ns")
        at = int(stamp) if isinstance(stamp, int) and not isinstance(stamp, bool) else None
        if at is None or now_ns - at > STALE_NS:
            notes.append(f"{path}: stale hot demand — following the last set (produced_at {iso_ns(at) or '없음'})")
        documents.append(doc)
        sources.append(str(path))
        produced.append(at)
    return HotDemand(tuple(documents), tuple(sources), tuple(produced), tuple(notes))


__all__ = [
    "CORE_REASONS",
    "READY_REASONS",
    "SCENARIO_READY",
    "SCHEMA",
    "STALE_NS",
    "HotDemand",
    "HotDemandError",
    "core_targets_of",
    "iso_ns",
    "read_hot_demand",
    "targets_of",
]
