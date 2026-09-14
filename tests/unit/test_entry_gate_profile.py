"""EntryGateProfile — 전략별 진입 게이트 (돌파 open upside · 눌림 fixed target).

B-slice 2026-07-15: 돌파는 고정 목표가 R:R hard gate/chase RR 면제, 눌림은 유지.
"""
from __future__ import annotations

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.watcher import Watcher
from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.portfolio_gates import rr_too_low
from stockbot.risk.risk_engine import RiskEngine
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.strategies.entry_gate import (
    GATE_DEFAULT_CONSERVATIVE,
    GATE_FIXED_TARGET,
    GATE_OPEN_UPSIDE,
    POLICY_FIXED_TARGET,
    POLICY_OPEN_UPSIDE,
    profile_for_spec,
    resolve_entry_gate,
)
from stockbot.strategies.strategy_spec import resolve_strategy, resolve_strategy_id


def test_breakout_specs_open_upside():
    for pb in (
        "INTRADAY_ORB",
        "SWING_BREAKOUT",
        "INTRADAY_MOMENTUM_CHASE",
        "EVENT_CONTINUATION",
    ):
        g = resolve_entry_gate(playbook=pb)
        assert g == GATE_OPEN_UPSIDE
        assert g.enforce_min_rr is False
        assert g.chase_rr_gate is False
        assert g.policy_id == POLICY_OPEN_UPSIDE


def test_pullback_fixed_target_reclaim_separate():
    for pb in (
        "SWING_PULLBACK_BUY",
        "INTRADAY_PULLBACK_RETEST",
        "VALUE_PULLBACK_BUY",
        "WYCKOFF_SPRING",
    ):
        g = resolve_entry_gate(playbook=pb)
        assert g == GATE_FIXED_TARGET
        assert g.enforce_min_rr is True
        assert g.chase_rr_gate is True
        assert g.policy_id == POLICY_FIXED_TARGET
    # EB-4: RECLAIM archetype → GATE_RECLAIM (wait_family 차등)
    from stockbot.strategies.entry_gate import GATE_RECLAIM

    g_rc = resolve_entry_gate(playbook="INTRADAY_VWAP_RECLAIM")
    assert g_rc == GATE_RECLAIM
    assert g_rc.enforce_min_rr is True
    assert g_rc.chase_rr_gate is True
    assert g_rc.policy_id == POLICY_FIXED_TARGET


def test_unknown_defaults_conservative():
    assert resolve_entry_gate() == GATE_DEFAULT_CONSERVATIVE
    assert resolve_entry_gate(strategy_id="no_such_strategy") == GATE_DEFAULT_CONSERVATIVE
    assert resolve_entry_gate(playbook="NOT_A_PLAYBOOK") == GATE_DEFAULT_CONSERVATIVE


def test_profile_for_spec_matches_registry_archetype():
    assert profile_for_spec(resolve_strategy_id("S04_swing_breakout")) == GATE_OPEN_UPSIDE
    assert profile_for_spec(resolve_strategy("SWING_PULLBACK_BUY")) == GATE_FIXED_TARGET
    assert profile_for_spec(None) == GATE_DEFAULT_CONSERVATIVE


def test_w2s1_s06_trend_continuation_is_open_upside_not_fixed():
    """W2-S1(§3-J 최우선 fix): S06_trend_follow 는 archetype=PULLBACK 이지만 situation=
    trend_continuation 이라 게이트가 open_upside 여야 한다 — 구 archetype 분기의 GATE_FIXED_TARGET
    (enforce_min_rr=True·nearest RR hard)가 추세추종 러너를 죽이던 자기충돌 해소."""
    s06 = resolve_strategy_id("S06_trend_follow")
    assert s06.situation == "trend_continuation"
    g = profile_for_spec(s06)
    assert g == GATE_OPEN_UPSIDE
    assert g.enforce_min_rr is False   # 러너: 고정 목표 RR hard-block 면제
    assert g.chase_rr_gate is False
    assert g.policy_id == POLICY_OPEN_UPSIDE


def test_w2s1_gate_byte_identical_except_s06():
    """S06 외 전 전략: situation→gate 가 구 archetype→gate 와 byte-identical(이중 소유 해소 회귀 가드)."""
    from stockbot.strategies.entry_gate import GATE_RECLAIM
    from stockbot.strategies.strategy_spec import STRATEGY_REGISTRY

    def old_archetype_gate(spec):
        if spec.archetype == "BREAKOUT":
            return GATE_OPEN_UPSIDE
        if spec.archetype == "RECLAIM":
            return GATE_RECLAIM
        return GATE_FIXED_TARGET  # PULLBACK

    changed = [
        s.strategy_id for s in STRATEGY_REGISTRY
        if profile_for_spec(s) is not old_archetype_gate(s)
    ]
    assert changed == ["S06_trend_follow"], changed


def test_rr_too_low_enforce_false_exempt():
    # 동일 기하: DAY rr 1.6 < 2.0 → enforce True 차단, False 면제.
    assert rr_too_low(
        10_000.0, 9_500.0, 10_800.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0, enforce=True
    )
    assert not rr_too_low(
        10_000.0, 9_500.0, 10_800.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0, enforce=False
    )


def _risk_ctx(*, strategy_id=None, style="DAY", target=10_320.0):
    # entry 10000 stop 9800 R=200 target 10320 → rr 1.6 < DAY 2.0
    return RiskContext(
        symbol="005930",
        proposed_price=10_000.0,
        proposed_stop_loss=9_800.0,
        proposed_qty=10,
        current_spread_pct=0.1,
        volume_ratio=1.5,
        candidate_risk_flags=(),
        rsi_14=None,
        is_mtf_aligned=True,
        sector_score=70.0,
        style=style,
        proposed_target=target,
        strategy_id=strategy_id,
    )


def _portfolio():
    return PortfolioState(
        kill_switch_active=False,
        daily_pnl_pct=0.0,
        open_symbols=frozenset(),
        account_equity=10_000_000.0,
        data_quality_status="OK",
    )


def test_risk_engine_breakout_strategy_exempts_min_rr():
    engine = RiskEngine()
    # 낮은 RR + S04 돌파 전략 → RR_TOO_LOW 면제.
    r = engine.evaluate(
        _risk_ctx(strategy_id="S04_swing_breakout", style="SWING", target=10_320.0),
        _portfolio(),
    )
    assert r.hard_block != HardBlockCode.RR_TOO_LOW


def test_risk_engine_pullback_strategy_still_blocks_min_rr():
    engine = RiskEngine()
    # 낮은 RR + S03s 눌림 → 여전히 RR_TOO_LOW.
    r = engine.evaluate(
        _risk_ctx(strategy_id="S03s_pullback_swing", style="SWING", target=10_500.0),
        _portfolio(),
    )
    # rr = (10500-10000)/(10000-9800) = 2.5 < swing min 3.0
    assert r.hard_block == HardBlockCode.RR_TOO_LOW


def test_risk_engine_no_strategy_id_still_blocks_min_rr_conservative():
    engine = RiskEngine()
    r = engine.evaluate(_risk_ctx(strategy_id=None, style="DAY", target=10_320.0), _portfolio())
    assert r.hard_block == HardBlockCode.RR_TOO_LOW


def _orb_cand(*, scenario_target, scenario_stop, orb_high=100.0) -> CandidateItem:
    return CandidateItem(
        symbol="005930",
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=60.0,
        candidate_types=("INTRADAY_ORB",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=orb_high),
        activation_required=("rvol_confirm",),
        risk_flags=(),
        engine_votes=(),
        scenario_target=scenario_target,
        scenario_stop=scenario_stop,
    )


def test_watcher_breakout_low_rr_stays_immediate_open_upside():
    """돌파: 낮은 고정-TP RR 이어도 % chase 밴드 안이면 IMMEDIATE (chase_rr_gate OFF)."""
    c = _orb_cand(scenario_target=105.0, scenario_stop=98.0)  # rr at 103 = 0.4
    r = Watcher().evaluate(c, PriceSnapshot(symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=103.0))
    assert r.intent is TriggerIntent.IMMEDIATE


def test_watcher_breakout_pct_cap_still_demotes():
    """open upside 여도 % chase cap 초과는 QUEUE (품질 게이트 유지)."""
    c = _orb_cand(scenario_target=200.0, scenario_stop=98.0)  # healthy target
    r = Watcher().evaluate(c, PriceSnapshot(symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=103.6))
    assert r.intent is TriggerIntent.QUEUE
