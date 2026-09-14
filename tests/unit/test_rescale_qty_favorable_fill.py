"""EB-5: 유리 체결 qty 리스케일 — 1R 상한·anti-martingale·캡 전수."""
from __future__ import annotations

import math

import pytest

from stockbot.entry.entry_band import (
    rescale_qty_favorable_fill,
    rescale_qty_for_scenario_leg,
)
from stockbot.scenario.scenario_queue import Archetype, ScenarioRecord
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)


# ── 유리 체결 상향 (fill < worst) ─────────────────────────────────────────────
def test_favorable_fill_upsizes_vs_worst_case_plan():
    """worst 100 계획 qty 작음 → fill 95 이면 같은 1R 로 qty↑."""
    budget = 10_000.0
    stop = 90.0
    worst = 100.0
    # worst-case plan: per_share=10 → qty=1000
    planned = math.floor(budget / (worst - stop))
    assert planned == 1000
    r = rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=stop,
        band_worst=worst,
        risk_budget_krw=budget,
        planned_qty=planned,
    )
    assert r is not None
    assert r.favorable is True
    assert r.qty == math.floor(budget / 5.0)  # 2000
    assert r.qty > planned
    assert r.risk_used_krw <= budget + 1e-9
    assert r.qty * (95.0 - stop) <= budget + 1e-9


def test_one_r_never_exceeded_on_upsize():
    budget = 10_000.0
    r = rescale_qty_favorable_fill(
        fill_price=95.0, plan_stop=90.0, band_worst=100.0, risk_budget_krw=budget,
    )
    assert r is not None
    assert r.risk_used_krw <= budget + 1e-9
    assert r.qty * (r.fill_price - r.plan_stop) <= r.residual_risk_krw + 1e-9


def test_already_committed_reduces_residual():
    """이미 커밋된 leg risk 차감 후 잔여만 사용."""
    r = rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=10_000.0,
        already_committed_risk_krw=6_000.0,  # residual 4000
    )
    assert r is not None
    assert r.residual_risk_krw == pytest.approx(4_000.0)
    assert r.qty == math.floor(4_000.0 / 5.0)  # 800
    assert r.risk_used_krw <= 4_000.0 + 1e-9


def test_anti_martingale_cap_blocks_oversize():
    """planned_qty_cap 이 상한 — 유리여도 leg 비증가/캡 준수."""
    r = rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=10_000.0,  # raw 2000
        planned_qty_cap=500,
    )
    assert r is not None
    assert r.qty == 500
    assert r.capped_by == "anti_martingale"


def test_notional_cap():
    r = rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=1_000_000.0,  # huge risk → notional binds
        max_notional_krw=9_500.0,  # 100 shares * 95
    )
    assert r is not None
    assert r.qty == 100
    assert r.capped_by == "notional"
    assert r.qty * 95.0 <= 9_500.0 + 1e-9


def test_caps_compose_min():
    """risk / anti-martingale / notional 중 최소."""
    r = rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=10_000.0,  # 2000
        planned_qty_cap=300,
        max_notional_krw=95.0 * 250,  # 250
    )
    assert r is not None
    assert r.qty == 250
    assert r.capped_by == "notional"


# ── 비유리 (fill ≥ worst) — 상향 금지 ────────────────────────────────────────
def test_unfavorable_fill_does_not_upsize_above_planned():
    planned = 100
    r = rescale_qty_favorable_fill(
        fill_price=100.0,  # = worst
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=50_000.0,  # raw would be 5000
        planned_qty=planned,
    )
    assert r is not None
    assert r.favorable is False
    assert r.qty == planned
    assert r.qty * 10.0 <= 50_000.0 + 1e-9


def test_unfavorable_above_worst_same():
    r = rescale_qty_favorable_fill(
        fill_price=105.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=15_000.0,
        planned_qty=50,
    )
    assert r is not None
    assert r.favorable is False
    assert r.qty == 50


def test_unfavorable_planned_shrinks_if_risk_tight():
    """비유리라도 planned 가 residual 초과면 축소(1R 준수)."""
    r = rescale_qty_favorable_fill(
        fill_price=100.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=500.0,  # max qty 50
        planned_qty=200,
    )
    assert r is not None
    assert r.qty == 50
    assert r.risk_used_krw <= 500.0 + 1e-9


# ── 경계·실패 ────────────────────────────────────────────────────────────────
def test_fill_at_or_below_stop_returns_none():
    assert rescale_qty_favorable_fill(
        fill_price=90.0, plan_stop=90.0, band_worst=100.0, risk_budget_krw=10_000.0,
    ) is None
    assert rescale_qty_favorable_fill(
        fill_price=89.0, plan_stop=90.0, band_worst=100.0, risk_budget_krw=10_000.0,
    ) is None


def test_exhausted_budget_returns_none():
    assert rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=10_000.0,
        already_committed_risk_krw=10_000.0,
    ) is None


def test_budget_below_one_share_none():
    assert rescale_qty_favorable_fill(
        fill_price=95.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=4.0,  # < per_share 5
    ) is None


@pytest.mark.parametrize(
    "bad",
    [
        {"fill_price": float("nan")},
        {"plan_stop": float("inf")},
        {"band_worst": -1.0},
        {"risk_budget_krw": 0.0},
        {"already_committed_risk_krw": -1.0},
    ],
)
def test_invalid_inputs_none(bad):
    base = {
        "fill_price": 95.0, "plan_stop": 90.0, "band_worst": 100.0,
        "risk_budget_krw": 10_000.0,
    }
    base.update(bad)
    assert rescale_qty_favorable_fill(**base) is None


def test_point_band_fill_equals_worst_not_favorable():
    """점 구간 best=worst: fill==worst → 상향 없음."""
    r = rescale_qty_favorable_fill(
        fill_price=100.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=10_000.0,
        planned_qty=100,
    )
    assert r is not None
    assert r.favorable is False
    assert r.qty == 100


def test_multi_leg_anti_martingale_leg2_cap():
    """leg2 캡 = leg1 planned qty 이하(비증가)."""
    leg1_planned = 100
    # favorable deep fill would want more shares for same R
    r = rescale_qty_favorable_fill(
        fill_price=92.0,
        plan_stop=90.0,
        band_worst=100.0,
        risk_budget_krw=5_000.0,  # residual for leg2 after leg1 took half of 10k
        already_committed_risk_krw=0.0,
        planned_qty_cap=leg1_planned,  # cannot exceed leg1
    )
    assert r is not None
    assert r.qty <= leg1_planned
    # raw would be floor(5000/2)=250 → capped 100
    assert r.qty == 100
    assert r.capped_by == "anti_martingale"


def _view() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def test_rescale_for_scenario_leg1_favorable():
    rec = ScenarioRecord(
        symbol="005930",
        playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0,
        entry1_best=95.0,
        stop=90.0,
        candidate_view=_view(),
        plan_qty_leg1=100,
        plan_risk_krw=1_000.0,
    )
    r = rescale_qty_for_scenario_leg(
        rec, fill_price=95.0, risk_budget_krw=10_000.0, leg=1,
    )
    assert r is not None
    assert r.favorable is True
    assert r.qty > 100  # upsize vs worst plan
    assert r.risk_used_krw <= 10_000.0 + 1e-9


def test_rescale_for_scenario_leg2_anti_martingale_default():
    rec = ScenarioRecord(
        symbol="005930",
        playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0,
        entry2=95.0,
        entry1_best=100.0,
        entry2_best=92.0,
        stop=90.0,
        candidate_view=_view(),
        plan_qty_leg1=80,
        plan_qty_leg2=40,
    )
    r = rescale_qty_for_scenario_leg(
        rec, fill_price=92.0, risk_budget_krw=10_000.0, leg=2,
    )
    assert r is not None
    # leg2 anti-martingale cap defaults to plan_qty_leg1=80
    assert r.qty <= 80
