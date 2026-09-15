"""EB-4: EntryGateProfile 확장 + scenario invalidation evaluator 배선."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

from stockbot.entry.wait_better import FAMILY_OPEN, FAMILY_RECLAIM, FAMILY_SUPPORT
from stockbot.scenario.invalidation import (
    evaluate_scenario_invalidation,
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
from stockbot.strategies.entry_gate import (
    GATE_FIXED_TARGET,
    GATE_OPEN_UPSIDE,
    GATE_RECLAIM,
    GATE_SCALP,
    resolve_entry_gate,
)

_NOW = datetime(2026, 7, 15, 3, 0, 0, tzinfo=UTC)


def _view(**kl_over) -> CandidateItem:
    # support only (zone_* 부분 설정 금지 — 계약 all-or-nothing)
    kl = {"support": 90.0}
    kl.update(kl_over)
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(**kl), activation_required=(), risk_flags=(),
        engine_votes=(),
    )


def _rec(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "SWING_PULLBACK_BUY",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry1_best": 95.0,
        "stop": 90.0,
        "candidate_view": _view(),
        "invalidation": ("support_break_intraday",),
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


# ── EntryGateProfile family 차등 (≥3) ─────────────────────────────────────────
def test_three_family_profiles_differ_on_wait_and_band():
    open_g = GATE_OPEN_UPSIDE
    support_g = GATE_FIXED_TARGET
    scalp_g = GATE_SCALP
    assert open_g.wait_family == FAMILY_OPEN
    assert support_g.wait_family == FAMILY_SUPPORT
    assert scalp_g.wait_better_enabled is False
    assert open_g.band_atr_frac > 0.0
    assert support_g.band_atr_frac > open_g.band_atr_frac
    assert scalp_g.band_atr_frac == 0.0
    assert open_g.stop_width_hard is False
    assert open_g.force_at_edge is True


def test_reclaim_wait_family_maps_to_reclaim_gate():
    """STR-3(2026-09-15): RECLAIM 셋업(S02)은 삭제됐다 — playbook 경로는 사라졌고, 구 원장·
    템플릿 family 문자열로 들어오는 판독 경로만 남는다(그 매퍼가 여전히 RECLAIM 프로파일을 준다)."""
    from stockbot.strategies.entry_gate import profile_for_wait_family

    g = profile_for_wait_family(FAMILY_RECLAIM)
    assert g == GATE_RECLAIM
    assert g.wait_family == FAMILY_RECLAIM
    assert g.enforce_min_rr is True


def test_breakout_still_open_upside_with_eb4_fields():
    g = resolve_entry_gate(playbook="SWING_BREAKOUT")
    assert g == GATE_OPEN_UPSIDE
    assert g.wait_better_enabled is True
    assert g.enforce_min_rr is False


def test_wait_policy_respects_enabled_flag():
    assert GATE_OPEN_UPSIDE.wait_policy().enabled is True
    assert GATE_SCALP.wait_policy().enabled is False


# ── scenario invalidation evaluator ───────────────────────────────────────────
def test_scenario_invalidation_fires_on_support_break():
    rec = _rec(invalidation=("support_break_intraday",))
    # support=90, buffer 0.5% → threshold 89.55; price 89 → fire
    report = evaluate_scenario_invalidation(rec, price=89.0)
    assert report.invalidated is True
    assert "support_break_intraday" in report.fired


def test_scenario_invalidation_not_fired_above_support():
    rec = _rec(invalidation=("support_break_intraday",))
    assert evaluate_scenario_invalidation(rec, price=95.0).invalidated is False


def test_scenario_empty_invalidation_never_hits():
    rec = _rec(invalidation=())
    assert evaluate_scenario_invalidation(rec, price=50.0).invalidated is False


def test_advance_band_uses_scenario_invalidation(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_rec(invalidation=("support_break_intraday",)), now=_NOW)
    # enter band first
    store.advance_band(lambda _s: 97.0, now=_NOW)
    assert store.active_records()[0].state is ScenarioState.IN_BAND
    # support break
    trs = store.advance_band(
        lambda _s: 89.0,
        now=_NOW + timedelta(seconds=1),
        use_scenario_invalidation=True,
    )
    # price 89 <= stop 90 → price_stop ABORT may fire first (same outcome)
    assert len(trs) == 1
    assert trs[0].to_state is ScenarioState.ABORTED
    assert store.active_records() == []


def test_advance_band_token_invalidation_above_stop(tmp_path):
    """stop 아래가 아닌 support break 만으로 ABORT (stop=80, support=90, mark=89)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(
        _rec(stop=80.0, entry1=100.0, entry1_best=95.0,
             invalidation=("support_break_intraday",)),
        now=_NOW,
    )
    store.advance_band(lambda _s: 97.0, now=_NOW)
    trs = store.advance_band(
        lambda _s: 89.0,  # > stop 80, < support break threshold
        now=_NOW + timedelta(seconds=1),
        use_scenario_invalidation=True,
    )
    assert len(trs) == 1
    assert trs[0].to_state is ScenarioState.ABORTED
    assert trs[0].reason == "invalidation"


def test_advance_band_entry_gate_profile_force_and_wait(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    # pullback playbook → GATE_FIXED_TARGET wait_family SUPPORT
    store.enqueue(_rec(playbook="SWING_PULLBACK_BUY"), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)
    # wait with features that trigger wait_better
    from stockbot.entry.wait_better import WB_LEVEL_GAP

    trs = store.advance_band(
        lambda _s: 97.0,
        now=_NOW + timedelta(seconds=1),
        wait_enabled=True,
        use_entry_gate_profile=True,
        wait_features_fn=lambda _r: {WB_LEVEL_GAP: 1.0},
    )
    assert trs == []
    assert store.active_records()[0].state is ScenarioState.IN_BAND
