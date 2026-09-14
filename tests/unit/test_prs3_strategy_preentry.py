"""P-RS-3: 패턴→strategy 재매핑 · pre-entry 시나리오 큐 재작성."""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

from stockbot.entry.watch.models import Archetype
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.pattern_reeval import (
    PatternHit,
    PatternHitStatus,
    PatternReevalSnapshot,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.strategy_remap import (
    decide_pattern_strategy_remap,
    resolve_strategy_from_pattern_tag,
)
from stockbot.scenario.preentry_rescenario import PreEntryAction, decide_preentry_rescenario
from stockbot.scenario.scenario_queue import (
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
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


# ── 2026-07-17 라이브 결함: raise-only 스탑 상향 vs 사다리/밴드 불변식 충돌 ─────────────────
def _ladder_rec(symbol: str = "005930", **over) -> ScenarioRecord:
    base = {
        "symbol": symbol,
        "playbook": "SWING_BREAKOUT",
        "archetype": Archetype.BREAKOUT,
        "entry1": 100.0,
        "stop": 90.0,
        "candidate_view": _candidate(symbol),
        "entry2": 95.0,
        "target": 110.0,
        "entry1_best": 98.0,
        "entry2_best": 93.0,
        "plan_qty_leg1": 10,
        "plan_qty_leg2": 10,
        "plan_risk_krw": 100000.0,
        "style": "DAY",
    }
    base.update(over)
    return ScenarioRecord(**base)


def test_rewrite_stop_raise_above_entry2_invalidates_leg2(tmp_path: Path):
    """① 새 stop >= entry2 → 2차 leg 무효화(entry2/entry2_best/plan_qty_leg2=None)·stop 상향 유지.
    구 코드는 __post_init__(stop < entry2 < entry1) 충돌로 ScenarioRecordError(실로그 17:02)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    updated = store.rewrite_preentry(enq.scenario_id, stop=96.0, now=now)
    assert updated is not None
    assert updated.stop == 96.0            # 상향 유지
    assert updated.entry2 is None          # 2차 leg 무효화
    assert updated.entry2_best is None
    assert updated.plan_qty_leg2 is None
    assert updated.entry1 == 100.0         # entry1 불변
    assert updated.plan_qty_leg1 == 10     # 1차 사이징 보존
    assert updated.entry1_best == 98.0     # stop 96 < 98 → leg1 band 보존


def test_rewrite_stop_raise_boundary_equal_entry2_invalidates(tmp_path: Path):
    """② 경계 stop == entry2 → 불변식이 strict(stop < entry2)라 동일하게 무효화."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    updated = store.rewrite_preentry(enq.scenario_id, stop=95.0, now=now)
    assert updated is not None
    assert updated.stop == 95.0
    assert updated.entry2 is None


def test_rewrite_stop_raise_above_entry2_best_only_demotes_band(tmp_path: Path):
    """동일 클래스: stop 이 entry2_best 위·entry2 아래 → band 유리변만 무효(점 구간)·entry2 보존."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    updated = store.rewrite_preentry(enq.scenario_id, stop=94.0, now=now)  # 93 <= 94 < 95
    assert updated is not None
    assert updated.stop == 94.0
    assert updated.entry2 == 95.0          # 2차 leg 유지(94 < 95)
    assert updated.entry2_best is None     # band 하단만 점 구간 강등
    assert updated.plan_qty_leg2 == 10


def test_rewrite_stop_raise_above_entry1_best_demotes_leg1_band(tmp_path: Path):
    """동일 클래스: stop 이 entry1_best(98) 위로 → leg1 band 점 구간 강등(entry1 불변·불변식 통과)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    updated = store.rewrite_preentry(enq.scenario_id, stop=98.5, now=now)  # 98 <= 98.5 < 100
    assert updated is not None
    assert updated.stop == 98.5
    assert updated.entry1_best is None     # leg1 band 점 구간 강등
    assert updated.entry2 is None          # 98.5 >= 95 → 2차 leg 도 무효화


def test_rewrite_leg2_invalidation_recomputes_plan_risk_krw(tmp_path: Path):
    """W7 item2: leg2 무효화 시 plan_risk_krw 를 살아남은 leg1 기준으로 재계산(2-leg worst-case 과대
    잔존 해소). intake 산식(TrancheLeg.risk_krw = qty*(entry-stop))과 동일 SSOT."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    assert enq.plan_risk_krw == 100000.0        # intake 2-leg worst-case
    updated = store.rewrite_preentry(enq.scenario_id, stop=96.0, now=now)  # 96 >= entry2(95)
    assert updated is not None
    assert updated.entry2 is None               # leg2 무효화
    # leg1-only worst-case = plan_qty_leg1 * (entry1 - new_stop) = 10 * (100 - 96) = 40
    assert updated.plan_risk_krw == 40.0
    assert updated.plan_qty_leg1 == 10          # qty 재사이징은 집행층 소관 — 불변


def test_rewrite_leg2_invalidation_honest_none_when_unsized(tmp_path: Path):
    """plan_qty_leg1 미사이징(None)이면 plan_risk_krw 재계산 불가 → None(honest-None)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(
        _ladder_rec(plan_qty_leg1=None, plan_qty_leg2=None, plan_risk_krw=None),
        data_quality="OK", now=now,
    )
    updated = store.rewrite_preentry(enq.scenario_id, stop=96.0, now=now)
    assert updated is not None
    assert updated.entry2 is None
    assert updated.plan_risk_krw is None


def test_rewrite_partial_raise_recomputes_plan_risk_both_legs(tmp_path: Path):
    """검수 fix1: stop 부분상향(leg 구성 불변·entry2 미달)도 plan_risk_krw 재계산 — stop 이 오르면
    worst-case 리스크는 줄어든다(2-leg 생존 합산·intake 산식 재사용)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    assert enq.plan_risk_krw == 100000.0        # intake 시점 값(픽스처)
    updated = store.rewrite_preentry(enq.scenario_id, stop=92.0, now=now)  # 92 < entry2_best(93) — 구성 불변
    assert updated is not None
    assert updated.entry2 == 95.0               # 2차 leg 유지
    assert updated.entry2_best == 93.0          # band 도 유지(92 < 93)
    # 재계산 = 10*(100-92) + 10*(95-92) = 110 — stale 2-leg 100000 대비 정직 감소.
    assert updated.plan_risk_krw == 110.0


def test_rewrite_band_demotion_also_recomputes_plan_risk(tmp_path: Path):
    """band 하단만 강등(entry2 보존)이어도 stop 이 올랐으면 plan_risk_krw 재계산(fix1 동일 클래스)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    updated = store.rewrite_preentry(enq.scenario_id, stop=94.0, now=now)  # 93 <= 94 < 95
    assert updated is not None
    assert updated.entry2 == 95.0               # 2차 leg 유지
    # 재계산 = 10*(100-94) + 10*(95-94) = 70.
    assert updated.plan_risk_krw == 70.0


def test_rewrite_partial_raise_unsized_keeps_existing_plan_risk(tmp_path: Path):
    """부분상향인데 살아남은 leg 가 미사이징(qty None)이면 재계산 불가 — 기존 값 유지(날조 금지)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    enq = store.enqueue(
        _ladder_rec(plan_qty_leg1=None, plan_qty_leg2=None, plan_risk_krw=100000.0),
        data_quality="OK", now=now,
    )
    updated = store.rewrite_preentry(enq.scenario_id, stop=92.0, now=now)
    assert updated is not None
    assert updated.plan_risk_krw == 100000.0    # 재계산 불가 → 기존 유지(honest)


def test_rewrite_pass_per_record_isolation(tmp_path: Path):
    """③ pass 격리: 한 레코드 rewrite raise → warning+continue, 나머지 레코드 rewrite 진행."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    bad = store.enqueue(_ladder_rec("000001"), data_quality="OK", now=now)
    store.enqueue(_ladder_rec("000002"), data_quality="OK", now=now)

    orig = store.rewrite_preentry

    def _flaky(scenario_id, **kw):
        if scenario_id == bad.scenario_id:
            raise RuntimeError("injected record failure")
        return orig(scenario_id, **kw)

    store.rewrite_preentry = _flaky  # 인스턴스 패치(격리 seam 검증)
    try:
        store.rewrite_preentry_pass(  # 예외 전파 없음
            lambda s: 102.0,
            lambda r, m: _snap_primary(support=94.0, target=120.0),
            now=now, enabled=True,
        )
    finally:
        store.rewrite_preentry = orig
    by_sym = {r.symbol: r for r in store.active_records()}
    assert by_sym["000001"].stop == 90.0   # 실패 레코드 = 원본 유지(유실 아님)
    assert by_sym["000002"].stop == 94.0   # 나머지 레코드 rewrite 진행(구 코드는 pass 전체 abort)


def test_rewrite_pass_live_repro_stop_above_entry2(tmp_path: Path):
    """실로그 재현(pass 경유): REWRITE stop 이 entry2 위 → 종전 ScenarioRecordError 로 pass abort,
    수정 후 = leg2 무효화된 갱신 레코드·pass 완주."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    now = datetime(2026, 7, 17, 8, 0, 0, tzinfo=UTC)
    store.enqueue(_ladder_rec(), data_quality="OK", now=now)
    store.rewrite_preentry_pass(
        lambda s: 102.0,
        lambda r, m: _snap_primary(support=96.0, target=120.0),  # stop 96 > entry2 95
        now=now, enabled=True,
    )
    active = store.active_records()
    assert len(active) == 1
    assert active[0].stop == 96.0
    assert active[0].entry2 is None
