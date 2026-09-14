"""Guard: pin the PromotionGate bar — the overfitting defense SSOT (skeleton §5 / §9 S-E1).

CODE-FIRST FINDING (원칙 A): the "single PromotionGate = S8" the skeleton asks for ALREADY EXISTS
and is comprehensively tested (test_improvement_loop) — it is, in improvement_loop:
  - ``ProbationThresholds``        — the frozen bar (DSR/purged-PBO/Sharpe/lift/cohorts/min-obs)
  - ``evaluate_cohort_for_config`` — per-cohort gate: DSR(best-of-N)>bar ∧ purged-PBO<=bar ∧
                                     Sharpe>min ∧ (tag lift>min) ∧ n_obs>=min
  - ``adjudicate``                 — promotes only if cleared on >= min_cohorts DISJOINT cohorts
The gate is essentially COMPLETE (verified, incl. Codex cross-check): DSR is deflated by the full
trial count (effective-trials); purged-PBO is computed over purged+embargo COMBINATORIAL splits
(CPCV — backtest_overfitting_runner.purged_pbo_splits); forward returns come from triple-barrier
first_touch (backtest.label_signal); cost is size-aware net (DEFAULT_KR_COST → round_trip_for). So
the skeleton's claim that S8 "lacks effective-trials / purged / CPCV / triple-barrier" is OVERSTATED
vs the code (corrected in the skeleton). Remaining work is minor and data-gated: consolidate the
local CPCV splits onto the shared engine/shared/quant/cross_validation primitive, and (optional)
label-count meta-labeling. The tag-lift gate is by-design tag-only (structural configs skip it).

This guard does NOT re-test the gate's behavior (test_improvement_loop owns that). It pins the
CONTRACT so the overfitting bar can't be silently loosened: dropping ``dsr_promote``, raising
``pbo_promote``, or lowering ``min_cohorts`` would weaken 원칙 G's enforcement — this test forces
such a change to be deliberate (edit the bar here, in the open). U7 (algorithm promotion) must
REFERENCE this gate, never reimplement it (a second gate = drift).
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.improvement_loop import (
    ProbationThresholds,
    adjudicate,
    build_promotion_record,
    evaluate_cohort_for_config,
)


def test_promotion_gate_is_the_single_authority() -> None:
    """The gate's three SSOT entry points exist and are callable (U7 references these, not a copy)."""
    assert callable(evaluate_cohort_for_config)  # per-cohort bar
    assert callable(adjudicate)                  # multi-cohort persistence
    assert callable(build_promotion_record)      # evidence artifact
    assert ProbationThresholds().min_cohorts >= 2


def test_default_overfitting_bar_is_strict() -> None:
    """Pin the §G-strict default bar. Loosening ANY of these weakens the overfitting defense and
    must be a deliberate, reviewed edit — not a silent drift.
    """
    thr = ProbationThresholds()
    assert thr.dsr_promote == 0.95        # DSR > 0.95 (selection-bias-corrected, deflated by N)
    assert thr.pbo_promote == 0.20        # purged-PBO <= 0.20 (leak-safe overfit probability)
    assert thr.min_sharpe == 0.0          # positive per-config edge
    assert thr.min_lift == 1.0            # forward tag_verdict lift agrees
    assert thr.min_cohorts == 2           # >= 2 DISJOINT cohorts (out-of-sample persistence)
    assert thr.min_obs_per_cohort == 4    # DSR needs >= 4 obs


def test_structural_floors_are_enforced() -> None:
    """The non-negotiable structural floors reject loosening below the point where the statistics
    stop meaning anything (out-of-sample persistence + DSR validity).
    """
    with pytest.raises(ValueError):
        ProbationThresholds(min_cohorts=1)          # 1 cohort = no out-of-sample persistence
    with pytest.raises(ValueError):
        ProbationThresholds(min_obs_per_cohort=3)   # DSR needs >= 4 obs
    with pytest.raises(ValueError):
        ProbationThresholds(dsr_promote=1.0)        # DSR is a probability in (0,1)
    with pytest.raises(ValueError):
        ProbationThresholds(dsr_promote=0.0)
    with pytest.raises(ValueError):
        ProbationThresholds(pbo_promote=1.5)        # PBO is a probability in [0,1]
