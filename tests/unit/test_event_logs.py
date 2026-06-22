"""Tests for engine.measurement.event_logs — JSONL writers + MissedWinner contract.

All writes go to tmp_path only; shared/ is never touched. Records are read back
with read_jsonl to assert the persisted shape and run_id provenance.
"""
from __future__ import annotations

import pytest

from engine.entry.execution.paper_broker import PaperBroker, PaperBrokerParams
from engine.measurement.event_logs import (
    ENTRY_DECISION_LOG,
    MISSED_WINNER_LOG,
    PAPER_ORDER_LOG,
    POSITION_ACTION_LOG,
    EventLogWriter,
    MissedWinner,
    MissedWinnerError,
    MissReason,
)
from engine.position.models import ManageResult, PositionAction, PositionState
from engine.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from engine.shared.utils.atomic_json import read_jsonl

_RUN = "run-2026-05-29-001"
_DATE = "2026-05-29"
_SYM = "005930"


def _decision(**over) -> EntryDecision:
    base = {
        "schema_version": SCHEMA_VERSION, "run_id": _RUN,
        "decided_at_utc": "2026-05-29T01:00:00+00:00", "trading_date": _DATE,
        "symbol": _SYM, "action": EntryAction.ENTER_NOW, "reason": "full_size",
        "qty": 100, "entry_price": 70_000.0, "stop_loss": 69_400.0,
        "limit_price": None, "per_share_risk": 600.0, "risk_amount_krw": 60_000.0,
        "risk_score": 10.0, "rr_checked": True, "hard_block": None,
    }
    base.update(over)
    return EntryDecision(**base)


def _manage_result(**over) -> ManageResult:
    base = {
        "run_id": _RUN, "evaluated_at_utc": "2026-05-29T02:00:00+00:00",
        "symbol": _SYM, "action": PositionAction.HOLD, "reason": "no_change",
        "exit_qty": 0, "exit_price": None, "new_stop_loss": 69_400.0,
        "new_qty_open": 100, "new_high_water": 70_500.0,
        "new_state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return ManageResult(**base)


def _missed(**over) -> MissedWinner:
    base = {
        "schema_version": "missed_winner.v1", "run_id": _RUN,
        "logged_at_utc": "2026-05-29T03:00:00+00:00", "trading_date": _DATE,
        "symbol": _SYM, "candidate_type": "INTRADAY_MOMENTUM",
        "reason": MissReason.ENTRY_BLOCK, "detail": "spread_too_wide",
        "reference_price": 70_000.0, "rank": 1, "context_score": 82.0,
    }
    base.update(over)
    return MissedWinner(**base)


# --- writers persist each artifact's to_dict ----------------------------------

class TestWriters:
    def test_entry_decision_persists(self, tmp_path):
        w = EventLogWriter(tmp_path)
        w.entry_decision(_decision())
        rows = read_jsonl(tmp_path / ENTRY_DECISION_LOG)
        assert len(rows) == 1
        assert rows[0]["run_id"] == _RUN
        assert rows[0]["action"] == "ENTER_NOW"

    def test_position_action_persists(self, tmp_path):
        w = EventLogWriter(tmp_path)
        w.position_action(_manage_result(action=PositionAction.TRAIL))
        rows = read_jsonl(tmp_path / POSITION_ACTION_LOG)
        assert rows[0]["action"] == "trail"
        assert rows[0]["run_id"] == _RUN

    def test_paper_order_persists(self, tmp_path):
        fill = PaperBroker(PaperBrokerParams()).fill_entry(_decision())
        w = EventLogWriter(tmp_path)
        w.paper_order(fill)
        rows = read_jsonl(tmp_path / PAPER_ORDER_LOG)
        assert rows[0]["side"] == "buy"
        assert rows[0]["run_id"] == _RUN

    def test_missed_winner_persists(self, tmp_path):
        w = EventLogWriter(tmp_path)
        assert w.missed_winner(_missed()) is True
        rows = read_jsonl(tmp_path / MISSED_WINNER_LOG)
        assert rows[0]["candidate_type"] == "INTRADAY_MOMENTUM"
        assert rows[0]["reason"] == "ENTRY_BLOCK"
        assert rows[0]["detail"] == "spread_too_wide"

    def test_streams_are_not_deduped(self, tmp_path):
        w = EventLogWriter(tmp_path)
        w.entry_decision(_decision())
        w.entry_decision(_decision())  # identical event again -> still recorded
        assert len(read_jsonl(tmp_path / ENTRY_DECISION_LOG)) == 2


# --- missed_winner dedup (first-wins per symbol/date/reason) ------------------

class TestMissedWinnerDedup:
    def test_same_key_deduplicated(self, tmp_path):
        w = EventLogWriter(tmp_path)
        assert w.missed_winner(_missed(reference_price=70_000.0)) is True
        assert w.missed_winner(_missed(reference_price=71_000.0)) is False
        rows = read_jsonl(tmp_path / MISSED_WINNER_LOG)
        assert len(rows) == 1
        assert rows[0]["reference_price"] == 70_000.0  # first-wins baseline

    def test_different_reason_not_deduped(self, tmp_path):
        w = EventLogWriter(tmp_path)
        w.missed_winner(_missed(reason=MissReason.ENTRY_BLOCK))
        w.missed_winner(_missed(reason=MissReason.ENTRY_REJECT, detail="no_trigger"))
        assert len(read_jsonl(tmp_path / MISSED_WINNER_LOG)) == 2

    def test_different_symbol_not_deduped(self, tmp_path):
        w = EventLogWriter(tmp_path)
        w.missed_winner(_missed(symbol="005930"))
        w.missed_winner(_missed(symbol="000660"))
        assert len(read_jsonl(tmp_path / MISSED_WINNER_LOG)) == 2

    def test_dedup_is_per_writer_instance(self, tmp_path):
        EventLogWriter(tmp_path).missed_winner(_missed())
        # a fresh writer (new session) does not remember -> appends again
        assert EventLogWriter(tmp_path).missed_winner(_missed()) is True
        assert len(read_jsonl(tmp_path / MISSED_WINNER_LOG)) == 2


# --- MissedWinner contract ----------------------------------------------------

class TestMissedWinnerContract:
    def test_from_block_decision(self):
        d = _decision(action=EntryAction.BLOCK, qty=0, stop_loss=None,
                      hard_block="daily_loss_limit", reason="blocked")
        m = MissedWinner.from_entry_decision(
            d, candidate_type="SWING_BREAKOUT", rank=2, context_score=75.0,
        )
        assert m.reason is MissReason.ENTRY_BLOCK
        assert m.detail == "daily_loss_limit"
        assert m.reference_price == 70_000.0
        assert m.candidate_type == "SWING_BREAKOUT"

    def test_from_reject_decision(self):
        d = _decision(action=EntryAction.REJECT, qty=0, stop_loss=None,
                      reason="rr_too_low")
        m = MissedWinner.from_entry_decision(
            d, candidate_type="INTRADAY_ORB", rank=3, context_score=60.0,
        )
        assert m.reason is MissReason.ENTRY_REJECT
        assert m.detail == "rr_too_low"

    def test_from_entering_decision_rejected(self):
        with pytest.raises(MissedWinnerError, match="expects REJECT/BLOCK"):
            MissedWinner.from_entry_decision(
                _decision(), candidate_type="INTRADAY_ORB", rank=1, context_score=80.0,
            )

    def test_bad_schema_version_raises(self):
        with pytest.raises(MissedWinnerError, match="schema_version"):
            _missed(schema_version="missed_winner.v2")

    def test_empty_run_id_raises(self):
        with pytest.raises(MissedWinnerError, match="run_id"):
            _missed(run_id="  ")

    def test_empty_candidate_type_raises(self):
        with pytest.raises(MissedWinnerError, match="candidate_type"):
            _missed(candidate_type="")

    def test_non_finite_reference_price_raises(self):
        with pytest.raises(MissedWinnerError, match="reference_price"):
            _missed(reference_price=float("nan"))

    def test_non_positive_reference_price_raises(self):
        with pytest.raises(MissedWinnerError, match="reference_price"):
            _missed(reference_price=0.0)

    def test_to_dict_roundtrip_fields(self):
        d = _missed().to_dict()
        assert set(d) == {
            "schema_version", "run_id", "logged_at_utc", "trading_date", "symbol",
            "candidate_type", "reason", "detail", "reference_price", "rank",
            "context_score",
        }
