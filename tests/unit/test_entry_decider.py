"""Tests for EntryDecider -- the RISK_CHECK -> action mapper."""
from __future__ import annotations

import pytest

from engine.activation.activation.models import ActivationResult, ActivationState
from engine.entry.conviction import ConvictionGrade
from engine.entry.entry_decider import EntryDecider, TriggerIntent
from engine.risk.models import HardBlockCode, RiskResult, SoftPenalty, SoftPenaltyCode
from engine.risk.risk_sizer import SizingResult
from engine.shared.contracts.entry_decision_schema import EntryAction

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


def test_unhandled_trigger_fails_closed():
    """fail-CLOSED: an unrecognized trigger (a mis-added enum member reaching the live-entry
    dispatch) must RAISE, never silently fall through to ENTER_NOW at market. StrEnum == str, so a
    sentinel string that matches no member reaches the else. Currently unreachable (defense)."""
    with pytest.raises(ValueError, match="unhandled trigger"):
        _decide(EntryDecider(), trigger="bogus_trigger")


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


def test_high_risk_score_no_longer_halves_qty():
    # P2(flow/13 S00): 이진 반감 폐기 — risk_score 는 hard/soft 체계로만 작동, 사이즈 차등은
    # graded conviction 이 사이저 risk_multiplier 로 담당(qty 는 이미 등급 반영 상태로 도착).
    d = _decide(EntryDecider(), risk=_risk_ok(score=99.0))
    assert d.action == EntryAction.ENTER_NOW
    assert d.qty == 166


def test_conviction_stamped_on_enter_decision():
    grade = ConvictionGrade(grade="A", score=4, risk_multiplier=1.5,
                            inputs={"confluence": 1, "rvol": 1, "trend": 1, "extension": 1, "regime": 0})
    d = _decide(EntryDecider(), conviction=grade, strategy_id="S01_orb")
    assert d.action == EntryAction.ENTER_NOW
    assert d.conviction_grade == "A" and d.strategy_id == "S01_orb"
    assert d.reason == "graded_size:A"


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

def test_rr_unchecked_no_longer_downsizes():
    # P2: rr_checked=False → 0.5x 반감은 폐기(rr 미배선으로 전 진입 상시 반토막이던 편향의 근원).
    d = _decide(EntryDecider(), risk=_risk_ok(score=5.0, rr_checked=False))
    assert d.action == EntryAction.ENTER_NOW
    assert d.qty == 166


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
