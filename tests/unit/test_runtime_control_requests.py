from __future__ import annotations

import pytest

from stockbot.app.runtime.control_requests import (
    ControlAction,
    ControlReceipt,
    ControlRequest,
    ReceiptStatus,
    RuntimeControlStore,
    consume_runtime_control_requests,
    entry_cohort_allows,
)
from stockbot.app.runtime.runtime_manifest import (
    DESIRED_MANAGE_ONLY,
    RuntimeIdentity,
    read_runtime_manifest,
    write_runtime_running,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

_IDENTITY = RuntimeIdentity("code", "config", "schema", "deps", "roster")


def _manifest(root):
    return write_runtime_running(
        root, mode="shadow", boot_id="boot-a", pid=123,
        process_started_at_utc="2026-07-30T05:00:00+00:00",
        expected_loops=("observe",), expected_threads=("scan",), identity=_IDENTITY,
        now_utc="2026-07-30T05:00:00+00:00",
    )


def test_arm_request_requires_exact_cohort_identity_and_expiry():
    with pytest.raises(ValueError, match="scan_run_id"):
        ControlRequest.new(
            action=ControlAction.ARM_ENTRY_COHORT,
            requested_by="desk",
            reason="검토 완료",
            payload={"scenario_ids": ["s1"], "scenario_revisions": {"s1": "rev1"},
                     "evidence_revision": "ev1",
                     "expires_at": "2026-07-30T07:00:00+00:00"},
        )

    request = ControlRequest.new(
        action=ControlAction.ARM_ENTRY_COHORT,
        requested_by="desk",
        reason="검토 완료",
        payload={
            "scan_run_id": "scan-1", "scenario_ids": ["s2", "s1"],
            "scenario_revisions": {"s1": "rev1", "s2": "rev2"},
            "evidence_revision": "ev1", "expires_at": "2026-07-30T07:00:00+00:00",
        },
        request_id="req-1",
        requested_at_utc="2026-07-30T06:00:00+00:00",
    )

    assert request.payload["scenario_ids"] == ["s1", "s2"]
    assert request.payload["scenario_revisions"] == {"s1": "rev1", "s2": "rev2"}
    assert request.to_dict()["action"] == "ARM_ENTRY_COHORT"


def test_store_is_idempotent_and_terminal_receipt_cannot_be_overwritten(tmp_path):
    store = RuntimeControlStore(tmp_path)
    request = ControlRequest.new(
        action=ControlAction.DISARM_ENTRY, requested_by="desk", reason="장세 악화",
        request_id="req-1", requested_at_utc="2026-07-30T06:00:00+00:00",
    )
    assert store.submit(request) == request
    assert store.submit(request) == request

    receipt = ControlReceipt(
        request_id="req-1", action=ControlAction.DISARM_ENTRY,
        status=ReceiptStatus.COMPLETED, decided_at_utc="2026-07-30T06:00:01+00:00",
        detail="entry disarmed", observed_boot_id="boot-a",
    )
    assert store.record_receipt(receipt) == receipt
    assert store.record_receipt(receipt) == receipt
    with pytest.raises(ValueError, match="terminal receipt conflict"):
        store.record_receipt(ControlReceipt(
            request_id="req-1", action=ControlAction.DISARM_ENTRY,
            status=ReceiptStatus.REJECTED, decided_at_utc="2026-07-30T06:00:02+00:00",
            detail="conflict", observed_boot_id="boot-a",
        ))


def test_receipt_status_rejects_non_terminal_persistence():
    with pytest.raises(ValueError, match="terminal"):
        ControlReceipt(
            request_id="req-1", action=ControlAction.STATUS,
            status=ReceiptStatus.PENDING, decided_at_utc="2026-07-30T06:00:00+00:00",
            detail="not done",
        )


def test_stop_with_open_exposure_degrades_to_manage_only_and_disarms_entry(tmp_path):
    _manifest(tmp_path)
    store = RuntimeControlStore(tmp_path)
    store.submit(ControlRequest.new(
        action=ControlAction.STOP_ENGINE, requested_by="desk", reason="운영 중지",
        expected_boot_id="boot-a", request_id="stop-1",
        requested_at_utc="2026-07-30T06:00:00+00:00",
    ))

    assert consume_runtime_control_requests(
        tmp_path, now_utc="2026-07-30T06:00:01+00:00",
        open_position_count=1, working_order_count=0,
    ) == 1

    receipt = store.receipt("stop-1")
    assert receipt is not None and receipt.status is ReceiptStatus.COMPLETED
    assert receipt.result["disposition"] == "MANAGE_ONLY"
    assert read_runtime_manifest(tmp_path).desired_state == DESIRED_MANAGE_ONLY
    assert read_json_or_none(tmp_path / "entry_pause.json")["active"] is True


def test_arm_cohort_rejects_revision_mismatch_without_expanding_scope(tmp_path):
    _manifest(tmp_path)
    store = RuntimeControlStore(tmp_path)
    store.submit(ControlRequest.new(
        action=ControlAction.ARM_ENTRY_COHORT, requested_by="desk", reason="선별 승인",
        request_id="arm-1", requested_at_utc="2026-07-30T06:00:00+00:00",
        payload={"scan_run_id": "scan-1", "scenario_ids": ["s1"],
                 "scenario_revisions": {"s1": "rev1"},
                 "evidence_revision": "ev-old",
                 "expires_at": "2026-07-30T07:00:00+00:00"},
    ))

    consume_runtime_control_requests(
        tmp_path, now_utc="2026-07-30T06:00:01+00:00",
        validate_arm=lambda _request: (False, "evidence revision mismatch"),
    )

    assert store.receipt("arm-1").status is ReceiptStatus.REJECTED
    assert read_json_or_none(tmp_path / "entry_arm_cohort.json") is None


def test_stop_refuses_when_current_exposure_cannot_be_proven(tmp_path):
    _manifest(tmp_path)
    store = RuntimeControlStore(tmp_path)
    store.submit(ControlRequest.new(
        action=ControlAction.STOP_ENGINE, requested_by="desk", reason="운영 중지",
        request_id="stop-unknown", requested_at_utc="2026-07-30T06:00:00+00:00",
    ))

    consume_runtime_control_requests(tmp_path, now_utc="2026-07-30T06:00:01+00:00")

    receipt = store.receipt("stop-unknown")
    assert receipt.status is ReceiptStatus.REJECTED
    assert "not proven" in receipt.detail


def test_flat_stop_requires_and_records_controlled_termination(tmp_path):
    manifest = _manifest(tmp_path)
    store = RuntimeControlStore(tmp_path)
    store.submit(ControlRequest.new(
        action=ControlAction.STOP_ENGINE, requested_by="desk", reason="운영 중지",
        request_id="stop-flat", requested_at_utc="2026-07-30T06:00:00+00:00",
    ))
    calls = []

    consume_runtime_control_requests(
        tmp_path, now_utc="2026-07-30T06:00:01+00:00",
        open_position_count=0, working_order_count=0,
        stop_runtime=lambda observed: (calls.append(observed.boot_id) or True, "pid stopped"),
    )

    assert calls == [manifest.boot_id]
    assert store.receipt("stop-flat").status is ReceiptStatus.COMPLETED
    assert store.receipt("stop-flat").detail == "pid stopped"


def test_entry_cohort_gate_requires_exact_scenario_match_revision_and_freshness(tmp_path):
    write_json(tmp_path / "entry_arm_cohort.json", {
        "schema": "entry_arm_cohort.v1", "active": True, "request_id": "arm-1",
        "scan_run_id": "scan-1", "scenario_ids": ["scenario-1"],
        "scenario_revisions": {"scenario-1": "scenario.rev1"},
        "evidence_revision": "match.rev1",
        "expires_at": "2026-07-30T07:00:00+00:00",
        "armed_at_utc": "2026-07-30T06:00:00+00:00",
    })

    assert entry_cohort_allows(
        tmp_path, scenario_id="scenario-1", scenario_revision="scenario.rev1",
        match_set_id="match.rev1", now_utc="2026-07-30T06:30:00+00:00",
    ) is True
    assert entry_cohort_allows(
        tmp_path, scenario_id="scenario-2", scenario_revision="scenario.rev1",
        match_set_id="match.rev1", now_utc="2026-07-30T06:30:00+00:00",
    ) is False
    assert entry_cohort_allows(
        tmp_path, scenario_id="scenario-1", scenario_revision="scenario.rev2",
        match_set_id="match.rev2", now_utc="2026-07-30T06:30:00+00:00",
    ) is False
    assert entry_cohort_allows(
        tmp_path, scenario_id="scenario-1", scenario_revision="scenario.rev1",
        match_set_id="match.rev1", now_utc="2026-07-30T07:00:00+00:00",
    ) is False


def test_valid_arm_writes_exact_active_cohort_and_disarm_revokes_it(tmp_path):
    _manifest(tmp_path)
    store = RuntimeControlStore(tmp_path)
    store.submit(ControlRequest.new(
        action=ControlAction.ARM_ENTRY_COHORT, requested_by="desk", reason="승인",
        request_id="arm-valid", requested_at_utc="2026-07-30T06:00:00+00:00",
        payload={"scan_run_id": "scan-1", "scenario_ids": ["s1"],
                 "scenario_revisions": {"s1": "rev1"},
                 "evidence_revision": "match-1",
                 "expires_at": "2026-07-30T07:00:00+00:00"},
    ))
    consume_runtime_control_requests(
        tmp_path, now_utc="2026-07-30T06:01:00+00:00",
        validate_arm=lambda _request: (True, "verified"), cohort_gate_wired=True,
    )
    armed = read_json_or_none(tmp_path / "entry_arm_cohort.json")
    assert armed["active"] is True and armed["scenario_ids"] == ["s1"]
    assert read_json_or_none(tmp_path / "entry_pause.json")["active"] is False

    store.submit(ControlRequest.new(
        action=ControlAction.DISARM_ENTRY, requested_by="desk", reason="해제",
        request_id="disarm-after-arm", requested_at_utc="2026-07-30T06:02:00+00:00",
    ))
    consume_runtime_control_requests(
        tmp_path, now_utc="2026-07-30T06:02:01+00:00",
    )
    assert read_json_or_none(tmp_path / "entry_arm_cohort.json")["active"] is False
    assert read_json_or_none(tmp_path / "entry_pause.json")["active"] is True
