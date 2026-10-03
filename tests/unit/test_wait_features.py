"""EB-7: WaitBetter 틱 피처 producer + reloader 배선."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

from stockbot.entry.band_advance import decide_band_advance
from stockbot.entry.wait_better import (
    FAMILY_SUPPORT,
    WB_LEVEL_GAP,
    WB_RVOL_DECAY,
    WB_TIME_MIN,
    evaluate_wait_better,
    policy_for_family,
)
from stockbot.entry.wait_features import (
    WaitFeatureState,
    WaitTickContext,
    build_wait_features,
    ideal_entry_level,
    score_spread_bps,
)
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioRecord,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 7, 15, 5, 0, 0, tzinfo=UTC)


def _view(**kl) -> CandidateItem:
    base = {"support": 90.0}
    base.update(kl)
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(**base), activation_required=(), risk_flags=(),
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
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def test_ideal_entry_level_band_best():
    assert ideal_entry_level(_rec()) == 95.0


def test_score_spread_narrow_high():
    s = score_spread_bps(100.0, 100.1, max_spread_bps=30.0)  # ~10 bps
    assert s is not None and s > 0.5


def test_score_spread_wide_zero():
    s = score_spread_bps(100.0, 101.0, max_spread_bps=30.0)  # 100 bps
    assert s == 0.0


def test_build_wait_features_level_gap_and_rvol_peak():
    rec = _rec()
    ctx = WaitTickContext(mark=97.0, rvol=2.0, atr=2.0, bid=96.9, ask=97.1)
    f1, st1 = build_wait_features(rec, ctx, now=_NOW, in_entry_zone=True)
    assert f1[WB_LEVEL_GAP] is not None and f1[WB_LEVEL_GAP] > 0  # 97 vs 95
    assert st1.rvol_peak == 2.0
    assert st1.band_entered_at == _NOW
    # peak rises
    ctx2 = WaitTickContext(mark=97.0, rvol=3.0, atr=2.0)
    _, st2 = build_wait_features(rec, ctx2, now=_NOW + timedelta(seconds=10), state=st1, in_entry_zone=True)
    assert st2.rvol_peak == 3.0
    # decay: now 1.0 vs peak 3.0 → strong wait
    ctx3 = WaitTickContext(mark=97.0, rvol=1.0, atr=2.0)
    f3, _ = build_wait_features(rec, ctx3, now=_NOW + timedelta(seconds=20), state=st2, in_entry_zone=True)
    assert f3[WB_RVOL_DECAY] == 1.0


def test_build_wait_features_missing_honest_none():
    f, _ = build_wait_features(
        _rec(), WaitTickContext(mark=None), now=_NOW, in_entry_zone=False,
    )
    assert f[WB_LEVEL_GAP] is None
    assert f[WB_RVOL_DECAY] is None
    assert f[WB_TIME_MIN] is None  # not entered


def test_features_drive_wait_better_support_family():
    rec = _rec()
    ctx = WaitTickContext(mark=97.0, rvol=1.0, atr=2.0, bid=96.95, ask=97.05)
    # seed peak high so decay fires
    st0 = WaitFeatureState(rvol_peak=3.0)
    feats, _ = build_wait_features(rec, ctx, now=_NOW, state=st0, in_entry_zone=True)
    # convert None→absent for evaluate (or leave None - evaluate treats missing as 0)
    pol = policy_for_family(FAMILY_SUPPORT)
    # build dict with only non-None as floats for clarity
    raw = {k: v for k, v in feats.items() if v is not None}
    res = evaluate_wait_better(raw, pol)
    # LEVEL-GAP + RVOL_DECAY should push score up
    assert res.score > 0.0


def test_decide_band_with_live_features_can_wait():
    rec = _rec()
    st0 = WaitFeatureState(rvol_peak=3.0)
    feats, _ = build_wait_features(
        rec,
        WaitTickContext(mark=97.0, rvol=1.0, atr=2.0, bid=96.9, ask=97.0),
        now=_NOW, state=st0, in_entry_zone=True,
    )
    pol = policy_for_family(FAMILY_SUPPORT)
    raw = {k: (0.0 if v is None else v) for k, v in feats.items()}
    a, reason = decide_band_advance(
        current_state="IN_BAND", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        wait_features=raw, wait_policy=pol,
    )
    # with strong signals may wait
    assert a is not None
    assert reason in ("wait_better", "loose_fill")


