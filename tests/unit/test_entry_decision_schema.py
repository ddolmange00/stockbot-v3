"""Tests for the entry_decision.v1 contract -- action/field invariants."""
from __future__ import annotations

import pytest

from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
    EntryDecisionError,
)


def _decision(**overrides) -> EntryDecision:
    base = {
        "schema_version": SCHEMA_VERSION,
        "run_id": "run-2026-05-29-001",
        "decided_at_utc": "2026-05-29T01:00:00+00:00",
        "trading_date": "2026-05-29",
        "symbol": "005930",
        "action": EntryAction.ENTER_NOW,
        "reason": "activated + risk ok",
        "qty": 166,
        "entry_price": 70_000.0,
        "stop_loss": 69_400.0,
        "limit_price": None,
        "per_share_risk": 600.0,
        "risk_amount_krw": 100_000.0,
        "risk_score": 12.0,
        "rr_checked": True,
        "hard_block": None,
    }
    base.update(overrides)
    return EntryDecision(**base)


# --------------------------------------------------------------------------- #
# happy paths per action
# --------------------------------------------------------------------------- #

def test_enter_now_valid():
    d = _decision()
    assert d.is_entering is True
    assert d.action == EntryAction.ENTER_NOW
    assert d.to_dict()["action"] == "ENTER_NOW"


def test_enter_small_valid():
    d = _decision(action=EntryAction.ENTER_SMALL, qty=83)
    assert d.is_entering is True


def test_enter_limit_pullback_requires_limit():
    d = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=69_000.0)
    assert d.limit_price == 69_000.0


def test_queue_pullback_valid():
    d = _decision(action=EntryAction.QUEUE_PULLBACK, qty=0, stop_loss=None, limit_price=68_500.0)
    assert d.is_entering is False
    assert d.action == EntryAction.QUEUE_PULLBACK


def test_watch_trigger_valid():
    d = _decision(action=EntryAction.WATCH_TRIGGER, qty=0, stop_loss=None)
    assert d.is_entering is False


def test_reject_valid():
    d = _decision(action=EntryAction.REJECT, qty=0, stop_loss=None, reason="activation pending")
    assert d.is_entering is False


def test_block_valid():
    d = _decision(
        action=EntryAction.BLOCK, qty=0, stop_loss=None,
        hard_block="KILL_SWITCH_ON", risk_score=0.0, reason="kill switch active",
    )
    assert d.hard_block == "KILL_SWITCH_ON"
    assert d.to_dict()["hard_block"] == "KILL_SWITCH_ON"


# --------------------------------------------------------------------------- #
# invariant violations
# --------------------------------------------------------------------------- #

def test_bad_schema_version_rejected():
    with pytest.raises(EntryDecisionError):
        _decision(schema_version="entry_decision.v2")


def test_entering_requires_qty():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.ENTER_NOW, qty=0)


def test_entering_requires_stop_loss():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.ENTER_NOW, stop_loss=None)


def test_entering_stop_must_be_below_entry():
    with pytest.raises(EntryDecisionError):
        _decision(stop_loss=70_500.0)  # above entry 70,000 -> long-only violation


def test_non_entering_must_have_zero_qty():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.WATCH_TRIGGER, qty=10, stop_loss=None)


def test_limit_pullback_without_limit_rejected():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=None)


def test_queue_pullback_without_limit_rejected():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.QUEUE_PULLBACK, qty=0, stop_loss=None, limit_price=None)


def test_block_requires_hard_block_code():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.BLOCK, qty=0, stop_loss=None, hard_block=None)


def test_hard_block_on_non_block_rejected():
    with pytest.raises(EntryDecisionError):
        _decision(action=EntryAction.ENTER_NOW, hard_block="KILL_SWITCH_ON")


def test_empty_run_id_rejected():
    with pytest.raises(EntryDecisionError):
        _decision(run_id="  ")


def test_to_dict_roundtrips_all_fields():
    d = _decision(soft_penalty_codes=("RSI_OVERBOUGHT",), activation_state="ACTIVATED",
                  rvol_band="rvol_confirmed")
    out = d.to_dict()
    assert out["soft_penalty_codes"] == ["RSI_OVERBOUGHT"]
    assert out["activation_state"] == "ACTIVATED"
    assert out["rvol_band"] == "rvol_confirmed"
    assert out["schema_version"] == SCHEMA_VERSION


# --------------------------------------------------------------------------- #
# M-2/T-2 (alpha C2): atr_at_entry / target_at_entry Position-carrier fields
# --------------------------------------------------------------------------- #

def test_atr_target_default_none():
    d = _decision()
    assert d.atr_at_entry is None
    assert d.target_at_entry is None


def test_atr_target_stamped_values_carried():
    d = _decision(atr_at_entry=1_000.0, target_at_entry=80_000.0)
    assert d.atr_at_entry == 1_000.0
    assert d.target_at_entry == 80_000.0


def test_atr_target_are_position_carriers_not_journaled():
    # structure_lo 동형: to_dict 는 저널 필드만(측정은 Position/ENTRY_SNAPSHOT 경유). 스탬프 필드는
    # to_dict 에 새지 않는다(carrier-only) — 이 계약이 깨지면 저널 스키마가 조용히 확장된다.
    out = _decision(atr_at_entry=1_000.0, target_at_entry=80_000.0, structure_lo=69_000.0).to_dict()
    assert "atr_at_entry" not in out
    assert "target_at_entry" not in out
    assert "structure_lo" not in out


# --------------------------------------------------------------------------- #
# W5-L1b: regime_state measurement carrier (→ sink feature_snapshot["market_regime"])
# --------------------------------------------------------------------------- #

def test_regime_state_default_none_and_carried():
    assert _decision().regime_state is None  # 부재 = None(honest·구 caller 하위호환)
    assert _decision(regime_state="bull").regime_state == "bull"


def test_regime_state_is_carrier_not_journaled():
    # structure_lo/atr_at_entry 동형: carrier-only — entry_decision_log 저널 스키마 무확장.
    assert "regime_state" not in _decision(regime_state="bull").to_dict()
