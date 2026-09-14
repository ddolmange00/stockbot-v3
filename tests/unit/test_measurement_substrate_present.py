"""Guard: the measurement-math substrate must not be silently deleted (skeleton §5.2 / §9 S-E2).

WHY THIS EXISTS — the 2026-06-17 recovery incident (memory project-refactor-recovery-20260617):
a prior session deleted ~15 of these modules (~15k lines) believing they were unused "garbage."
They are NOT garbage: the measurement-math substrate (DSR/PBO/purged-CPCV/stratified/FDR/cohort/
verdict) is the calibration backend of the prior-first loop — theory priors get adjusted against
shadow trading outcomes through exactly these primitives, so sparse production wiring today does
not mean unused. Deleting this substrate removes the project's entire overfitting defense and
silently breaks dangling consumers (scripts/run_eod_verdict imports verdict_runner; dashboard
reads its reports).

This test does NOT prevent a deliberate removal — it makes one **deliberate**: deleting a module
here fails this guard, forcing the author to also edit this file, which surfaces the intent in the
diff (instead of a silent ~15k-line amputation slipping through). If a removal is genuinely
intended, update this list in the same change with a clear reason.
"""
from __future__ import annotations

import importlib

import pytest

# The measurement-math substrate that the botched refactor wrongly deleted (now recovered). Each must
# stay importable. Grouped: engine/shared/quant math · reject_tracker cohort/verdict · scanner measurement.
_SUBSTRATE_MODULES: tuple[str, ...] = (
    # engine/shared/quant — overfitting defense + measurement math
    "stockbot.learning.backtest",
    "stockbot.position.chandelier",
    "stockbot.learning.cross_validation",
    "stockbot.learning.information_coefficient",
    "stockbot.learning.multi_horizon",
    "stockbot.learning.multiple_testing",
    "stockbot.learning.overfitting",
    "stockbot.shared.quant.risk_metrics",
    "stockbot.learning.stratified_test",
    "stockbot.shared.quant.trade_attribution",
    "stockbot.learning.triple_barrier",
    # reject_tracker — cohort / verdict / promotion measurement
    "stockbot.learning.measurement.reject_tracker.verdict_runner",
    "stockbot.learning.measurement.reject_tracker.tag_verdict",
    "stockbot.learning.measurement.reject_tracker.tag_edge_report",
    "stockbot.learning.measurement.reject_tracker.tag_day_stratified",
    "stockbot.learning.measurement.reject_tracker.signal_unit_registry",
    "stockbot.learning.measurement.reject_tracker.sector_cohort",
    "stockbot.learning.measurement.reject_tracker.flow_cohort",
    "stockbot.learning.measurement.reject_tracker.breadth_cohort",
    "stockbot.learning.measurement.reject_tracker.improvement_loop",
    "stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner",
    # scanner — multi-day / theme / replay measurement
    "stockbot.learning.measurement.thesis_cohort",
    "stockbot.market_data.market_context.theme_cluster",
    "stockbot.learning.measurement.historical_replay",
)

# Core overfitting-defense entry points (prior-first calibration primitives) — pinned so a module can't be gutted
# to an empty-but-importable shell without this guard noticing. Names verified against source.
_CORE_DEFENSE_SYMBOLS: tuple[tuple[str, str], ...] = (
    ("stockbot.learning.overfitting", "deflated_sharpe_ratio"),
    ("stockbot.learning.overfitting", "probability_backtest_overfitting"),
    ("stockbot.learning.stratified_test", "stratified_2x2_test"),
    ("stockbot.learning.multiple_testing", "bhy_qvalues"),
    ("stockbot.learning.information_coefficient", "spearman_ic"),
    ("stockbot.learning.triple_barrier", "first_touch"),
    ("stockbot.learning.measurement.reject_tracker.tag_edge_report", "measure_tag_edges"),
)


@pytest.mark.parametrize("modpath", _SUBSTRATE_MODULES)
def test_substrate_module_importable(modpath: str) -> None:
    """Each measurement substrate module must import (catches accidental deletion / broken state)."""
    importlib.import_module(modpath)


def test_substrate_inventory_count_pinned() -> None:
    """Pin the substrate size so a deletion can't quietly drop a list entry too — the count
    mismatch (or a removed entry) makes the change visible. Update deliberately with a reason.
    """
    assert len(_SUBSTRATE_MODULES) == 24
    assert len(set(_SUBSTRATE_MODULES)) == len(_SUBSTRATE_MODULES), "duplicate module in guard list"


@pytest.mark.parametrize(("modpath", "symbol"), _CORE_DEFENSE_SYMBOLS)
def test_overfitting_defense_primitive_present(modpath: str, symbol: str) -> None:
    """The DSR/PBO/stratified/FDR/IC/triple-barrier/edge primitives must exist and be callable —
    they are the prior-first loop's calibration/overfitting-defense backend. Catches a module
    surviving import but gutted of its defense function.
    """
    mod = importlib.import_module(modpath)
    assert hasattr(mod, symbol), f"{modpath}.{symbol} missing — overfitting defense gutted"
    assert callable(getattr(mod, symbol))
