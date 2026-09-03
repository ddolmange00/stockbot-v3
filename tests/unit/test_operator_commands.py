"""Keyless typed operator command producer (trade.application.operator_commands).

curses Desk 은퇴(2026-08-01) 후 이 producer 의 소비자는 웹 데스크(dashboard.app)와 러너 intake 다.
"""
from __future__ import annotations

import json

import pytest
from trade.application.operator_commands import (
    BASELINE_WATCHLIST_ACTOR,
    BASELINE_WATCHLIST_REQUEST_PREFIX,
    PROPOSAL_ONLY_DETAIL,
    submit_llm_watchlist_proposals,
    submit_watchlist_command,
)
from trade.infra.surface_command_receipts import (
    CommandAction,
    CommandReceiptError,
    CommandReceiptStatus,
    SurfaceCommandReceiptStore,
)
from trade.shared.contracts.watchlist import (
    LLM_WATCHLIST_ACTOR,
    WatchlistRegistrationProvenance,
)
from trade.shared.paths import watchlist_requests_dir


def test_desk_command_persists_pending_before_writing_marker(tmp_path) -> None:
    state = tmp_path / "state"

    receipt = submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        reason="대표 검토",
        request_id="req-001",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert receipt.status is CommandReceiptStatus.PENDING
    loaded = SurfaceCommandReceiptStore(state).load("req-001")
    assert loaded == receipt
    markers = list(watchlist_requests_dir(state).glob("*.json"))
    assert len(markers) == 1
    assert json.loads(markers[0].read_text(encoding="utf-8"))["request_id"] == "req-001"


def test_llm_watch_manifest_creates_one_idempotent_typed_proposal_per_symbol(tmp_path) -> None:
    state = tmp_path / "state"
    manifest = {
        "active": True,
        "manifest_id": "shadow-manifest-1",
        "source_model": "qwen-test",
        "scenarios": [
            {
                "priority": 1, "symbol": "005930", "candidate_id": "cand-1",
                "scan_run_id": "scan-1", "bar_revision": "bars-1",
                "scenario_id": "sc-1", "scenario_revision": "sc.rev1", "conviction": 4,
            },
            {
                "priority": 2, "symbol": "005930", "candidate_id": "cand-1",
                "scan_run_id": "scan-1", "bar_revision": "bars-1",
                "scenario_id": "sc-2", "scenario_revision": "sc.rev2", "conviction": 3,
            },
            {
                "priority": 3, "symbol": "000660", "candidate_id": "cand-2",
                "scan_run_id": "scan-2", "bar_revision": "bars-2",
                "scenario_id": "sc-3", "scenario_revision": "sc.rev3", "conviction": 5,
            },
        ],
    }

    first = submit_llm_watchlist_proposals(
        state, manifest=manifest, created_at="2026-08-09T01:00:00+00:00",
    )
    second = submit_llm_watchlist_proposals(
        state, manifest=manifest, created_at="2026-08-09T01:00:00+00:00",
    )

    assert second == first and len(first) == 2
    assert {receipt.symbol for receipt in first} == {"005930", "000660"}
    assert all(receipt.actor == LLM_WATCHLIST_ACTOR for receipt in first)
    assert all(receipt.request_id.startswith("llm-watch-") for receipt in first)
    assert all(receipt.action_state == "setup_wait" for receipt in first)
    assert first[0].registration_provenance.source_context == "AUTO"
    assert first[0].registration_provenance.scenario_id == "sc-1"
    assert len(list(watchlist_requests_dir(state).glob("*.json"))) == 2


def test_deterministic_fallback_manifest_proposes_without_any_membership_write(tmp_path) -> None:
    """S5-⑥ #10: fallback 선택은 제안 receipt 만 남기고 등록 마커를 만들지 않는다.

    baseline arm 은 WAIT/RISK_OFF/LLM 실패일에도 active manifest 를 낸다. 그 픽을 예전처럼
    LLM actor 로 등록하면 (a) 규칙이 고른 종목이 LLM 이 고른 것으로 귀속되고 (b) 그런 날마다
    관심종목이 자동으로 불어난다 — 둘 다 정책이 아니었다.
    """
    state = tmp_path / "state"
    manifest = {
        "active": True,
        "manifest_id": "shadow-manifest-fallback",
        "source_model": None,
        "selection_source": "DETERMINISTIC_FALLBACK",
        "llm_status": "FAILED",
        "scenarios": [{
            "priority": 1, "symbol": "005930", "candidate_id": "cand-1",
            "scan_run_id": "scan-1", "bar_revision": "bars-1",
            "scenario_id": "sc-1", "scenario_revision": "sc.rev1", "conviction": None,
        }],
    }

    first = submit_llm_watchlist_proposals(
        state, manifest=manifest, created_at="2026-08-09T01:00:00+00:00",
    )
    second = submit_llm_watchlist_proposals(
        state, manifest=manifest, created_at="2026-08-09T01:00:00+00:00",
    )

    assert len(first) == 1 and second == first
    receipt = first[0]
    assert receipt.actor == BASELINE_WATCHLIST_ACTOR != LLM_WATCHLIST_ACTOR
    assert receipt.request_id.startswith(BASELINE_WATCHLIST_REQUEST_PREFIX)
    assert not receipt.request_id.startswith("llm-watch-")
    assert receipt.reason.startswith("DETERMINISTIC_FALLBACK WATCH proposal")
    assert "model=none" in receipt.reason  # 규칙 선택에는 모델이 없다(결손 "unknown" 과 구분)
    # 제안일 뿐 집행이 아니다: 종결 상태 + 사유 + 마커 0개(= 멤버십 write 경로 자체가 없음).
    assert receipt.status is CommandReceiptStatus.REJECTED
    assert receipt.detail == PROPOSAL_ONLY_DETAIL
    assert list(watchlist_requests_dir(state).glob("*.json")) == []
    assert SurfaceCommandReceiptStore(state).load(receipt.request_id) == receipt


def test_inactive_llm_manifest_never_creates_a_watchlist_proposal(tmp_path) -> None:
    assert submit_llm_watchlist_proposals(
        tmp_path / "state",
        manifest={"active": False, "manifest_id": "inactive", "scenarios": []},
        created_at="2026-08-09T01:00:00+00:00",
    ) == ()


def test_action_state_command_round_trips_in_receipt_and_marker(tmp_path) -> None:
    state = tmp_path / "state"
    receipt = submit_watchlist_command(
        state,
        action=CommandAction.SET_WATCHLIST_ACTION_STATE,
        symbol="005930",
        actor="desk",
        action_state="reentry_wait",
        request_id="req-action",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert SurfaceCommandReceiptStore(state).load("req-action") == receipt
    marker = json.loads(
        next(watchlist_requests_dir(state).glob("*.json")).read_text(encoding="utf-8")
    )
    assert marker["action"] == "SET_WATCHLIST_ACTION_STATE"
    assert marker["action_state"] == "reentry_wait"


def test_watchlist_command_keeps_exact_registration_provenance_in_receipt_and_marker(
    tmp_path,
) -> None:
    state = tmp_path / "state"
    provenance = WatchlistRegistrationProvenance(
        source_context="DISCOVER",
        symbol="005930",
        market="KR",
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        bar_revision="bars_111111111111111111111111",
        workspace_id="workspace-1",
        analysis_id="analysis-1",
        analysis_revision="analysis.rev1",
        evidence_set_id="evidence-1",
    )

    receipt = submit_watchlist_command(
        state,
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        registration_provenance=provenance,
        request_id="req-provenance",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert receipt.registration_provenance == provenance
    marker = json.loads(next(watchlist_requests_dir(state).glob("*.json")).read_text(encoding="utf-8"))
    assert marker["registration_provenance"] == provenance.to_dict()


def test_watchlist_command_rejects_cross_symbol_or_non_add_provenance(tmp_path) -> None:
    provenance = WatchlistRegistrationProvenance(
        source_context="DISCOVER",
        symbol="000660",
        market="KR",
        candidate_id="scan-1:000660",
        scan_run_id="scan-1",
        bar_revision="bars_111111111111111111111111",
    )

    with pytest.raises(CommandReceiptError, match="symbol"):
        submit_watchlist_command(
            tmp_path / "state",
            action=CommandAction.ADD_WATCHLIST,
            symbol="005930",
            actor="desk",
            registration_provenance=provenance,
            created_at="2026-07-30T01:00:00+00:00",
        )
    with pytest.raises(CommandReceiptError, match="ADD_WATCHLIST"):
        submit_watchlist_command(
            tmp_path / "state",
            action=CommandAction.REMOVE_WATCHLIST,
            symbol="000660",
            actor="desk",
            registration_provenance=provenance,
            created_at="2026-07-30T01:00:00+00:00",
        )


def test_same_request_id_is_idempotent_but_conflicting_payload_is_rejected(tmp_path) -> None:
    state = tmp_path / "state"
    kwargs = {
        "action": CommandAction.ADD_WATCHLIST,
        "symbol": "005930",
        "actor": "desk",
        "reason": "검토",
        "request_id": "req-001",
        "created_at": "2026-07-30T01:00:00+00:00",
    }
    first = submit_watchlist_command(state, **kwargs)
    same = submit_watchlist_command(state, **kwargs)

    assert same == first
    assert len(list(watchlist_requests_dir(state).glob("*.json"))) == 1
    with pytest.raises(CommandReceiptError):
        submit_watchlist_command(
            state,
            **{**kwargs, "action": CommandAction.REMOVE_WATCHLIST},
        )


def test_marker_failure_becomes_dropped_terminal_receipt(tmp_path, monkeypatch) -> None:
    import trade.application.operator_commands as commands

    def fail_marker(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(commands, "write_request", fail_marker)

    receipt = submit_watchlist_command(
        tmp_path / "state",
        action=CommandAction.ADD_WATCHLIST,
        symbol="005930",
        actor="desk",
        request_id="req-drop",
        created_at="2026-07-30T01:00:00+00:00",
    )

    assert receipt.status is CommandReceiptStatus.DROPPED
    assert "disk full" in (receipt.detail or "")


def test_resubmitting_same_terminal_request_returns_receipt_without_new_marker(tmp_path) -> None:
    state = tmp_path / "state"
    kwargs = {
        "action": CommandAction.ADD_WATCHLIST,
        "symbol": "005930",
        "actor": "desk",
        "request_id": "req-terminal",
        "created_at": "2026-07-30T01:00:00+00:00",
    }
    submit_watchlist_command(state, **kwargs)
    store = SurfaceCommandReceiptStore(state)
    terminal = store.transition(
        "req-terminal",
        CommandReceiptStatus.APPLIED,
        completed_at="2026-07-30T01:01:00+00:00",
    )
    for marker in watchlist_requests_dir(state).glob("*.json"):
        marker.unlink()

    returned = submit_watchlist_command(state, **kwargs)

    assert returned == terminal
    assert not list(watchlist_requests_dir(state).glob("*.json"))
