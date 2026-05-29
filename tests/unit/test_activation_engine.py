"""Tests for v3_trader/activation/activation_engine.py.

Covers the full case table: empty required, all met, some unmet, some pending,
all pending, plus the pending-vs-unmet distinction and batch evaluation.
"""
from __future__ import annotations

from common.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from v3_trader.activation.activation_engine import (
    ACTIVATED,
    ACTIVATION_PENDING,
    evaluate_activation,
    evaluate_file,
)


def _candidate(symbol: str, activation_required: tuple[str, ...]) -> CandidateItem:
    return CandidateItem(
        symbol=symbol,
        rank=1,
        context_score=70.0,
        intraday_potential_score=70.0,
        swing_context_score=65.0,
        candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(),
        key_levels=KeyLevels(),
        activation_required=activation_required,
        risk_flags=(),
        engine_votes=(),
    )


class TestEvaluateActivation:
    def test_case1_empty_required_activates(self):
        c = _candidate("005930", ())
        r = evaluate_activation(c, {})
        assert r.state == ACTIVATED
        assert r.is_activated
        assert r.met == () and r.unmet == () and r.pending == ()

    def test_case2_all_met_activates(self):
        c = _candidate("005930", ("spread_ok", "rvol_confirm"))
        r = evaluate_activation(c, {"spread_ok": True, "rvol_confirm": True})
        assert r.state == ACTIVATED
        assert set(r.met) == {"spread_ok", "rvol_confirm"}
        assert r.unmet == () and r.pending == ()

    def test_case3_some_unmet_pending(self):
        c = _candidate("005930", ("spread_ok", "rvol_confirm"))
        r = evaluate_activation(c, {"spread_ok": True, "rvol_confirm": False})
        assert r.state == ACTIVATION_PENDING
        assert r.met == ("spread_ok",)
        assert r.unmet == ("rvol_confirm",)
        assert r.pending == ()

    def test_case4_missing_condition_is_pending_not_unmet(self):
        c = _candidate("005930", ("spread_ok", "rvol_confirm"))
        # rvol_confirm not in snapshot → pending (data unknown), not unmet
        r = evaluate_activation(c, {"spread_ok": True})
        assert r.state == ACTIVATION_PENDING
        assert r.met == ("spread_ok",)
        assert r.unmet == ()
        assert r.pending == ("rvol_confirm",)

    def test_case5_empty_snapshot_all_pending(self):
        c = _candidate("005930", ("spread_ok", "rvol_confirm", "vwap_control"))
        r = evaluate_activation(c, {})
        assert r.state == ACTIVATION_PENDING
        assert r.met == ()
        assert r.unmet == ()
        assert set(r.pending) == {"spread_ok", "rvol_confirm", "vwap_control"}

    def test_unmet_and_pending_both_block_activation(self):
        c = _candidate("005930", ("spread_ok", "rvol_confirm", "vwap_control"))
        r = evaluate_activation(c, {"spread_ok": False})  # one False, two missing
        assert r.state == ACTIVATION_PENDING
        assert r.unmet == ("spread_ok",)
        assert set(r.pending) == {"rvol_confirm", "vwap_control"}

    def test_irrelevant_snapshot_keys_ignored(self):
        c = _candidate("005930", ("spread_ok",))
        r = evaluate_activation(c, {"spread_ok": True, "sector_alignment": False})
        assert r.state == ACTIVATED  # sector_alignment not required → ignored

    def test_order_preserved(self):
        c = _candidate("005930", ("vwap_control", "spread_ok", "rvol_confirm"))
        r = evaluate_activation(c, {})
        assert r.pending == ("vwap_control", "spread_ok", "rvol_confirm")


class TestEvaluateFile:
    def test_batch_mixed_states(self):
        c1 = _candidate("AAA", ("spread_ok",))
        c2 = _candidate("BBB", ("rvol_confirm",))
        c3 = _candidate("CCC", ())
        snapshots = {
            "AAA": {"spread_ok": True},
            "BBB": {"rvol_confirm": False},
            # CCC has no snapshot but no required conditions
        }
        results = evaluate_file((c1, c2, c3), snapshots)
        by_symbol = {r.symbol: r for r in results}
        assert by_symbol["AAA"].state == ACTIVATED
        assert by_symbol["BBB"].state == ACTIVATION_PENDING
        assert by_symbol["CCC"].state == ACTIVATED

    def test_symbol_without_snapshot_all_pending(self):
        c = _candidate("AAA", ("spread_ok", "rvol_confirm"))
        results = evaluate_file((c,), {})
        assert results[0].state == ACTIVATION_PENDING
        assert set(results[0].pending) == {"spread_ok", "rvol_confirm"}

    def test_empty_candidates(self):
        assert evaluate_file((), {}) == []
