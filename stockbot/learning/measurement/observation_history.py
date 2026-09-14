"""DASH-4: daily observation history — accumulates per-candidate '왜 진입 안 됐나' across days.

Each observe pass records, per (trading_date, symbol), what the bot saw: the latest decision, the
blocking reasons (unmet activation confirmations + hard gate blocks) with running counts, whether
it EVER reached READY_ENTER that day, and the observed price range. This is the data substrate the
operator asked for ('그날 매수를 못했다면 왜 못했는지 ... 데이터가 쌓이고') and a cohort axis the Track2
regime-stratify (RG-M1) consumer can read once enough days accumulate.

Pure update (``update_observation_day``) + an atomic per-day JSON store. The store IS the
accumulator: a restart resumes from disk (load → update → save each pass), so no day is lost.
``WatchlistView`` (the dashboard projection of one observe pass) is reused as the input — it already
carries the decision / unmet / blocks / current price, so there is one source of truth for what an
observation means (no parallel re-derivation).
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field, replace
from pathlib import Path

from stockbot.shared.contracts.dashboard_state import WatchlistView
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

_SCHEMA_VERSION = 1
_DIRNAME = "observation_history"
READY_DECISION = "READY_ENTER"  # the decision string that means all entry precursors aligned


class ObservationHistoryError(Exception):
    """Raised when a persisted day file is present but untrustworthy (fail-closed on corruption)."""


def _min_opt(a: float | None, b: float | None) -> float | None:
    vals = [v for v in (a, b) if v is not None and math.isfinite(v)]
    return min(vals) if vals else None


def _max_opt(a: float | None, b: float | None) -> float | None:
    vals = [v for v in (a, b) if v is not None and math.isfinite(v)]
    return max(vals) if vals else None


@dataclass(frozen=True)
class ObservationRecord:
    """One candidate's accumulated observation for one trading day."""

    symbol: str
    trading_date: str
    passes: int                       # how many observe passes saw this symbol today
    first_seen_utc: str
    last_seen_utc: str
    last_decision: str                # latest pass's decision (READY_ENTER / WATCH / OBSERVING / BLOCKED)
    ever_ready: bool                  # reached READY_ENTER at least once today
    last_unmet: tuple[str, ...]       # latest pass's unmet activation confirmations
    last_blocks: tuple[str, ...]      # latest pass's hard gate blocks
    reason_counts: dict[str, int]     # running count of every blocking reason (unmet + block) seen
    last_price: float | None
    low_price: float | None           # min observed current price today
    high_price: float | None          # max observed current price today
    last_entry_meta: dict[str, object] | None = None
    last_intent_demoted_by: str | None = None
    intent_demote_counts: dict[str, int] = field(default_factory=dict)

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "trading_date": self.trading_date,
            "passes": self.passes,
            "first_seen_utc": self.first_seen_utc,
            "last_seen_utc": self.last_seen_utc,
            "last_decision": self.last_decision,
            "ever_ready": self.ever_ready,
            "last_unmet": list(self.last_unmet),
            "last_blocks": list(self.last_blocks),
            "reason_counts": dict(self.reason_counts),
            "last_price": self.last_price,
            "low_price": self.low_price,
            "high_price": self.high_price,
            "last_entry_meta": self.last_entry_meta,
            "last_intent_demoted_by": self.last_intent_demoted_by,
            "intent_demote_counts": dict(self.intent_demote_counts),
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, object]) -> ObservationRecord:
        try:
            raw_counts = d.get("reason_counts") or {}
            if not isinstance(raw_counts, Mapping):
                raise ObservationHistoryError("reason_counts is not an object")
            raw_demote_counts = d.get("intent_demote_counts", {})
            if not isinstance(raw_demote_counts, Mapping):
                raise ObservationHistoryError("intent_demote_counts is not an object")
            raw_last_demote = d.get("last_intent_demoted_by")
            if raw_last_demote is not None and not isinstance(raw_last_demote, str):
                raise ObservationHistoryError("last_intent_demoted_by is not a string or null")
            return cls(
                symbol=str(d["symbol"]),
                trading_date=str(d["trading_date"]),
                passes=int(d["passes"]),                       # type: ignore[arg-type]
                first_seen_utc=str(d["first_seen_utc"]),
                last_seen_utc=str(d["last_seen_utc"]),
                last_decision=str(d.get("last_decision", "")),
                ever_ready=bool(d.get("ever_ready", False)),
                last_unmet=tuple(str(x) for x in (d.get("last_unmet") or ())),
                last_blocks=tuple(str(x) for x in (d.get("last_blocks") or ())),
                reason_counts={str(k): int(v) for k, v in raw_counts.items()},  # type: ignore[arg-type]
                last_price=_opt_float(d.get("last_price")),
                low_price=_opt_float(d.get("low_price")),
                high_price=_opt_float(d.get("high_price")),
                last_entry_meta=(
                    dict(d["last_entry_meta"])
                    if isinstance(d.get("last_entry_meta"), Mapping) else None
                ),
                last_intent_demoted_by=raw_last_demote,
                intent_demote_counts={
                    str(k): int(v) for k, v in raw_demote_counts.items()  # type: ignore[arg-type]
                },
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise ObservationHistoryError(f"corrupt observation record: {exc}") from exc


def _opt_float(v: object) -> float | None:
    if v is None:
        return None
    f = float(v)  # type: ignore[arg-type]
    return f if math.isfinite(f) else None


def update_observation_day(
    prior: Mapping[str, ObservationRecord],
    watchlist: Sequence[WatchlistView],
    *,
    trading_date: str,
    now_utc: str,
) -> dict[str, ObservationRecord]:
    """Upsert the day's records with ONE observe pass (pure). Each symbol's pass count and reason
    counts accumulate; ``ever_ready`` latches True once READY_ENTER is seen; the price range widens.
    A symbol absent from this pass keeps its prior record unchanged (it was seen earlier today)."""
    out: dict[str, ObservationRecord] = dict(prior)
    for w in watchlist:
        ready = w.decision == READY_DECISION
        reasons = tuple(w.missing_confirmations) + tuple(w.hard_blocks)
        demote_reason = w.intent_demoted_by
        prev = out.get(w.symbol)
        if prev is None:
            out[w.symbol] = ObservationRecord(
                symbol=w.symbol, trading_date=trading_date, passes=1,
                first_seen_utc=now_utc, last_seen_utc=now_utc,
                last_decision=w.decision, ever_ready=ready,
                last_unmet=tuple(w.missing_confirmations), last_blocks=tuple(w.hard_blocks),
                reason_counts=dict.fromkeys(reasons, 1),
                last_price=w.current_price, low_price=w.current_price, high_price=w.current_price,
                last_entry_meta=w.entry_meta,
                last_intent_demoted_by=demote_reason,
                intent_demote_counts=({demote_reason: 1} if demote_reason is not None else {}),
            )
        else:
            counts = dict(prev.reason_counts)
            for r in reasons:
                counts[r] = counts.get(r, 0) + 1
            demote_counts = dict(prev.intent_demote_counts)
            if demote_reason is not None:
                demote_counts[demote_reason] = demote_counts.get(demote_reason, 0) + 1
            out[w.symbol] = replace(
                prev,
                passes=prev.passes + 1,
                last_seen_utc=now_utc,
                last_decision=w.decision,
                ever_ready=prev.ever_ready or ready,
                last_unmet=tuple(w.missing_confirmations),
                last_blocks=tuple(w.hard_blocks),
                reason_counts=counts,
                last_price=w.current_price,
                low_price=_min_opt(prev.low_price, w.current_price),
                high_price=_max_opt(prev.high_price, w.current_price),
                last_entry_meta=w.entry_meta,
                last_intent_demoted_by=demote_reason,
                intent_demote_counts=demote_counts,
            )
    return out


class ObservationHistoryStore:
    """Atomically persists one JSON file per trading day under <state_dir>/observation_history/."""

    def __init__(self, state_dir: str | Path) -> None:
        self._dir = Path(state_dir) / _DIRNAME

    def path_for(self, trading_date: str) -> Path:
        return self._dir / f"{trading_date}.json"

    def load(self, trading_date: str) -> dict[str, ObservationRecord]:
        """Load a day's records. Absent file -> {} (a fresh day). Corrupt -> raise (fail-closed)."""
        try:
            data = read_json_or_none(self.path_for(trading_date))
        except Exception as exc:  # not valid JSON -> NOT an empty day
            raise ObservationHistoryError(
                f"observation history for {trading_date} is not valid JSON: {exc}"
            ) from exc
        if data is None:
            return {}
        if not isinstance(data, dict):
            raise ObservationHistoryError(f"observation history {trading_date} is not an object")
        raw = data.get("records")
        if not isinstance(raw, dict):
            raise ObservationHistoryError(f"observation history {trading_date} 'records' is not an object")
        out: dict[str, ObservationRecord] = {}
        for sym, row in raw.items():
            if not isinstance(row, dict):
                raise ObservationHistoryError(f"observation record for {sym!r} is not an object")
            rec = ObservationRecord.from_dict(row)
            out[sym] = rec
        return out

    def save(self, trading_date: str, records: Mapping[str, ObservationRecord]) -> None:
        write_json(
            self.path_for(trading_date),
            {
                "version": _SCHEMA_VERSION,
                "trading_date": trading_date,
                "records": {sym: rec.to_dict() for sym, rec in records.items()},
            },
        )
