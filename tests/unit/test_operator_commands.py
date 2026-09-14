"""Keyless typed operator command producer (trade.application.operator_commands).

curses Desk 은퇴(2026-08-01) 후 이 producer 의 소비자는 웹 데스크(dashboard.app)와 러너 intake 다.
"""
from __future__ import annotations

import json

import pytest

from stockbot.shared.contracts.watchlist import (
    LLM_WATCHLIST_ACTOR,
    WatchlistRegistrationProvenance,
)
from stockbot.shared.paths import watchlist_requests_dir
from stockbot.surface.operator_commands import (
    BASELINE_WATCHLIST_ACTOR,
    BASELINE_WATCHLIST_REQUEST_PREFIX,
    PROPOSAL_ONLY_DETAIL,
    submit_watchlist_command,
)
from stockbot.surface.surface_command_receipts import (
    CommandAction,
    CommandReceiptError,
    CommandReceiptStatus,
    SurfaceCommandReceiptStore,
)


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
    import stockbot.surface.operator_commands as commands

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
