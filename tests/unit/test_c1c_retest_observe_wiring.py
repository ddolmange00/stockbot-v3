"""C1c-1b-ii: observe ScenarioQueueReloader.advance → advance_retest 배선.

계약:
- retest_latch_enabled=False (default) → RETEST_ARMED 도달 불가(byte-compat / live-inert proxy)
- enabled=True + swing BREAKOUT + close 돌파 → WATCH→RETEST_ARMED
- 이어서 day_low 터치·close 홀드 → RETEST_ARMED→TRIGGERED
- DAY/비돌파 archetype 은 게이트 아웃
- order_loop 미배선 = 본 모듈 기본 False 만으로 live 미생산
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace

from trade.entry.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from trade.infra.runtime.observe_loop import ScenarioQueueReloader
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.utils.env_loader import Settings

_NOW = datetime(2026, 7, 15, 4, 0, 0, tzinfo=UTC)
_BUF = 0.5
_TOL = 0.5


def _view(symbol: str = "000660") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(resistance=200.0), activation_required=(),
        risk_flags=(), engine_votes=(),
        scenario_entry=200.0, scenario_stop=180.0,
    )


def _breakout_swing(**over) -> ScenarioRecord:
    base = {
        "symbol": "000660",
        "playbook": "momentum_breakout",
        "archetype": Archetype.BREAKOUT,
        "entry1": 200.0,
        "stop": 180.0,
        "candidate_view": _view("000660"),
        "target": 260.0,
        "zone_lo": 190.0,
        "zone_hi": 205.0,
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _ledger(tmp_path: Path, rec: ScenarioRecord) -> tuple[ScenarioQueueReloader, ScenarioQueueStore]:
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(rec, data_quality="OK", now=_NOW)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    return ScenarioQueueReloader(settings, store=store), store


def test_retest_latch_off_is_inert(tmp_path: Path):
    """default OFF = 종가 돌파해도 RETEST_ARMED 미도달(advance_retest 미호출).

    advance_all 은 zone 근접 시 APPROACH 라벨만 할 수 있음 — 래치 전용 상태는 아님.
    """
    ledger, store = _ledger(tmp_path, _breakout_swing())
    ledger.advance(
        lambda _s: 202.0,
        now=_NOW,
        retest_latch_enabled=False,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    st = store.active_records()[0].state
    assert st in (ScenarioState.WATCH, ScenarioState.APPROACH)
    assert st is not ScenarioState.RETEST_ARMED


def test_retest_latch_on_arms_then_triggers(tmp_path: Path):
    """enable: close 돌파→RETEST_ARMED → day_low 터치·홀드→TRIGGERED."""
    ledger, store = _ledger(tmp_path, _breakout_swing())

    # pass1: break (close=202 > 200*1.005)
    ledger.advance(
        lambda _s: 202.0,
        now=_NOW,
        retest_latch_enabled=True,
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED

    # pass2: retest confirm (low=200.5 touch, close=201 hold)
    ledger.advance(
        lambda _s: 201.0,
        now=_NOW + timedelta(seconds=1),
        retest_latch_enabled=True,
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=200.5, mark=201.0),
    )
    assert store.active_records()[0].state is ScenarioState.TRIGGERED


def test_retest_latch_ignores_day_breakout(tmp_path: Path):
    """단타(DAY) 돌파 = 게이트 아웃 — EOD flatten 으로 익일 리테스트 부재."""
    ledger, store = _ledger(tmp_path, _breakout_swing(style="DAY"))
    ledger.advance(
        lambda _s: 300.0,
        now=_NOW,
        retest_latch_enabled=True,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=90.0, mark=300.0),
    )
    assert store.active_records()[0].state is ScenarioState.WATCH


def test_retest_latch_independent_of_band_advance_off(tmp_path: Path):
    """band_advance OFF 이어도 retest flag ON 이면 래치 동작(early-return 전 배선)."""
    ledger, store = _ledger(tmp_path, _breakout_swing())
    ledger.advance(
        lambda _s: 202.0,
        now=_NOW,
        band_advance_enabled=False,
        retest_latch_enabled=True,
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
