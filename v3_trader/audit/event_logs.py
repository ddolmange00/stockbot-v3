"""Audit log writers + the MissedWinner contract.

Each log is a type-segregated JSONL file under a single log directory. The
writer appends one line per event via engine.shared.utils.atomic_json.append_jsonl.
Records carry run_id provenance (memory feedback-traceability). No secrets ever
reach these files — the source artifacts' to_dict() are already secret-free.

MissedWinner records a candidate that did NOT result in an entry (declined at
the entry decision, or armed/queued but never triggered before session end).
Its purpose is the Phase 4 over-blocking feedback loop: if high-conviction
candidates are repeatedly missed and then run up, hard blocks may be too
strict. The forward-return ("was it actually a winner?") join is computed in
Phase 4 from price history; this log only captures the miss + a reference
price baseline at miss time.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path
from typing import Any

from engine.entry.execution.paper_broker import PaperFill
from engine.shared.contracts.entry_decision_schema import EntryAction, EntryDecision
from engine.shared.utils.atomic_json import append_jsonl
from engine.shared.utils.time_utils import utc_now_iso
from v3_trader.position.models import ManageResult

ENTRY_DECISION_LOG = "entry_decision_log.jsonl"
POSITION_ACTION_LOG = "position_action_log.jsonl"
PAPER_ORDER_LOG = "paper_order_log.jsonl"
MISSED_WINNER_LOG = "missed_winner_log.jsonl"

MISSED_WINNER_SCHEMA = "missed_winner.v1"


class MissReason(StrEnum):
    """Why a candidate never became a position."""

    ENTRY_REJECT = "ENTRY_REJECT"        # EntryDecider returned REJECT
    ENTRY_BLOCK = "ENTRY_BLOCK"          # RiskEngine hard block -> BLOCK
    EXPIRED_WATCHING = "EXPIRED_WATCHING"  # armed, never triggered before session end
    EXPIRED_QUEUED = "EXPIRED_QUEUED"    # in pullback queue, pullback never came


class MissedWinnerError(ValueError):
    pass


@dataclass(frozen=True)
class MissedWinner:
    schema_version: str
    run_id: str
    logged_at_utc: str
    trading_date: str
    symbol: str
    candidate_type: str    # primary candidate_type (horizon) — Phase 4 picks the return window by this
    reason: MissReason
    detail: str            # specific hard_block code / reject reason / ""
    reference_price: float  # price baseline at miss time (Phase 4 forward-return anchor).
    # For ENTRY_REJECT/ENTRY_BLOCK = the declined EntryDecision.entry_price. For EXPIRED_*
    # misses (no EntryDecision) the caller passes the INTENDED trigger level — resistance/
    # orb_high for WATCHING, the queued limit_price for QUEUED — i.e. the price we would have
    # entered at, so forward-return measures real foregone alpha (Quant review 2026-05-29).
    rank: int              # scanner rank — weights which misses cost the most
    # scanner selection score(= scout_score_v0, 측정 실신호). ⚠️"conviction"이 아님 — Stage-1은
    # 측정 전이라 calibrated conviction이 없다(매직 가중합 폐기). 높은 selection-score miss가
    # 달리면 비싼 miss라는 약한 우선순위 신호로만 사용(거래 gate 아님).
    context_score: float

    def __post_init__(self) -> None:
        if self.schema_version != MISSED_WINNER_SCHEMA:
            raise MissedWinnerError(
                f"schema_version must be {MISSED_WINNER_SCHEMA!r}, got {self.schema_version!r}"
            )
        if not self.run_id.strip():
            raise MissedWinnerError("run_id must be non-empty (provenance)")
        if not self.symbol.strip():
            raise MissedWinnerError("symbol must be non-empty")
        if not self.candidate_type.strip():
            raise MissedWinnerError("candidate_type must be non-empty (Phase 4 horizon)")
        if not isinstance(self.reason, MissReason):
            raise MissedWinnerError(f"reason must be MissReason, got {self.reason!r}")
        if not math.isfinite(self.reference_price) or self.reference_price <= 0.0:
            raise MissedWinnerError(
                f"reference_price must be finite and > 0, got {self.reference_price}"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "run_id": self.run_id,
            "logged_at_utc": self.logged_at_utc,
            "trading_date": self.trading_date,
            "symbol": self.symbol,
            "candidate_type": self.candidate_type,
            "reason": self.reason.value,
            "detail": self.detail,
            "reference_price": self.reference_price,
            "rank": self.rank,
            "context_score": self.context_score,
        }

    @classmethod
    def from_entry_decision(
        cls,
        decision: EntryDecision,
        *,
        candidate_type: str,
        rank: int,
        context_score: float,
        logged_at_utc: str | None = None,
    ) -> MissedWinner:
        """Build a miss record from a declining EntryDecision (REJECT / BLOCK).

        reference_price is the decision's entry_price — the price observed when
        the bot declined, the baseline for a later forward-return judgement.
        `candidate_type` must be supplied by the caller: EntryDecision does not
        carry the horizon, but Phase 4 needs it to pick a return window.
        """
        if decision.action == EntryAction.BLOCK:
            reason = MissReason.ENTRY_BLOCK
            detail = decision.hard_block or ""
        elif decision.action == EntryAction.REJECT:
            reason = MissReason.ENTRY_REJECT
            detail = decision.reason
        else:
            raise MissedWinnerError(
                f"from_entry_decision expects REJECT/BLOCK, got {decision.action.value}"
            )
        return cls(
            schema_version=MISSED_WINNER_SCHEMA,
            run_id=decision.run_id,
            logged_at_utc=logged_at_utc or utc_now_iso(),
            trading_date=decision.trading_date,
            symbol=decision.symbol,
            candidate_type=candidate_type,
            reason=reason,
            detail=detail,
            reference_price=decision.entry_price,
            rank=rank,
            context_score=context_score,
        )


class EventLogWriter:
    """Appends paper-loop events to type-segregated JSONL files in `log_dir`.

    entry_decision / position_action / paper_order are genuine event streams:
    every record is a distinct audit fact and is always written. missed_winner
    is the exception — the same candidate can be re-declined every tick while
    armed, which would flood the log, so it is deduplicated first-wins per
    (symbol, trading_date, reason) within this writer's lifetime (Quant review
    2026-05-29). append_jsonl is append-only and cannot upsert, so first-wins
    (the price baseline when the opportunity first appeared) is the contract.
    """

    def __init__(self, log_dir: str | Path) -> None:
        self._dir = Path(log_dir)
        self._missed_seen: set[tuple[str, str, str]] = set()

    def entry_decision(self, decision: EntryDecision) -> None:
        append_jsonl(self._dir / ENTRY_DECISION_LOG, decision.to_dict())

    def position_action(self, result: ManageResult) -> None:
        append_jsonl(self._dir / POSITION_ACTION_LOG, result.to_dict())

    def paper_order(self, fill: PaperFill) -> None:
        append_jsonl(self._dir / PAPER_ORDER_LOG, fill.to_dict())

    def missed_winner(self, record: MissedWinner) -> bool:
        """Write a miss record unless an equivalent one was already logged this
        session. Returns True if written, False if deduplicated."""
        key = (record.symbol, record.trading_date, record.reason.value)
        if key in self._missed_seen:
            return False
        self._missed_seen.add(key)
        append_jsonl(self._dir / MISSED_WINNER_LOG, record.to_dict())
        return True
