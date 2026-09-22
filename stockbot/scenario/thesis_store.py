"""Durable watchlist THESIS store (scanner-side, trade-inert) — W1.

The centerpiece of the multi-day watchlist: track a growth/noteworthy symbol's thesis ACROSS
DAYS (first_seen, days_tracked, maturation state, score history) so "어제 watching이던 종목" is
not lost when it drops out of one day's scan. V3's candidates are otherwise stateless daily files
(scan_orchestrator overwrites each scan) and ActivationState is per-tick (no persistence) — this
store is the durable thesis layer that bridges those.

ARCHITECTURE (load-bearing):
  - **scanner-private**: this file lives under a v3_discord-owned state dir; the TRADER never reads
    it (no second cross-process boundary — architecture.md keeps the boundary at shared/candidates).
    The trader learns "ready" only through the EXISTING candidate file, never thesis.
  - **trade-inert (원칙 G)**: thesis state is an OBSERVATION/measurement tag written AFTER candidate
    selection. It does NOT influence ranking/emission/entry until forward edge is proven (≥2 disjoint
    thesis cohorts pass probation). family_scores stay empty; the ranker output is byte-identical with
    or without a populated thesis store.
  - **idempotent under re-scan / lost-update**: ``days_tracked`` is DERIVED from the
    ``seen_trading_dates`` set, never an in-place increment, so two overlapping same-day scans
    (PREMARKET + INTRADAY) re-deriving from the same prior file cannot double-count a day.

Mirrors the trade/manage/position_store.py durable pattern exactly: frozen dataclasses +
explicit to_dict/from_dict (re-validating) + schema-versioned atomic JSON (root field ``"version"``)
+ fail-loud load (absent → empty/cold; corrupt or wrong-version → raise).

Pure: stdlib + atomic_json only; no upward imports, no trader coupling.
"""
from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import date, datetime
from enum import StrEnum
from pathlib import Path

from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

__all__ = [
    "MAX_SCORE_HISTORY",
    "ThesisRecord",
    "ThesisScorePoint",
    "ThesisState",
    "ThesisStoreError",
    "WatchlistStore",
]

_THESIS_SCHEMA_VERSION = 1                 # independent of candidate.v1 AND position_store v3
_THESIS_FILENAME = "thesis_by_symbol.json"
# Retention cap on a record's score_history (bounds file growth). The store does NOT trim —
# the W2 updater (thesis_tracker.update_thesis_tracking) is the single consumer that trims to
# this cap when appending. Public so the tracker reads one source of truth, not a private dup.
MAX_SCORE_HISTORY = 30


class ThesisStoreError(Exception):
    """The thesis file is malformed in a way that must NOT be silently treated as cold/empty.

    Raised on corrupt JSON, a wrong/unknown schema version, or a record that fails its invariants —
    so a tampered/garbage file fails loud (matching position_store's StateStoreError contract)
    rather than abandoning the durable thesis history.
    """


class ThesisState(StrEnum):
    WATCHING = "WATCHING"   # tracked, thesis maturing
    READY = "READY"         # maturation criteria met (LABEL ONLY — not a buy signal, 원칙 G)
    RETIRED = "RETIRED"     # stale or thesis-broken; kept for measurement cohorts, no ranking influence


def _require_date(value: object, field_name: str) -> str:
    """ISO date string (YYYY-MM-DD); raise ThesisStoreError on anything else (fail-loud)."""
    s = "" if value is None else str(value)
    try:
        date.fromisoformat(s)
    except ValueError as exc:
        raise ThesisStoreError(f"{field_name} must be an ISO date, got {value!r}") from exc
    return s


def _require_aware_utc(value: object, field_name: str) -> str:
    """tz-aware ISO datetime string; raise on naive/garbage.

    The ``*_at_utc`` fields anchor the thesis-cohort look-ahead gate (M1), so a naive timestamp —
    which the forward measurement cannot compare against a tz-aware session boundary — is rejected
    at the store boundary, not silently carried into a look-ahead leak.
    """
    s = "" if value is None else str(value)
    try:
        dt = datetime.fromisoformat(s)
    except ValueError as exc:
        raise ThesisStoreError(f"{field_name} must be an ISO datetime, got {value!r}") from exc
    if dt.tzinfo is None:
        raise ThesisStoreError(f"{field_name} must be tz-aware, got naive {value!r}")
    return s


@dataclass(frozen=True)
class ThesisScorePoint:
    """One scan's observation of a tracked symbol (append-only audit + measurement input)."""

    trading_date: str               # the scan's trading_date (NOT created_at) — ISO date
    observed_at_utc: str            # the scan's created_at_utc — tz-aware (look-ahead anchor)
    scan_mode: str                  # legacy candidate.v1 enum: PREMARKET / INTRADAY / CLOSE
    rank: int
    context_score: float
    intraday_potential_score: float
    engine_votes_summary: tuple[str, ...] = ()   # dedup'd engine_votes tags (audit trail)
    # ScanProfile identity (SCAN-2): finer than scan_mode — NXT_AFTER & CLOSE_REVIEW BOTH fold to
    # scan_mode="CLOSE", NXT_PRE & PREMARKET_DAILY both to "PREMARKET". The updater keys score_history
    # upsert on (trading_date, scan_profile or scan_mode) so same-day NXT vs regular scans don't
    # overwrite each other's point. Optional/additive: "" for legacy/on-demand files (falls back to mode).
    scan_profile: str = ""

    def __post_init__(self) -> None:
        _require_date(self.trading_date, "trading_date")
        _require_aware_utc(self.observed_at_utc, "observed_at_utc")
        if self.rank < 0:
            raise ThesisStoreError(f"rank must be >= 0, got {self.rank}")

    def to_dict(self) -> dict:
        return {
            "trading_date": self.trading_date,
            "observed_at_utc": self.observed_at_utc,
            "scan_mode": self.scan_mode,
            "rank": self.rank,
            "context_score": self.context_score,
            "intraday_potential_score": self.intraday_potential_score,
            "engine_votes_summary": list(self.engine_votes_summary),
            "scan_profile": self.scan_profile,
        }

    @classmethod
    def from_dict(cls, d: dict) -> ThesisScorePoint:
        if not isinstance(d, dict):
            raise ThesisStoreError(f"score point is not an object: {d!r}")
        try:
            return cls(
                trading_date=str(d["trading_date"]),
                observed_at_utc=str(d["observed_at_utc"]),
                scan_mode=str(d.get("scan_mode", "")),
                rank=int(d["rank"]),
                context_score=float(d["context_score"]),
                intraday_potential_score=float(d["intraday_potential_score"]),
                engine_votes_summary=tuple(str(t) for t in d.get("engine_votes_summary", [])),
                scan_profile=str(d.get("scan_profile", "")),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise ThesisStoreError(f"corrupt score point {d!r}: {exc}") from exc


@dataclass(frozen=True)
class ThesisRecord:
    """A symbol's durable multi-day thesis.

    ``days_tracked`` is a DERIVED property over ``seen_trading_dates`` (a set), never a stored
    counter — so re-deriving from the same prior file under two overlapping same-day scans is
    idempotent (no double-count, no lost-update corruption from atomic-rename-only writes).
    """

    symbol: str
    first_seen: str                 # ISO date — set ONCE, never overwritten
    first_seen_at_utc: str          # tz-aware — the look-ahead anchor for thesis-cohort measurement
    last_seen: str                  # ISO date — latest trading_date seen
    seen_trading_dates: tuple[str, ...]   # distinct trading dates; days_tracked = len(set(...))
    state: ThesisState
    thesis_text: str
    score_history: tuple[ThesisScorePoint, ...] = ()
    last_updated_utc: str = ""

    def __post_init__(self) -> None:
        if not self.symbol:
            raise ThesisStoreError("symbol required")
        if not isinstance(self.state, ThesisState):
            raise ThesisStoreError(f"state must be ThesisState, got {self.state!r}")
        _require_date(self.first_seen, "first_seen")
        _require_aware_utc(self.first_seen_at_utc, "first_seen_at_utc")
        _require_date(self.last_seen, "last_seen")
        if not self.seen_trading_dates:
            raise ThesisStoreError(f"{self.symbol}: seen_trading_dates must be non-empty")
        for d in self.seen_trading_dates:
            _require_date(d, "seen_trading_dates element")
        if self.last_updated_utc:
            _require_aware_utc(self.last_updated_utc, "last_updated_utc")

    @property
    def days_tracked(self) -> int:
        """Distinct trading days this thesis has been observed (>= 1). DERIVED — idempotent."""
        return len(set(self.seen_trading_dates))

    def to_dict(self) -> dict:
        return {
            "symbol": self.symbol,
            "first_seen": self.first_seen,
            "first_seen_at_utc": self.first_seen_at_utc,
            "last_seen": self.last_seen,
            "seen_trading_dates": list(self.seen_trading_dates),
            "state": self.state.value,
            "thesis_text": self.thesis_text,
            "score_history": [p.to_dict() for p in self.score_history],
            "last_updated_utc": self.last_updated_utc,
        }

    @classmethod
    def from_dict(cls, d: dict) -> ThesisRecord:
        if not isinstance(d, dict):
            raise ThesisStoreError(f"thesis record is not an object: {d!r}")
        raw_state = str(d.get("state", ""))
        try:
            state = ThesisState(raw_state)
        except ValueError as exc:
            raise ThesisStoreError(f"unknown thesis state {raw_state!r}") from exc
        try:
            return cls(
                symbol=str(d["symbol"]),
                first_seen=str(d["first_seen"]),
                first_seen_at_utc=str(d["first_seen_at_utc"]),
                last_seen=str(d["last_seen"]),
                seen_trading_dates=tuple(str(x) for x in d["seen_trading_dates"]),
                state=state,
                thesis_text=str(d.get("thesis_text", "")),
                score_history=tuple(
                    ThesisScorePoint.from_dict(p) for p in d.get("score_history", [])
                ),
                last_updated_utc=str(d.get("last_updated_utc", "")),
            )
        except (KeyError, TypeError) as exc:
            raise ThesisStoreError(f"corrupt thesis record {d.get('symbol')!r}: {exc}") from exc


class WatchlistStore:
    """Atomically persists + loads the per-symbol thesis map under a scanner-owned state dir."""

    def __init__(self, state_dir: str | Path) -> None:
        self._path = Path(state_dir) / _THESIS_FILENAME

    @property
    def path(self) -> Path:
        return self._path

    def save(self, records: dict[str, ThesisRecord]) -> None:
        """Atomically persist the thesis map. Key MUST equal record.symbol (caught on load too)."""
        # S8-H persist boundary: refused after cutover; a transient probe error retries once.
        from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
        require_legacy_authority_for_protective_write()
        write_json(
            self._path,
            {
                "version": _THESIS_SCHEMA_VERSION,
                "thesis": {sym: rec.to_dict() for sym, rec in records.items()},
            },
        )

    def load(self) -> dict[str, ThesisRecord]:
        """Load the thesis map. Absent file → {} (cold: first scan ever). Corrupt / wrong-version →
        ThesisStoreError (fail-loud — a tampered file must not be silently treated as 'no theses',
        which would erase the durable multi-day history).
        """
        try:
            data = read_json_or_none(self._path)
        except (json.JSONDecodeError, UnicodeDecodeError) as exc:
            raise ThesisStoreError(f"thesis file is not valid JSON ({self._path}): {exc}") from exc
        except OSError as exc:
            # Non-missing IO faults (permission-denied / is-a-directory / read error). Missing files
            # are already absorbed by read_json_or_none → None; any other OSError is a real fault that
            # must fail loud (fail-loud 계약 타입 보존), not be misread as 'no theses' (would erase the
            # durable multi-day history).
            raise ThesisStoreError(f"thesis file could not be read ({self._path}): {exc}") from exc
        if data is None:
            return {}
        if not isinstance(data, dict):
            raise ThesisStoreError(f"thesis file is not a JSON object: {self._path}")
        version = data.get("version")
        if version != _THESIS_SCHEMA_VERSION:
            raise ThesisStoreError(
                f"thesis schema version {version!r} != expected {_THESIS_SCHEMA_VERSION} "
                f"({self._path}) — refusing to load an unrecognized thesis file"
            )
        raw = data.get("thesis")
        if not isinstance(raw, dict):
            raise ThesisStoreError(f"thesis 'thesis' is not an object: {self._path}")
        records: dict[str, ThesisRecord] = {}
        for sym, row in raw.items():
            rec = ThesisRecord.from_dict(row)
            if rec.symbol != sym:
                raise ThesisStoreError(
                    f"thesis key {sym!r} != record symbol {rec.symbol!r} (corrupt store)"
                )
            records[sym] = rec
        return records
