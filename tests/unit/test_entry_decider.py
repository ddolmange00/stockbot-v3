"""Tests for EntryDecider -- the RISK_CHECK -> action mapper."""
from __future__ import annotations

import pytest

from engine.activation.activation.models import ActivationResult, ActivationState
from engine.shared.contracts.entry_decision_schema import EntryAction
from v3_trader.entry.entry_decider import DeciderParams, EntryDecider, TriggerIntent
from v3_trader.position.risk_sizer import SizingResult
from v3_trader.risk.models import HardBlockCode, RiskResult, SoftPenalty, SoftPenaltyCode

_RUN = "run-2026-05-29-001"
_DATE = "2026-05-29"
_SYM = "005930"
_ENTRY = 70_000.0


def _activated(state: ActivationState = ActivationState.ACTIVATED, unmet=()) -> ActivationResult:
    return ActivationResult(
        state=state, outcomes={}, unmet=tuple(unmet), rvol_band="rvol_confirmed"
    )


def _risk_ok(score: float = 10.0, penalties=(), rr_checked: bool = True) -> RiskResult:
    return RiskResult(
        hard_block=None, hard_block_reason=None, soft_penalties=tuple(penalties),
        risk_score=score, allowed=True, rr_checked=rr_checked,
    )


def _risk_blocked(code=HardBlockCode.KILL_SWITCH_ON) -> RiskResult:
    return RiskResult.blocked(code, "kill switch active")


def _sizing(qty: int = 166) -> SizingResult:
    return SizingResult(
        qty=qty, stop_loss=69_400.0, atr_mult_used=1.2, per_share_risk=600.0,
        risk_amount_krw=100_000.0, notional_krw=qty * _ENTRY, capped_by=None,
        reason=(None if qty >= 1 else "risk_budget_below_one_share"),
    )


def _decide(decider: EntryDecider, **over):
    base = {
        "run_id": _RUN, "trading_date": _DATE, "symbol": _SYM,
        "activation": _activated(), "trigger": TriggerIntent.IMMEDIATE,
        "risk": _risk_ok(), "sizing": _sizing(), "entry_price": _ENTRY,
        "enter_small_threshold": 30.0,
    }
    base.update(over)
    return decider.decide(**base)


# --------------------------------------------------------------------------- #
# precedence: hard block wins over everything
# --------------------------------------------------------------------------- #

def test_hard_block_yields_block():
    d = _decide(EntryDecider(), risk=_risk_blocked())
    assert d.action == EntryAction.BLOCK
    assert d.hard_block == "KILL_SWITCH_ON"
    assert d.qty == 0


def test_hard_block_wins_even_when_activated_and_sizable():
    d = _decide(EntryDecider(), risk=_risk_blocked(HardBlockCode.DAILY_LOSS_LIMIT_REACHED))
    assert d.action == EntryAction.BLOCK
    assert d.hard_block == "DAILY_LOSS_LIMIT_REACHED"


# --------------------------------------------------------------------------- #
# activation gate
# --------------------------------------------------------------------------- #

def test_not_activated_rejects():
    d = _decide(
        EntryDecider(),
        activation=_activated(ActivationState.ACTIVATION_PENDING, unmet=("rvol_confirm",)),
    )
    assert d.action == EntryAction.REJECT
    assert "rvol_confirm" in d.reason


# --------------------------------------------------------------------------- #
# watch / queue states
# --------------------------------------------------------------------------- #

def test_watch_trigger():
    d = _decide(EntryDecider(), trigger=TriggerIntent.WATCH)
    assert d.action == EntryAction.WATCH_TRIGGER
    assert d.qty == 0


def test_queue_pullback_requires_and_carries_limit():
    d = _decide(EntryDecider(), trigger=TriggerIntent.QUEUE, limit_price=68_500.0)
    assert d.action == EntryAction.QUEUE_PULLBACK
    assert d.limit_price == 68_500.0
    assert d.qty == 0


def test_queue_without_limit_raises():
    with pytest.raises(ValueError, match="QUEUE"):
        _decide(EntryDecider(), trigger=TriggerIntent.QUEUE, limit_price=None)


# --------------------------------------------------------------------------- #
# sizing gate
# --------------------------------------------------------------------------- #

def test_unsizable_rejects():
    d = _decide(EntryDecider(), sizing=_sizing(qty=0))
    assert d.action == EntryAction.REJECT
    assert "not_sizable" in d.reason


# --------------------------------------------------------------------------- #
# enter: full vs reduced size
# --------------------------------------------------------------------------- #

def test_immediate_low_risk_enters_now_full_size():
    d = _decide(EntryDecider(), risk=_risk_ok(score=10.0))  # 10 <= threshold 30
    assert d.action == EntryAction.ENTER_NOW
    assert d.qty == 166
    assert d.stop_loss == 69_400.0
    assert d.risk_amount_krw == 166 * 600.0


def test_immediate_high_risk_enters_small_half_size():
    d = _decide(EntryDecider(), risk=_risk_ok(score=40.0))  # 40 > threshold 30
    assert d.action == EntryAction.ENTER_SMALL
    assert d.qty == 83  # floor(166 * 0.5)


def test_enter_small_fraction_configurable():
    decider = EntryDecider(DeciderParams(small_size_fraction=0.25))
    d = _decide(decider, risk=_risk_ok(score=40.0))
    assert d.qty == 41  # floor(166 * 0.25)


def test_enter_small_rounding_to_zero_rejects():
    decider = EntryDecider()
    d = _decide(decider, risk=_risk_ok(score=40.0), sizing=_sizing(qty=1))
    # floor(1 * 0.5) == 0 -> nothing to enter
    assert d.action == EntryAction.REJECT
    assert d.reason == "enter_small_below_one_share"


def test_pullback_limit_enters_limit_pullback():
    d = _decide(EntryDecider(), trigger=TriggerIntent.PULLBACK_LIMIT, limit_price=69_500.0)
    assert d.action == EntryAction.ENTER_LIMIT_PULLBACK
    assert d.limit_price == 69_500.0
    assert d.qty == 166


def test_pullback_limit_without_limit_raises():
    with pytest.raises(ValueError, match="PULLBACK_LIMIT"):
        _decide(EntryDecider(), trigger=TriggerIntent.PULLBACK_LIMIT, limit_price=None)


# --------------------------------------------------------------------------- #
# rr_checked contract: skipped R:R must downsize, never enter full (RiskResult docstring)
# --------------------------------------------------------------------------- #

def test_rr_unchecked_forces_reduced_size_even_at_low_risk_score():
    d = _decide(EntryDecider(), risk=_risk_ok(score=5.0, rr_checked=False))  # score below thr
    assert d.action == EntryAction.ENTER_SMALL
    assert d.qty == 83  # halved despite low risk_score
    assert d.reason == "reduced_size_rr_unchecked"


def test_rr_unchecked_and_high_risk_reason():
    d = _decide(EntryDecider(), risk=_risk_ok(score=40.0, rr_checked=False))
    assert d.action == EntryAction.ENTER_SMALL
    assert d.reason == "reduced_size_high_risk_score_rr_unchecked"


def test_rr_checked_low_risk_still_full_size():
    d = _decide(EntryDecider(), risk=_risk_ok(score=5.0, rr_checked=True))
    assert d.action == EntryAction.ENTER_NOW
    assert d.reason == "full_size"


# --------------------------------------------------------------------------- #
# consistency guard: sizer stop must be below the entry_price handed in
# --------------------------------------------------------------------------- #

def test_stop_not_below_entry_rejects_instead_of_crashing():
    # caller hands an entry_price at/below the sizer's stop -> no-trade, not EntryDecisionError
    bad = SizingResult(
        qty=166, stop_loss=69_400.0, atr_mult_used=1.2, per_share_risk=600.0,
        risk_amount_krw=100_000.0, notional_krw=100.0, capped_by=None, reason=None,
    )
    d = _decide(EntryDecider(), sizing=bad, entry_price=69_000.0)  # entry below stop
    assert d.action == EntryAction.REJECT
    assert d.reason == "stop_not_below_entry"


# --------------------------------------------------------------------------- #
# linkage fields propagate
# --------------------------------------------------------------------------- #

def test_soft_penalties_and_activation_linkage_propagate():
    pen = (SoftPenalty(code=SoftPenaltyCode.RSI_OVERBOUGHT, description="rsi", score_impact=15.0),)
    d = _decide(EntryDecider(), risk=_risk_ok(score=15.0, penalties=pen))
    assert d.soft_penalty_codes == ("RSI_OVERBOUGHT",)
    assert d.activation_state == "activated"
    assert d.rvol_band == "rvol_confirmed"
    assert d.rr_checked is True
