"""Paper-only regime-soft activation: down-market entries for data gathering.

Covers (1) the ActivationEngine hard/soft split, (2) zero regression with the default empty set,
(3) the paper-only caller gate, and (4) the structural paper-only assertion in build_observe_runtime.
"""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest

from common.utils.env_loader import Settings
from v3_trader.activation.activation_engine import ActivationEngine
from v3_trader.activation.models import (
    ActivationContext,
    ActivationState,
    ConditionOutcome,
)
from v3_trader.activation.rvol_band import RvolBandClassifier
from v3_trader.runtime.observe_loop import (
    build_observe_runtime,
    resolve_regime_soft_conditions,
)


class _FixedCondition:
    def __init__(self, name: str, outcome: ConditionOutcome) -> None:
        self.name = name
        self._outcome = outcome

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        return self._outcome


def _rvol(tmp_path: Path) -> RvolBandClassifier:
    return RvolBandClassifier(tmp_path / "rvol.jsonl")


def _ctx(required: tuple[str, ...]) -> ActivationContext:
    return ActivationContext(
        symbol="005930", candidate_type="INTRADAY_MOMENTUM",
        activation_required=required, raw_rvol=2.0, signals={},
    )


# --- ActivationEngine hard/soft split ---------------------------------------- #

def test_soft_condition_fail_does_not_block_and_is_recorded(tmp_path: Path) -> None:
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"kospi_trend_ok": _FixedCondition("kospi_trend_ok", ConditionOutcome.FAIL)},
        corroboration_map={},
        soft_conditions=frozenset({"kospi_trend_ok"}),
    )
    res = eng.evaluate(_ctx(("rvol_confirm", "kospi_trend_ok")))
    assert res.state is ActivationState.ACTIVATED  # down regime no longer blocks
    assert res.activated is True
    assert "kospi_trend_ok" not in res.unmet  # not a hard block
    assert res.soft_unmet == ("kospi_trend_ok",)  # recorded for honesty


def test_default_strict_keeps_regime_fail_blocking(tmp_path: Path) -> None:
    # No soft_conditions -> identical to the prior strict behaviour (regression guard).
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"kospi_trend_ok": _FixedCondition("kospi_trend_ok", ConditionOutcome.FAIL)},
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(("rvol_confirm", "kospi_trend_ok")))
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert "kospi_trend_ok" in res.unmet
    assert res.soft_unmet == ()


def test_hard_fail_still_blocks_even_with_soft(tmp_path: Path) -> None:
    # A non-soft condition that fails still hard-blocks; the soft one is recorded but not the cause.
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={
            "kospi_trend_ok": _FixedCondition("kospi_trend_ok", ConditionOutcome.FAIL),
            "spread_ok": _FixedCondition("spread_ok", ConditionOutcome.FAIL),
        },
        corroboration_map={},
        soft_conditions=frozenset({"kospi_trend_ok"}),
    )
    res = eng.evaluate(_ctx(("rvol_confirm", "spread_ok", "kospi_trend_ok")))
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.unmet == ("spread_ok",)
    assert res.soft_unmet == ("kospi_trend_ok",)


# --- paper-only caller gate -------------------------------------------------- #

def test_resolve_paper_with_flag_softens() -> None:
    s = Settings({"REGIME_SOFT_PAPER": "true"}, source="<test>")
    assert resolve_regime_soft_conditions(s, env="paper") == frozenset({"kospi_trend_ok"})


def test_resolve_paper_without_flag_is_strict() -> None:
    s = Settings({}, source="<test>")
    assert resolve_regime_soft_conditions(s, env="paper") == frozenset()


def test_resolve_prod_ignores_flag() -> None:
    s = Settings({"REGIME_SOFT_PAPER": "true"}, source="<test>")
    assert resolve_regime_soft_conditions(s, env="prod") == frozenset()


# --- structural paper-only assertion in build_observe_runtime ---------------- #

def test_build_observe_runtime_refuses_soft_on_non_paper() -> None:
    fake_runtime = SimpleNamespace(config=SimpleNamespace(env="prod"))
    with pytest.raises(ValueError, match="paper-only"):
        build_observe_runtime(
            fake_runtime,  # type: ignore[arg-type]
            regime_soft_conditions=frozenset({"kospi_trend_ok"}),
        )


def test_build_observe_runtime_empty_soft_is_allowed_on_non_paper() -> None:
    # The assertion must only fire for a NON-EMPTY soft set — strict prod runs are untouched.
    # We only assert the guard does not raise; full construction needs a real runtime, so we stop
    # at the guard by passing a prod env with an empty set (the guard is the first statement).
    fake_runtime = SimpleNamespace(config=SimpleNamespace(env="prod"))
    with pytest.raises(AttributeError):
        # passes the paper-only guard (empty set), then fails later building the real client —
        # proving the guard itself did NOT reject the empty-set prod case.
        build_observe_runtime(fake_runtime)  # type: ignore[arg-type]
