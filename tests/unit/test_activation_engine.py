"""Tests for the ActivationEngine state machine + condition orchestration."""
from __future__ import annotations

from pathlib import Path

from engine.activation.activation import (
    ActivationContext,
    ActivationEngine,
    ActivationState,
    ConditionOutcome,
    RvolBandClassifier,
    RvolBandParams,
)

# --------------------------------------------------------------------------- #
# fakes
# --------------------------------------------------------------------------- #

class _FixedCondition:
    """An ActivationCondition that always returns a configured outcome."""

    def __init__(self, name: str, outcome: ConditionOutcome) -> None:
        self.name = name
        self._outcome = outcome

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        return self._outcome


def _rvol(tmp_path: Path, params: RvolBandParams | None = None) -> RvolBandClassifier:
    return RvolBandClassifier(tmp_path / "rvol.jsonl", params)


def _ctx(**kw) -> ActivationContext:
    base = {
        "symbol": "005930",
        "candidate_type": "INTRADAY_MOMENTUM",
        "activation_required": ("rvol_confirm",),
        "raw_rvol": 2.0,
        "signals": {},
    }
    base.update(kw)
    return ActivationContext(**base)


# --------------------------------------------------------------------------- #
# rvol_confirm: CONFIRMED / WEAK (cold-start thresholds: high 1.5, low 1.2)
# --------------------------------------------------------------------------- #

def test_confirmed_rvol_activates(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=2.0))  # >= 1.5 -> CONFIRMED
    assert res.state is ActivationState.ACTIVATED
    assert res.activated is True
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.PASS
    assert res.rvol_band == "rvol_confirmed"
    assert res.unmet == ()


def test_weak_rvol_stays_pending(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=1.0))  # < 1.2 -> WEAK
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.unmet == ("rvol_confirm",)
    assert res.rvol_band == "rvol_weak"


# --------------------------------------------------------------------------- #
# rvol_confirm: SOFT_ZONE corroboration (per candidate_type)
# --------------------------------------------------------------------------- #

def test_soft_zone_passes_when_corroboration_passes(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"orb_hold": _FixedCondition("orb_hold", ConditionOutcome.PASS)},
        corroboration_map={"INTRADAY_ORB": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="INTRADAY_ORB", raw_rvol=1.3))  # 1.2..1.5 SOFT
    assert res.rvol_band == "rvol_soft_zone"
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.PASS
    assert res.state is ActivationState.ACTIVATED


def test_soft_zone_fails_when_corroboration_fails(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"orb_hold": _FixedCondition("orb_hold", ConditionOutcome.FAIL)},
        corroboration_map={"INTRADAY_ORB": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="INTRADAY_ORB", raw_rvol=1.3))
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.state is ActivationState.ACTIVATION_PENDING


def test_soft_zone_fails_when_no_corroboration_configured(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=1.3))  # SOFT_ZONE, no corroboration for type
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.state is ActivationState.ACTIVATION_PENDING


def test_soft_zone_corroboration_condition_not_wired_is_na_then_fail(tmp_path: Path):
    # corroboration named but the condition object is missing -> NA -> rvol_confirm FAIL
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={},
        corroboration_map={"INTRADAY_ORB": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="INTRADAY_ORB", raw_rvol=1.3))
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL


# --------------------------------------------------------------------------- #
# multiple required conditions
# --------------------------------------------------------------------------- #

def test_all_required_pass_activates(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={
            "spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS),
            "vwap_control": _FixedCondition("vwap_control", ConditionOutcome.PASS),
        },
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "spread_ok", "vwap_control"),
    ))
    assert res.state is ActivationState.ACTIVATED
    assert res.unmet == ()


def test_one_failing_condition_blocks_activation(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={
            "spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS),
            "vwap_control": _FixedCondition("vwap_control", ConditionOutcome.FAIL),
        },
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "spread_ok", "vwap_control"),
    ))
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.unmet == ("vwap_control",)


def test_unwired_required_condition_is_na_and_pending(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "sector_alignment"),
    ))
    assert res.outcomes["sector_alignment"] is ConditionOutcome.NA
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.unmet == ("sector_alignment",)


def test_empty_required_activates_trivially(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(activation_required=()))
    assert res.state is ActivationState.ACTIVATED
    assert res.rvol_band is None  # rvol_confirm not required -> not gated


def test_rvol_band_none_when_rvol_not_required(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS)},
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(activation_required=("spread_ok",)))
    assert res.rvol_band is None
    assert res.state is ActivationState.ACTIVATED


# --------------------------------------------------------------------------- #
# DEFAULT_CORROBORATION_MAP integrity (guards against schema drift)
# --------------------------------------------------------------------------- #

def test_default_corroboration_map_covers_all_candidate_types():
    from trade.shared.contracts.candidate_schema import CANDIDATE_TYPES

    from engine.activation.activation.defaults import DEFAULT_CORROBORATION_MAP
    assert set(DEFAULT_CORROBORATION_MAP) == set(CANDIDATE_TYPES)


def test_default_corroboration_map_uses_valid_conditions_excluding_rvol():
    from trade.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS

    from engine.activation.activation.defaults import DEFAULT_CORROBORATION_MAP
    for cond in DEFAULT_CORROBORATION_MAP.values():
        assert cond in ACTIVATION_CONDITIONS
        assert cond != "rvol_confirm"  # rvol cannot corroborate itself
