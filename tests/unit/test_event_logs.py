"""Tests for trade.learn.measurement.event_logs — the MissedWinner contract.

The Gen1 ``EventLogWriter`` JSONL writers were retired in D6 (live-dead — never instantiated in
production; the learning loop records via Gen2 ``trade_events.jsonl``). MissedWinner survives as a
contract type and is covered here.
"""
from __future__ import annotations

import pytest
from trade.learn.measurement.event_logs import (
    MissedWinner,
    MissedWinnerError,
    MissReason,
)
from trade.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)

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
