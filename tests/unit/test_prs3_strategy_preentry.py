"""P-RS-3: 패턴→strategy 재매핑 · pre-entry 시나리오 큐 재작성."""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

from trade.entry.preentry_rescenario import PreEntryAction, decide_preentry_rescenario
from trade.entry.scenario_queue import (
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from trade.entry.watch.models import Archetype
from trade.manage.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from trade.manage.pattern_reeval import (
    PatternHit,
    PatternHitStatus,
    PatternReevalSnapshot,
)
from trade.manage.position_manager import PositionManager
from trade.manage.strategy_remap import (
    decide_pattern_strategy_remap,
    resolve_strategy_from_pattern_tag,
)
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)


def _snap_primary(tag: str = "BULL_FLAG", target: float = 130.0, support: float = 95.0):
    p = PatternHit(
        engine="t", tag=tag, status=PatternHitStatus.DETECTED,
        support=support, resistance=120.0, pattern_target=target, bullish=True,
    )
    return PatternReevalSnapshot(
        hits=(p,), primary=p, bearish_risk=False,
        primary_support=support, primary_resistance=120.0, primary_target=target,
        n_bullish_evaluated=1, n_bullish_alive=1,
    )


def test_resolve_pattern_tag_to_swing_strategy():
    assert resolve_strategy_from_pattern_tag("BULL_FLAG") == "S04_swing_breakout"
    assert resolve_strategy_from_pattern_tag("RECTANGLE") == "S04_swing_breakout"
    assert resolve_strategy_from_pattern_tag("NOPE") is None


def test_decide_remap_swing_winner_only():
    assert decide_pattern_strategy_remap(
        current_strategy_id="S06_trend_follow",
        style_at_entry="SWING",
        pattern_tag="BULL_FLAG",
        mfe_r=1.0,
    ) == "S04_swing_breakout"
    # 이미 동일 strategy
    assert decide_pattern_strategy_remap(
        current_strategy_id="S04_swing_breakout",
        style_at_entry="SWING",
        pattern_tag="BULL_FLAG",
        mfe_r=1.0,
    ) is None
    # 단타 style 거부
    assert decide_pattern_strategy_remap(
        current_strategy_id="S01_orb",
        style_at_entry="DAY",
        pattern_tag="BULL_FLAG",
        mfe_r=1.0,
    ) is None
    # 패자 거부
    assert decide_pattern_strategy_remap(
        current_strategy_id="S06_trend_follow",
        style_at_entry="SWING",
        pattern_tag="BULL_FLAG",
        mfe_r=0.1,
    ) is None


def test_manage_rescenario_strategy_remap():
    # 미등록 strategy_id → 글로벌 ManageParams(전략 오버라이드 TP 선점 회피)
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=90.0, per_share_risk=10.0,
        qty_initial=10, qty_open=10, current_stop=100.0,
        high_water_price=115.0, state=PositionState.INITIAL_RISK,
        strategy_id="S06_trend_follow_sim",
        structure_lo=95.0, target_at_entry=None,
        style_at_entry="SWING",
    )
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        strategy_remap_enabled=True,
        strategy_remap_min_mfe_r=0.5,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        rescenario_min_mfe_r=99.0,
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
    ))
    r = pm.manage(
        pos,
        ManageContext(
            last_price=110.0, data_ok=True, bars_held=2,
            pattern_snapshot=_snap_primary("BULL_FLAG", target=None, support=None),
        ),
    )
    assert r.action is PositionAction.RESCENARIO
    assert r.reason == "pattern_strategy_remap"
    assert r.new_strategy_id == "S04_swing_breakout"


def test_preentry_decide_rewrite_stop_and_target():
    snap = _snap_primary(tag="DAY_LOW", target=130.0, support=96.0)
    # force tag for axis reason — support/target still set
    d = decide_preentry_rescenario(
        entry1=100.0, stop=90.0, target=110.0, last_price=102.0, snapshot=snap,
    )
    assert d.action is PreEntryAction.REWRITE
    assert d.stop == 96.0
    assert d.target == 130.0
    assert d.entry1 == 100.0


def test_preentry_decide_abort_bearish():
    snap = PatternReevalSnapshot(
        hits=(),
        primary=None,
        bearish_risk=True,
        primary_support=None,
        primary_resistance=None,
        primary_target=None,
        n_bullish_evaluated=0,
        n_bullish_alive=0,
    )
    d = decide_preentry_rescenario(
        entry1=100.0, stop=90.0, target=110.0, last_price=102.0, snapshot=snap,
    )
    assert d.action is PreEntryAction.ABORT


def _candidate(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def test_queue_rewrite_and_abort_preentry(tmp_path: Path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 15, 1, 0, 0, tzinfo=UTC)
    rec = ScenarioRecord(
        symbol="005930",
        playbook="SWING_BREAKOUT",
        archetype=Archetype.BREAKOUT,
        entry1=100.0,
        stop=90.0,
        candidate_view=_candidate(),
        target=110.0,
        style="DAY",
    )
    enq = store.enqueue(rec, data_quality="OK", now=now)
    assert enq is not None
    sid = enq.scenario_id

    updated = store.rewrite_preentry(sid, stop=95.0, target=125.0, now=now)
    assert updated is not None
    assert updated.stop == 95.0
    assert updated.target == 125.0
    assert updated.entry1 == 100.0

    # stop 인하 거부
    assert store.rewrite_preentry(sid, stop=80.0, now=now) is None

    tr = store.abort_preentry(sid, now=now, reason="test_abort")
    assert tr is not None
    assert tr.to_state is ScenarioState.ABORTED
    assert store.active_records() == []


def test_rewrite_preentry_pass_integration(tmp_path: Path):
    store = ScenarioQueueStore(tmp_path / "q2.json")
    now = datetime(2026, 7, 15, 2, 0, 0, tzinfo=UTC)
    rec = ScenarioRecord(
        symbol="005930",
        playbook="SWING_BREAKOUT",
        archetype=Archetype.BREAKOUT,
        entry1=100.0,
        stop=90.0,
        candidate_view=_candidate(),
        target=110.0,
        style="DAY",
    )
    store.enqueue(rec, data_quality="OK", now=now)

    def mark_fn(sym: str) -> float:
        return 102.0

    def snap_fn(r, mark: float):
        return _snap_primary(support=94.0, target=120.0)

    store.rewrite_preentry_pass(mark_fn, snap_fn, now=now, enabled=True)
    active = store.active_records()
    assert len(active) == 1
    assert active[0].stop == 94.0
    assert active[0].target == 120.0
