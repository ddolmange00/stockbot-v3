"""EB-3: WaitBetter 가중 합 · family 신호 세트 · thr 유함 · 결측=0 · score0→loose."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.entry.band_advance import BandAction, decide_band_advance
from stockbot.entry.wait_better import (
    FAMILY_OPEN,
    FAMILY_RETEST,
    FAMILY_SCALP,
    FAMILY_SUPPORT,
    WB_LEVEL_GAP,
    WB_RETEST_TOUCH,
    WB_RVOL_DECAY,
    WB_TIME_MIN,
    WaitBetterPolicy,
    evaluate_wait_better,
    policy_for_family,
    score_level_gap,
    score_rvol_decay,
)
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 7, 15, 2, 0, 0, tzinfo=UTC)


# ── 가중 합 계약 ──────────────────────────────────────────────────────────────
def test_weighted_sum_no_and():
    """단일 축만 강해도 thr 넘으면 WAIT (AND 다단 아님)."""
    pol = policy_for_family(FAMILY_SUPPORT)  # thr=0.35, LEVEL_GAP w=0.5
    # LEVEL_GAP=1.0 → contrib 0.5 ≥ 0.35
    r = evaluate_wait_better({WB_LEVEL_GAP: 1.0}, pol)
    assert r.wait_better is True
    assert r.loose_fill is False
    assert r.score == pytest.approx(0.5)


def test_missing_signal_zero_contribution():
    pol = policy_for_family(FAMILY_SUPPORT)
    r = evaluate_wait_better({WB_LEVEL_GAP: 1.0}, pol)  # others missing
    # only first weight*1
    assert r.score == pytest.approx(0.50)
    # RVOL and TIME contrib 0
    by_id = {c[0]: c[1] for c in r.contributions}
    assert by_id[WB_RVOL_DECAY] == 0.0
    assert by_id[WB_TIME_MIN] == 0.0


def test_all_missing_score_zero_loose_fill():
    """지표 전무 → score=0 → loose fill."""
    pol = policy_for_family(FAMILY_SUPPORT)
    r = evaluate_wait_better({}, pol)
    assert r.score == 0.0
    assert r.wait_better is False
    assert r.loose_fill is True
    r2 = evaluate_wait_better(None, pol)
    assert r2.loose_fill is True


def test_below_thr_loose_fill():
    pol = policy_for_family(FAMILY_SUPPORT)  # thr 0.35
    # TIME only w=0.2 * 1.0 = 0.2 < 0.35
    r = evaluate_wait_better({WB_TIME_MIN: 1.0}, pol)
    assert r.score == pytest.approx(0.2)
    assert r.loose_fill is True


def test_scalp_wait_disabled_always_loose():
    pol = policy_for_family(FAMILY_SCALP)
    assert pol.enabled is False
    r = evaluate_wait_better({WB_LEVEL_GAP: 1.0}, pol)
    assert r.loose_fill is True
    assert r.wait_better is False


def test_family_sets_minimum_three():
    """§2-5 최소 3 family 신호 세트 존재."""
    support = policy_for_family(FAMILY_SUPPORT)
    retest = policy_for_family(FAMILY_RETEST)
    open_u = policy_for_family(FAMILY_OPEN)
    assert WB_LEVEL_GAP in support.signal_ids
    assert WB_RETEST_TOUCH in retest.signal_ids
    assert WB_RVOL_DECAY in open_u.signal_ids
    assert support.thr <= 0.5 and retest.thr <= 0.5
    assert open_u.thr <= 0.5


def test_unknown_family_falls_back_default():
    pol = policy_for_family("NOT_A_FAMILY")
    assert pol.family == "DEFAULT_CONSERVATIVE"


def test_nonfinite_feature_treated_as_zero():
    pol = policy_for_family(FAMILY_SUPPORT)
    r = evaluate_wait_better({WB_LEVEL_GAP: float("nan")}, pol)
    assert r.score == 0.0
    assert r.loose_fill is True


def test_policy_rejects_and_style_unknown_signal():
    with pytest.raises(ValueError, match="unknown wait signal"):
        WaitBetterPolicy(
            family="X", signal_ids=("NOT_WB",), weights=(1.0,), thr=0.3,
        )
    with pytest.raises(ValueError, match="length mismatch"):
        WaitBetterPolicy(
            family="X", signal_ids=(WB_LEVEL_GAP,), weights=(1.0, 2.0), thr=0.3,
        )


def test_score_rvol_decay_helper():
    assert score_rvol_decay(None, 2.0) is None
    assert score_rvol_decay(0.5, 2.0, k=0.7) == 1.0  # 0.25 ratio < k
    assert score_rvol_decay(2.0, 2.0) == 0.0


def test_score_level_gap_helper():
    assert score_level_gap(None, 100.0) is None
    assert score_level_gap(100.0, 100.0) == 0.0  # at ideal
    assert score_level_gap(110.0, 100.0, eps_frac=0.003) == 1.0


# ── band_advance 연동 ─────────────────────────────────────────────────────────
def test_in_band_wait_better_stays_none():
    pol = policy_for_family(FAMILY_SUPPORT)
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        wait_features={WB_LEVEL_GAP: 1.0},
        wait_policy=pol,
    )
    assert a is BandAction.NONE and r == "wait_better"


def test_in_band_loose_fill_when_score_zero():
    pol = policy_for_family(FAMILY_SUPPORT)
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        wait_features={},
        wait_policy=pol,
    )
    assert a is BandAction.LOOSE_FILL and r == "loose_fill"


def test_edge_force_beats_wait_better():
    """D1: edge FORCE 는 WAIT true여도 강제."""
    pol = policy_for_family(FAMILY_SUPPORT)
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=100.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        wait_features={WB_LEVEL_GAP: 1.0, WB_RVOL_DECAY: 1.0},
        wait_policy=pol,
    )
    assert a is BandAction.FORCE and r == "force_at_edge"


def test_without_wait_policy_in_band_stays_compat():
    a, _ = decide_band_advance(
        current_state="IN_BAND", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.NONE


# ── store advance_band wait_enabled ───────────────────────────────────────────
def _view() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _rec(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "INTRADAY_PULLBACK_RETEST",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry1_best": 95.0,
        "stop": 90.0,
        "candidate_view": _view(),
        "style": "DAY",
    }
    base.update(over)
    return ScenarioRecord(**base)


def test_store_wait_enabled_loose_fill_triggers(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_rec(), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)  # enter band
    assert store.active_records()[0].state is ScenarioState.IN_BAND
    # no features → score0 → loose
    trs = store.advance_band(
        lambda _s: 97.0,
        now=_NOW + timedelta(seconds=1),
        wait_enabled=True,
        wait_family_fn=lambda _r: FAMILY_SUPPORT,
        wait_features_fn=lambda _r: {},
    )
    assert len(trs) == 1
    assert trs[0].to_state is ScenarioState.TRIGGERED
    assert trs[0].reason == "loose_fill"


def test_store_wait_enabled_wait_stays_in_band(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_rec(), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)
    trs = store.advance_band(
        lambda _s: 97.0,
        now=_NOW + timedelta(seconds=1),
        wait_enabled=True,
        wait_family_fn=lambda _r: FAMILY_SUPPORT,
        wait_features_fn=lambda _r: {WB_LEVEL_GAP: 1.0},
    )
    assert trs == []
    assert store.active_records()[0].state is ScenarioState.IN_BAND
