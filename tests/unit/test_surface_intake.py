"""Tests for the watchlist request intake (trade.infra.surface_intake, S6-B2).

The runner drains keyless-surface watch add/remove markers into the WatchlistCurationStore as
source="manual". Fail-soft: invalid markers are dropped (store unchanged); a corrupt/unloadable
store returns 0 WITHOUT raising and WITHOUT draining (retry after repair); a save failure returns 0
WITHOUT raising and RE-QUEUES the already-drained valid requests so the next tick retries them
(markers are drained before save, so requeue — not marker preservation — is the loss guard).
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

import trade.strategy.watchlist as wl
from trade.application.operator_commands import (
    BASELINE_WATCHLIST_ACTOR,
    BASELINE_WATCHLIST_REQUEST_PREFIX,
    PROPOSAL_ONLY_DETAIL,
    submit_llm_watchlist_proposals,
    submit_watchlist_command,
)
from trade.infra.surface_command_receipts import (
    CommandAction,
    CommandReceiptStatus,
    SurfaceCommandReceiptStore,
)
from trade.infra.surface_intake import (
    _queue_revision,
    consume_scenario_evaluation_requests,
    consume_watchlist_requests,
)
from trade.infra.surface_requests import write_request
from trade.shared.contracts.watchlist import WatchlistRegistrationProvenance
from trade.shared.paths import watchlist_path, watchlist_requests_dir
from trade.strategy.watchlist import WatchlistCurationStore


def _load(state: Path) -> dict:
    return WatchlistCurationStore(watchlist_path(state)).load()


def test_intake_add_marker_registers_manual(tmp_path: Path) -> None:
    state = tmp_path / "state"
    write_request(
        watchlist_requests_dir(state), {"action": "add", "symbol": "005930", "reason": "지지선"}
    )
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 1
    rec = _load(state)["005930"]
    assert rec.active is True
    assert rec.registration_source == "manual"
    assert rec.registered_at == "2026-06-15"   # on_date reflected
    assert "지지선" in rec.registration_reason


def test_intake_applies_exact_llm_watch_receipt_as_auto_registration(tmp_path: Path) -> None:
    state = tmp_path / "state"
    submit_llm_watchlist_proposals(
        state,
        manifest={
            "active": True,
            "manifest_id": "shadow-manifest-1",
            "source_model": "qwen-test",
            "scenarios": [{
                "priority": 1, "symbol": "005930", "candidate_id": "cand-1",
                "scan_run_id": "scan-1", "bar_revision": "bars-1",
                "scenario_id": "sc-1", "scenario_revision": "sc.rev1", "conviction": 4,
            }],
        },
        created_at="2026-08-09T01:00:00+00:00",
    )

    assert consume_watchlist_requests(state, on_date="2026-08-09") == 1
    record = _load(state)["005930"]
    assert record.registration_source == "auto"
    assert record.action_state == "setup_wait"
    assert record.registration_provenance.source_context == "AUTO"
    assert record.registration_provenance.scenario_id == "sc-1"


def test_deterministic_fallback_manifest_never_grows_the_watchlist(tmp_path: Path) -> None:
    """S5-⑥ #10: fallback 날에는 등록 요청 자체가 없으므로 관심종목이 자동으로 늘지 않는다."""
    state = tmp_path / "state"
    submit_llm_watchlist_proposals(
        state,
        manifest={
            "active": True,
            "manifest_id": "shadow-manifest-fallback",
            "source_model": None,
            "selection_source": "DETERMINISTIC_FALLBACK",
            "llm_status": "WAIT",
            "scenarios": [{
                "priority": 1, "symbol": "005930", "candidate_id": "cand-1",
                "scan_run_id": "scan-1", "bar_revision": "bars-1",
                "scenario_id": "sc-1", "scenario_revision": "sc.rev1", "conviction": None,
            }],
        },
        created_at="2026-08-09T01:00:00+00:00",
    )

    assert list(watchlist_requests_dir(state).glob("*.json")) == []
    assert consume_watchlist_requests(state, on_date="2026-08-09") == 0
    assert "005930" not in _load(state)


def test_intake_refuses_a_proposal_only_marker_that_reaches_it(tmp_path: Path) -> None:
    """방어선 이중화: 제안 전용 어휘의 마커가 어떤 경로로든 도달해도 멤버십은 만들지 않는다."""
    state = tmp_path / "state"
    receipt = submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor=BASELINE_WATCHLIST_ACTOR,
        reason="DETERMINISTIC_FALLBACK WATCH proposal | manifest=m1",
        request_id=f"{BASELINE_WATCHLIST_REQUEST_PREFIX}deadbeef",
        created_at="2026-08-09T01:00:00+00:00",
    )
    assert len(list(watchlist_requests_dir(state).glob("*.json"))) == 1

    assert consume_watchlist_requests(state, on_date="2026-08-09") == 0

    assert "005930" not in _load(state)
    assert list(watchlist_requests_dir(state).glob("*.json")) == []
    closed = SurfaceCommandReceiptStore(state).load(receipt.request_id)
    assert closed is not None
    assert closed.status is CommandReceiptStatus.REJECTED
    assert closed.detail == PROPOSAL_ONLY_DETAIL


def test_intake_add_marker_stamps_classification_in_one_save(tmp_path: Path) -> None:
    """SC-5: 등록 요청이 실은 분류가 **같은 마커·같은 save** 로 찍힌다.

    마커를 add/classify 둘로 쪼개면 같은 마이크로초에 쓰인 두 파일의 정렬이 uuid 로 뒤집힐 때
    classify 가 먼저 적용돼 "활성 멤버 아님"으로 조용히 버려진다 — 그래서 한 마커로 묶는다.
    """
    state = tmp_path / "state"
    write_request(watchlist_requests_dir(state), {
        "action": "add", "symbol": "005930", "reason": "core 스크린 상위",
        "classification": "core_admission_candidate",
        "action_state": "monitor",
    })

    assert consume_watchlist_requests(state, on_date="2026-08-04") == 1

    rec = _load(state)["005930"]
    assert rec.active is True and rec.registration_source == "manual"
    assert rec.classification == "core_admission_candidate"
    assert rec.action_state == "monitor"


def test_intake_add_does_not_overwrite_an_existing_classification(tmp_path: Path) -> None:
    """재등록(하트 재클릭)이 운영자가 손으로 바꾼 분류를 되돌리지 않는다(backfill 규율).

    capture_price/scan_strategy 의 "첫 등록 provenance 보존" 규율과 같은 축이다.
    """
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})
    consume_watchlist_requests(state, on_date="2026-08-03")
    write_request(reqdir, {
        "action": "SET_WATCHLIST_CLASSIFICATION", "symbol": "005930",
        "classification": "theme_tracking",
    })
    consume_watchlist_requests(state, on_date="2026-08-03")
    assert _load(state)["005930"].classification == "theme_tracking"

    write_request(reqdir, {
        "action": "add", "symbol": "005930", "reason": "core 스크린 상위",
        "classification": "core_admission_candidate",
    })
    consume_watchlist_requests(state, on_date="2026-08-04")

    assert _load(state)["005930"].classification == "theme_tracking"


def test_intake_classification_marker_sets_and_clears(tmp_path: Path) -> None:
    """SC-5 데스크 셀렉트 경로: 분류 지정 → 해제(빈 값)가 원장에 그대로 반영된다."""
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})
    consume_watchlist_requests(state, on_date="2026-08-04")

    write_request(reqdir, {
        "action": "SET_WATCHLIST_CLASSIFICATION", "symbol": "005930",
        "classification": "theme_tracking",
    })
    assert consume_watchlist_requests(state, on_date="2026-08-04") == 1
    assert _load(state)["005930"].classification == "theme_tracking"

    write_request(reqdir, {
        "action": "SET_WATCHLIST_CLASSIFICATION", "symbol": "005930", "classification": None,
    })
    assert consume_watchlist_requests(state, on_date="2026-08-04") == 1
    assert _load(state)["005930"].classification is None


def test_intake_action_marker_changes_action_without_overwriting_core_thesis(tmp_path: Path) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {
        "action": "add", "symbol": "005930", "classification": "core_admission_candidate",
        "action_state": "monitor",
    })
    consume_watchlist_requests(state, on_date="2026-08-04")

    write_request(reqdir, {
        "action": "SET_WATCHLIST_ACTION_STATE", "symbol": "005930",
        "action_state": "reentry_wait",
    })
    assert consume_watchlist_requests(state, on_date="2026-08-04") == 1

    record = _load(state)["005930"]
    assert record.classification == "core_admission_candidate"
    assert record.action_state == "reentry_wait"


def test_intake_classification_for_unwatched_symbol_is_dropped(tmp_path: Path) -> None:
    """활성 멤버가 아닌 종목의 분류 요청은 스토어를 건드리지 않고 drop(마커도 남기지 않는다)."""
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {
        "action": "SET_WATCHLIST_CLASSIFICATION", "symbol": "005930",
        "classification": "theme_tracking",
    })

    assert consume_watchlist_requests(state, on_date="2026-08-04") == 0
    assert not watchlist_path(state).exists()
    assert not list(reqdir.glob("*.json"))


def test_intake_remove_marker_deactivates(tmp_path: Path) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})
    consume_watchlist_requests(state, on_date="2026-06-15")
    write_request(reqdir, {"action": "remove", "symbol": "005930", "reason": "이탈"})
    n = consume_watchlist_requests(state, on_date="2026-06-16")
    assert n == 1
    rec = _load(state)["005930"]
    assert rec.active is False
    assert rec.removed_at == "2026-06-16"
    assert rec.removal_reason == "이탈"


def test_intake_invalid_marker_drops_without_store_change(tmp_path: Path) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "frobnicate", "symbol": "005930"})  # unknown action
    write_request(reqdir, {"action": "add", "symbol": "   "})            # blank symbol
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 0                              # both raise ValueError in handler → not counted
    assert not watchlist_path(state).exists()  # nothing applied → store never written
    assert not list(reqdir.glob("*.json"))     # both markers dropped (poison-loop prevention)


def test_intake_corrupt_store_returns_zero_and_keeps_markers(tmp_path: Path) -> None:
    state = tmp_path / "state"
    state.mkdir()
    watchlist_path(state).write_text("{ not valid json", encoding="utf-8")
    m = write_request(watchlist_requests_dir(state), {"action": "add", "symbol": "005930"})
    n = consume_watchlist_requests(state, on_date="2026-06-15")
    assert n == 0        # unloadable store → do NOT drain (retry after repair)
    assert m.exists()    # marker preserved


def test_intake_serializes_under_curation_write_lock(tmp_path: Path) -> None:
    # lost-update guard: the scan thread (auto-curation after each scan) and the intake thread both
    # read-modify-write the same watchlist.json — intake must run its whole cycle under
    # CURATION_WRITE_LOCK so neither writer silently overwrites the other.
    import threading

    state = tmp_path / "state"
    write_request(watchlist_requests_dir(state), {"action": "add", "symbol": "005930"})
    done = threading.Event()

    def run() -> None:
        consume_watchlist_requests(state, on_date="2026-06-15")
        done.set()

    with wl.CURATION_WRITE_LOCK:
        t = threading.Thread(target=run, daemon=True)
        t.start()
        assert not done.wait(0.3)  # blocked while the "scan thread" holds the lock
    assert done.wait(2.0)          # proceeds once released
    assert _load(state)["005930"].active is True


def test_intake_save_failure_requeues_drained_requests(tmp_path: Path, monkeypatch) -> None:
    state = tmp_path / "state"
    reqdir = watchlist_requests_dir(state)
    write_request(reqdir, {"action": "add", "symbol": "005930", "reason": "r"})

    def boom(_self, _records) -> None:
        raise OSError("disk full")

    monkeypatch.setattr(wl.WatchlistCurationStore, "save", boom)
    n = consume_watchlist_requests(state, on_date="2026-06-15")   # must not raise
    assert n == 0
    # the drained request is re-queued (fresh marker name, same payload) — the operator-acked
    # request survives a save failure and the next tick retries it.
    requeued = list(reqdir.glob("*.json"))
    assert len(requeued) == 1

    monkeypatch.undo()  # save repaired → the requeued marker applies on the next tick
    n2 = consume_watchlist_requests(state, on_date="2026-06-16")
    assert n2 == 1
    rec = _load(state)["005930"]
    assert rec.active is True
    assert rec.registration_source == "manual"


def test_typed_request_applies_effect_then_terminal_receipt(tmp_path: Path) -> None:
    state = tmp_path / "state"
    submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        reason="분석 통과",
        request_id="req-typed",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert consume_watchlist_requests(state, on_date="2026-07-30") == 1

    assert _load(state)["005930"].active is True
    receipt = SurfaceCommandReceiptStore(state).load("req-typed")
    assert receipt is not None
    assert receipt.status is CommandReceiptStatus.APPLIED
    assert not list(watchlist_requests_dir(state).glob("*.json"))


def test_typed_add_persists_exact_registration_provenance_to_watchlist(tmp_path: Path) -> None:
    state = tmp_path / "state"
    provenance = WatchlistRegistrationProvenance(
        source_context="COMPANY_ANALYSIS",
        symbol="005930",
        market="KR",
        workspace_id="workspace-1",
        analysis_id="analysis-1",
        analysis_revision="analysis.rev1",
        evidence_set_id="evidence-1",
    )
    submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        registration_provenance=provenance,
        request_id="req-provenance",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert consume_watchlist_requests(state, on_date="2026-07-30") == 1
    assert _load(state)["005930"].registration_provenance == provenance


def test_terminal_request_id_does_not_apply_effect_twice(tmp_path: Path) -> None:
    state = tmp_path / "state"
    receipt = submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        request_id="req-once",
        created_at="2026-07-30T01:00:00+00:00",
    )
    consume_watchlist_requests(state, on_date="2026-07-30")
    write_request(watchlist_requests_dir(state), receipt.to_dict())

    assert consume_watchlist_requests(state, on_date="2026-07-31") == 0
    assert _load(state)["005930"].last_seen == "2026-07-30"


def test_typed_invalid_update_is_rejected_without_membership_effect(tmp_path: Path) -> None:
    state = tmp_path / "state"
    submit_watchlist_command(
        state,
        action=CommandAction.UPDATE_WATCHLIST_NOTE,
        symbol="005930",
        actor="desk",
        note="없는 종목 메모",
        request_id="req-reject",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert consume_watchlist_requests(state, on_date="2026-07-30") == 0
    receipt = SurfaceCommandReceiptStore(state).load("req-reject")
    assert receipt is not None and receipt.status is CommandReceiptStatus.REJECTED
    assert _load(state) == {}


def test_terminal_receipt_write_failure_keeps_marker_for_idempotent_retry(
    tmp_path: Path, monkeypatch
) -> None:
    import trade.infra.surface_command_receipts as receipt_module

    state = tmp_path / "state"
    submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        request_id="req-retry",
        created_at="2026-07-30T01:00:00+00:00",
    )
    original_write = receipt_module.write_json

    def fail_terminal(path, payload):
        if payload.get("status") == "APPLIED":
            raise OSError("receipt disk full")
        return original_write(path, payload)

    monkeypatch.setattr(receipt_module, "write_json", fail_terminal)
    assert consume_watchlist_requests(state, on_date="2026-07-30") == 0
    assert _load(state)["005930"].active is True
    assert SurfaceCommandReceiptStore(state).load("req-retry").status is CommandReceiptStatus.PENDING
    assert len(list(watchlist_requests_dir(state).glob("*.json"))) == 1

    monkeypatch.undo()
    assert consume_watchlist_requests(state, on_date="2026-07-31") == 1
    assert _load(state)["005930"].last_seen == "2026-07-30"
    assert SurfaceCommandReceiptStore(state).load("req-retry").status is CommandReceiptStatus.APPLIED


def test_remove_watchlist_only_does_not_mutate_scenario_or_position_artifacts(tmp_path: Path) -> None:
    state = tmp_path / "state"
    state.mkdir(parents=True)
    WatchlistCurationStore(watchlist_path(state)).save({
        "005930": wl.add_registration(
            {}, "005930", "manual", "review", on_date="2026-07-29"
        )["005930"]
    })
    scenario_path = state / "scenario_queue.json"
    position_path = state / "runtime_state.json"
    scenario_path.write_bytes(b'{"scenario":"must-stay-byte-identical"}')
    position_path.write_bytes(b'{"position":"must-stay-byte-identical"}')
    before = (scenario_path.read_bytes(), position_path.read_bytes())
    submit_watchlist_command(
        state,
        action=CommandAction.REMOVE_WATCHLIST,
        symbol="005930",
        actor="desk",
        request_id="req-remove-only",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert consume_watchlist_requests(state, on_date="2026-07-30") == 1

    assert _load(state)["005930"].active is False
    assert (scenario_path.read_bytes(), position_path.read_bytes()) == before


# ── S10-c: 큐 파일 경합은 손상이 아니다(사유 분리 · fail-soft 유지) ─────────────
# 9/4 실가동: [Errno 13] Permission denied 가 "scenario_queue file corrupt" 로 로그돼
# 운영자가 손상된 원장을 찾게 만들었다. 실제로는 다른 writer 와의 일시 경합이었다.

def _always_denied_open(monkeypatch, target: Path) -> None:
    from trade.shared.utils import atomic_json

    real_open = atomic_json.Path.open

    def denied(self, *args, **kwargs):
        if self == target:
            raise PermissionError(13, "Permission denied")
        return real_open(self, *args, **kwargs)

    monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
    monkeypatch.setattr(atomic_json.Path, "open", denied)
    monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)


def test_contended_queue_is_reported_as_contention_not_corruption(
    tmp_path: Path, monkeypatch, caplog,
) -> None:
    state = tmp_path / "state"
    state.mkdir(parents=True)
    queue_path = state / "scenario_queue.json"
    queue_path.write_text('{"version": 1, "records": [], "cooldowns": {}}', encoding="utf-8")
    _always_denied_open(monkeypatch, queue_path)

    with caplog.at_level("WARNING"):
        changed = consume_scenario_evaluation_requests(
            state, now=datetime(2026, 9, 4, 3, 34, tzinfo=UTC)
        )

    assert changed == 0                       # fail-soft 는 그대로(다음 패스가 재시도)
    messages = [r.msg for r in caplog.records]
    assert "scenario_evaluation_queue_contended" in messages
    assert "scenario_evaluation_queue_unreadable" not in messages
    contended = next(r for r in caplog.records if r.msg == "scenario_evaluation_queue_contended")
    assert contended.reason == "TRANSIENT_ACCESS_DENIED"


def test_queue_revision_labels_contention_distinctly_from_absence(
    tmp_path: Path, monkeypatch,
) -> None:
    queue_path = tmp_path / "scenario_queue.json"
    assert _queue_revision(queue_path) == "scenario_queue:MISSING"

    queue_path.write_text("{}", encoding="utf-8")
    from trade.shared.utils import atomic_json

    monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
    monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)
    monkeypatch.setattr(
        atomic_json.Path, "read_bytes",
        lambda self: (_ for _ in ()).throw(PermissionError(13, "Permission denied")),
    )
    # 존재하는 파일의 경합을 "MISSING" 으로 적으면 전이 근거(evidence_revision)가 거짓이 된다.
    assert _queue_revision(queue_path) == "scenario_queue:TRANSIENT_ACCESS_DENIED"
