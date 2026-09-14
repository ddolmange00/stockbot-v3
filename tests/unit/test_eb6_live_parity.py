"""EB-6: live/shadow order-path parity — band advance wiring + favorable fill sizing."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.app.runtime.observe_loop import ScenarioQueueReloader
from stockbot.entry.entry_band import apply_favorable_fill_to_sizing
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
from stockbot.shared.utils.env_loader import Settings

_NOW = datetime(2026, 7, 15, 4, 0, 0, tzinfo=UTC)


def _view() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(support=90.0), activation_required=(), risk_flags=(),
        engine_votes=(), scenario_entry=100.0, scenario_stop=90.0,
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
        "invalidation": ("support_break_intraday",),
        "style": "DAY",
    }
    base.update(over)
    return ScenarioRecord(**base)


def test_reloader_advance_band_parity_enter_and_force(tmp_path: Path):
    """observe/order 가 공유하는 reloader.advance + band_advance_enabled."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(), now=_NOW)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=store)

    def marks(price: float):
        return lambda _s: price

    # enter band
    ledger.advance(marks(97.0), now=_NOW, band_advance_enabled=True)
    recs = store.active_records()
    assert len(recs) == 1 and recs[0].state is ScenarioState.IN_BAND

    # edge FORCE → TRIGGERED
    ledger.advance(marks(100.0), now=_NOW + timedelta(seconds=1), band_advance_enabled=True)
    recs = store.active_records()
    assert len(recs) == 1 and recs[0].state is ScenarioState.TRIGGERED


def test_reloader_advance_band_off_is_byte_compat_ttl_only(tmp_path: Path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(_rec(), now=_NOW)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=store)
    ledger.advance(lambda _s: 97.0, now=_NOW, band_advance_enabled=False)
    # band SM off → still WATCH (only APPROACH if approach band)
    assert store.active_records()[0].state is ScenarioState.WATCH


def test_apply_favorable_fill_to_sizing_upsizes():
    # size_long at 100 would give qty for per_share=10; at 95 per_share=5 → ~2x
    qty, _cap = apply_favorable_fill_to_sizing(
        qty=100,
        entry_price=95.0,
        stop_loss=90.0,
        band_worst=100.0,
        account_equity=10_000_000.0,
        risk_per_trade_pct=0.5,  # budget 50_000 → floor(50000/5)=10000
        max_position_pct=20.0,
    )
    assert qty > 100
    assert qty * 5.0 <= 50_000.0 + 1e-6


def test_favorable_fill_upsize_stays_inside_the_participation_cap():
    """2026-09-06: 사이저가 clip 한 수량을 유리 체결 리스케일이 상한 위로 되돌리지 못한다(§3-J).

    ADV 1000만 x 1% = 10만원이 notional 상한 → 95원짜리 1052주. 같은 호출을 ADV 없이 하면 상향폭이
    훨씬 크므로(아래 대조) 상한이 실제로 구속력을 갖는지가 이 단정으로 확인된다.
    """
    capped_qty, cap = apply_favorable_fill_to_sizing(
        qty=100,
        entry_price=95.0,
        stop_loss=90.0,
        band_worst=100.0,
        account_equity=10_000_000.0,
        risk_per_trade_pct=0.5,
        max_position_pct=20.0,
        avg_daily_turnover_krw=10_000_000.0,  # 1% = 10만원
        max_participation_pct=1.0,
    )
    free_qty, _free_cap = apply_favorable_fill_to_sizing(
        qty=100,
        entry_price=95.0,
        stop_loss=90.0,
        band_worst=100.0,
        account_equity=10_000_000.0,
        risk_per_trade_pct=0.5,
        max_position_pct=20.0,
    )
    assert capped_qty * 95.0 <= 100_000.0 + 1e-6
    assert capped_qty < free_qty          # 상한이 실제로 물렸다
    assert cap == "participation"         # 왜 줄었는지가 사유로 남는다


def test_favorable_fill_without_adv_is_byte_identical():
    """ADV 부재(None/NaN)는 구 호출부와 같은 결과 — 참여율 상한을 지어내지 않는다."""
    base, base_cap = apply_favorable_fill_to_sizing(
        qty=100, entry_price=95.0, stop_loss=90.0, band_worst=100.0,
        account_equity=10_000_000.0, risk_per_trade_pct=0.5, max_position_pct=20.0,
    )
    for absent in (None, float("nan"), 0.0):
        same, same_cap = apply_favorable_fill_to_sizing(
            qty=100, entry_price=95.0, stop_loss=90.0, band_worst=100.0,
            account_equity=10_000_000.0, risk_per_trade_pct=0.5, max_position_pct=20.0,
            avg_daily_turnover_krw=absent,
        )
        assert (same, same_cap) == (base, base_cap)


def test_apply_favorable_fill_no_band_unchanged():
    qty, cap = apply_favorable_fill_to_sizing(
        qty=50,
        entry_price=95.0,
        stop_loss=90.0,
        band_worst=None,
        account_equity=10_000_000.0,
        risk_per_trade_pct=0.5,
    )
    assert qty == 50 and cap is None


def test_mark_triggered_from_in_band(tmp_path: Path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    enq = store.enqueue(_rec(), now=_NOW)
    assert enq is not None
    store.advance_band(lambda _s: 97.0, now=_NOW)
    assert store.active_records()[0].state is ScenarioState.IN_BAND
    # fire_entry path: mark_triggered from IN_BAND
    rec = store.mark_triggered(enq.scenario_id, at=_NOW.isoformat())
    assert rec.state is ScenarioState.TRIGGERED


def test_apply_favorable_never_keeps_oversize_1r():
    """Grok HIGH fix: 유리여도 입력 oversize qty 를 1R 로 축소."""
    qty, cap = apply_favorable_fill_to_sizing(
        qty=5000,
        entry_price=95.0,
        stop_loss=90.0,
        band_worst=100.0,
        account_equity=1_000_000.0,
        risk_per_trade_pct=0.5,  # budget 5000 → max qty 1000 at per_share 5
        max_position_pct=100.0,
    )
    assert qty == 1000
    assert qty * 5.0 <= 5000.0 + 1e-6
    assert cap is not None


def test_triggered_aborts_on_invalidation(tmp_path: Path):
    """Grok HIGH fix: FORCE→TRIGGERED 후 invalidation 으로 ABORT (immortal 차단)."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_rec(stop=80.0, entry1=100.0, entry1_best=95.0), now=_NOW)
    store.advance_band(lambda _s: 100.0, now=_NOW)  # touch → IN_BAND(방향성 교정 2-tick)
    store.advance_band(lambda _s: 100.0, now=_NOW + timedelta(milliseconds=1))  # edge 유지 → FORCE
    assert store.active_records()[0].state is ScenarioState.TRIGGERED
    trs = store.advance_band(
        lambda _s: 97.0,
        now=_NOW + timedelta(seconds=1),
        invalidation_fn=lambda _r: True,
    )
    assert len(trs) == 1
    assert trs[0].to_state is ScenarioState.ABORTED
    assert store.active_records() == []
