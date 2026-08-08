"""W7-2: 시나리오 무효화(ABORTED) → 워치리스트 자동 강등.

계약:
① 무효화/구조 붕괴 계열 reason → ``scenario_invalidated:<reason>`` (제거)
② TTL/orphan/handoff 등 수명 관리 reason → None (유지)
③ 미지/애매 reason → None (보수·유지)
④ 배선 통합: ABORTED 전이 발생 시 워치 스토어에서 심볼 제거 + removal_reason 기록
⑤ 워치 스토어 write 실패 시 advance 틱 예외 미전파(fail-soft)
⑥ on_date = KST 시장일(UTC 자정 직후 = KST 익일 스탬프 — 스캔 큐레이션 trading_date 관례 정합)
⑦ CURATION_WRITE_LOCK 경합 시 timeout skip(하드 블록 없음·락 미보유 release 없음)
⑧ core_admission_candidate는 개별 셋업 무효화와 회사 투자 가설을 분리해 존치
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace

import pytest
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
from trade.shared.contracts.watchlist import (
    WATCHLIST_ACTION_MONITOR,
    WATCHLIST_ACTION_SETUP_WAIT,
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
)
from trade.shared.utils.env_loader import Settings
from trade.strategy.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    add_registration,
    removal_reason_for_scenario_abort,
)

_NOW = datetime(2026, 7, 15, 4, 0, 0, tzinfo=UTC)
_BUF = 0.5
_TOL = 0.5
_SYM = "000660"


# ── ① 무효화/구조 붕괴 → 제거 ──────────────────────────────────────────────────
@pytest.mark.parametrize(
    "reason",
    [
        "invalidation",
        "price_stop",
        "c1c_retest",
        "c1c_retest_minute",
        "preentry_pattern_failed",
        "pattern_or_structure_failed",
        "price_below_scenario_stop",
    ],
)
def test_invalidation_reason_maps_to_removal(reason: str):
    assert removal_reason_for_scenario_abort(reason) == f"scenario_invalidated:{reason}"


def test_invalidation_reason_with_suffix_head_matches():
    # 미래 접미(``invalidation:vwap_loss``)도 head 토큰으로 흡수 → 제거.
    assert (
        removal_reason_for_scenario_abort("invalidation:vwap_loss")
        == "scenario_invalidated:invalidation:vwap_loss"
    )


# ── ② 수명 관리(TTL/orphan/handoff) → 유지 ──────────────────────────────────────
@pytest.mark.parametrize("reason", ["ttl_expired", "orphan_no_position", "handoff"])
def test_lifecycle_reason_keeps_watchlist(reason: str):
    assert removal_reason_for_scenario_abort(reason) is None


# ── ③ 미지/애매 → 유지(보수) ────────────────────────────────────────────────────
@pytest.mark.parametrize("reason", ["something_weird", "", None])
def test_ambiguous_reason_keeps_watchlist(reason):
    assert removal_reason_for_scenario_abort(reason) is None


# ── 통합 배선 픽스처 ─────────────────────────────────────────────────────────────
def _view(symbol: str = _SYM) -> CandidateItem:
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
        "symbol": _SYM,
        "playbook": "momentum_breakout",
        "archetype": Archetype.BREAKOUT,
        "entry1": 200.0,
        "stop": 180.0,
        "candidate_view": _view(),
        "target": 260.0,
        "zone_lo": 190.0,
        "zone_hi": 205.0,
        "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _seeded_watchlist(
    store: WatchlistCurationStore,
    *,
    source: str = "auto",
    classification: str | None = None,
    action_state: str | None = None,
) -> None:
    records = add_registration(
        {},
        _SYM,
        source,
        "screener:test",
        on_date=_NOW.date().isoformat(),
        classification=classification,
        action_state=action_state,
    )
    store.save(records)


def _arm_then_abort(ledger: ScenarioQueueReloader) -> None:
    # pass1: 종가 돌파 (close=202 > 200*1.005) → RETEST_ARMED
    ledger.advance(
        lambda _s: 202.0,
        now=_NOW,
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    # pass2: 종가확정 하방 무효화 (close=190 < 200*0.995) → ABORTED(reason=c1c_retest)
    ledger.advance(
        lambda _s: 190.0,
        now=_NOW + timedelta(seconds=1),
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=189.0, mark=190.0),
    )


# ── ④ 배선: ABORTED 전이 → 심볼 제거 + removal_reason 기록 ─────────────────────────
def test_abort_transition_demotes_watchlist(tmp_path: Path):
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(w_store)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    _arm_then_abort(ledger)

    # 큐: ABORTED terminal evict
    assert not q_store.active_records()
    # 워치: 강등(active False) + removal_reason 각인
    rec = w_store.load()[_SYM]
    assert rec.active is False
    assert rec.removal_reason == "scenario_invalidated:c1c_retest"
    assert rec.removed_at == (_NOW + timedelta(seconds=1)).date().isoformat()


def test_abort_removes_manual_registration_too(tmp_path: Path):
    # registration_source 무관 — 수동 등록도 시나리오 붕괴면 제거(block_risk 선례).
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(w_store, source="manual")
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    _arm_then_abort(ledger)

    rec = w_store.load()[_SYM]
    assert rec.active is False
    assert rec.registration_source == "manual"
    assert rec.removal_reason == "scenario_invalidated:c1c_retest"


def test_abort_keeps_core_thesis_while_invalidating_only_the_trade_setup(tmp_path: Path):
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(
        w_store,
        source="auto",
        classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
        action_state=WATCHLIST_ACTION_SETUP_WAIT,
    )
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    _arm_then_abort(ledger)

    record = w_store.load()[_SYM]
    assert record.active is True
    assert record.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION
    assert record.action_state == WATCHLIST_ACTION_MONITOR


def test_no_abort_leaves_watchlist_untouched(tmp_path: Path):
    # 정상 pass(무 abort) = 워치 파일 무접촉(강등 0).
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(w_store)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    # 돌파만 발생(RETEST_ARMED) — abort 아님
    ledger.advance(
        lambda _s: 202.0,
        now=_NOW,
        retest_buffer_pct=_BUF,
        retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    assert q_store.active_records()[0].state is ScenarioState.RETEST_ARMED
    assert w_store.load()[_SYM].active is True


# ── ⑤ 워치 스토어 write 실패 → 루프 예외 미전파(fail-soft) ─────────────────────────
class _RaisingSaveStore(WatchlistCurationStore):
    """save 가 항상 raise — 강등 write 실패가 advance 틱을 죽이지 않는지 검증."""

    def save(self, records) -> None:  # type: ignore[override]
        raise RuntimeError("simulated watchlist write failure")


def test_watchlist_write_failure_is_fail_soft(tmp_path: Path):
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = _RaisingSaveStore(tmp_path / "watchlist.json")
    # load 는 정상(심볼 active) → 강등 시도 → save 에서 raise → 삼켜야 함.
    base = add_registration(
        {}, _SYM, "auto", "screener:test", on_date=_NOW.date().isoformat(),
    )
    WatchlistCurationStore(tmp_path / "watchlist.json").save(base)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    # 예외가 전파되면 이 호출이 raise → 테스트 실패. fail-soft 면 정상 반환.
    _arm_then_abort(ledger)

    # 큐 전이는 정상 완료(ABORTED evict) — 워치 강등 실패와 무관.
    assert not q_store.active_records()
    # save 예외 후에도 락은 finally 로 해제됨 — 즉시 재획득 가능해야 함(미해제 = 여기서 hang/False).
    assert CURATION_WRITE_LOCK.acquire(timeout=0.1)
    CURATION_WRITE_LOCK.release()


# ── ⑥ on_date = KST 시장일 (UTC 자정 직후 → KST 익일) ─────────────────────────────
def test_removed_at_uses_kst_market_date(tmp_path: Path):
    # abort 시각 = 2026-07-15 23:30 UTC = 2026-07-16 08:30 KST → removed_at 은 KST 날짜(16일).
    arm_at = datetime(2026, 7, 15, 22, 0, 0, tzinfo=UTC)
    abort_at = datetime(2026, 7, 15, 23, 30, 0, tzinfo=UTC)
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=arm_at)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(w_store)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    ledger.advance(
        lambda _s: 202.0, now=arm_at,
        retest_buffer_pct=_BUF, retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=201.0, mark=202.0),
    )
    ledger.advance(
        lambda _s: 190.0, now=abort_at,
        retest_buffer_pct=_BUF, retest_tol_pct=_TOL,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=189.0, mark=190.0),
    )

    rec = w_store.load()[_SYM]
    assert rec.active is False
    assert rec.removed_at == "2026-07-16"  # KST(UTC 라면 2026-07-15 로 하루 어긋남)


# ── ⑦ 락 경합 → timeout skip (하드 블록 없음) ─────────────────────────────────────
def test_lock_contention_skips_demotion_without_blocking(tmp_path: Path, monkeypatch):
    monkeypatch.setattr(
        "trade.infra.runtime.observe_loop._WATCHLIST_DEMOTE_LOCK_TIMEOUT_S", 0.05
    )
    q_store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    q_store.enqueue(_breakout_swing(), data_quality="OK", now=_NOW)
    w_store = WatchlistCurationStore(tmp_path / "watchlist.json")
    _seeded_watchlist(w_store)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, source="test")
    ledger = ScenarioQueueReloader(settings, store=q_store, watchlist_store=w_store)

    # 다른 스레드(스캔 큐레이션 시뮬)가 락 보유 중 → 강등은 timeout skip(무한 대기 금지).
    assert CURATION_WRITE_LOCK.acquire(timeout=1.0)
    try:
        _arm_then_abort(ledger)  # 반환해야 함 — 하드 블록이면 여기서 hang
    finally:
        CURATION_WRITE_LOCK.release()

    # 큐 전이는 정상(ABORTED evict) · 워치는 skip 으로 미강등(경합 시 best-effort 소실 = 계약).
    assert not q_store.active_records()
    assert w_store.load()[_SYM].active is True
    # skip 경로는 락을 획득 못했으므로 release 를 호출하지 않아야 함 — 위 release() 후 락은 free.
    assert CURATION_WRITE_LOCK.acquire(timeout=0.1)
    CURATION_WRITE_LOCK.release()
