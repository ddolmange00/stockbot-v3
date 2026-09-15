"""Tests for EntryDecider -- the RISK_CHECK -> action mapper."""
from __future__ import annotations

import pytest

from stockbot.entry.activation.models import ActivationResult, ActivationState
from stockbot.entry.conviction import ConvictionGrade
from stockbot.entry.entry_decider import EntryDecider, TriggerIntent
from stockbot.risk.models import HardBlockCode, RiskResult, SoftPenalty, SoftPenaltyCode
from stockbot.shared.contracts.entry_decision_schema import EntryAction
from stockbot.shared.quant.risk_sizer import SizingResult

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
    d = _decide(EntryDecider(), conviction=grade, strategy_id="S04_swing_breakout")
    assert d.action == EntryAction.ENTER_NOW
    assert d.conviction_grade == "A" and d.strategy_id == "S04_swing_breakout"
    assert d.reason == "graded_size:A"


def test_atr_target_stamped_on_enter_decision():
    # alpha C2 (shadow-live 파리티): 진입 결정에 atr_at_entry/target_at_entry 스탬프.
    d = _decide(EntryDecider(), atr_at_entry=1_000.0, target_at_entry=80_000.0)
    assert d.action == EntryAction.ENTER_NOW
    assert d.atr_at_entry == 1_000.0
    assert d.target_at_entry == 80_000.0


def test_regime_state_stamped_on_enter_decision():
    # W5-L1b: 진입 결정에 결정 시점 board-routed 레짐 carrier 스탬프(→ sink market_regime).
    d = _decide(EntryDecider(), regime_state="bull")
    assert d.action == EntryAction.ENTER_NOW
    assert d.regime_state == "bull"


def test_regime_state_none_on_non_entering_decision():
    # 비진입(WATCH) 결정은 conviction/strategy_id 동형으로 regime 미스탬프(None) — sink 미소비 경로.
    d = _decide(EntryDecider(), trigger=TriggerIntent.WATCH, regime_state="bull")
    assert d.action == EntryAction.WATCH_TRIGGER
    assert d.regime_state is None


def test_atr_target_stamped_on_limit_pullback_decision():
    d = _decide(EntryDecider(), trigger=TriggerIntent.PULLBACK_LIMIT, limit_price=69_500.0,
                atr_at_entry=1_200.0, target_at_entry=90_000.0)
    assert d.action == EntryAction.ENTER_LIMIT_PULLBACK
    assert d.atr_at_entry == 1_200.0
    assert d.target_at_entry == 90_000.0


def test_atr_target_not_stamped_on_non_entering_decision():
    # 비진입(WATCH)은 atr/target 을 스레딩하지 않는다(None) — 관리 앵커는 진입한 포지션에만 의미가 있다.
    d = _decide(EntryDecider(), trigger=TriggerIntent.WATCH,
                atr_at_entry=1_000.0, target_at_entry=80_000.0)
    assert d.action == EntryAction.WATCH_TRIGGER
    assert d.atr_at_entry is None
    assert d.target_at_entry is None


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
