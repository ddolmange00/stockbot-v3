from __future__ import annotations

from copy import deepcopy
from types import SimpleNamespace

from trade.application.run_experiment import ExperimentStore, run_experiment
from trade.shared.contracts.experiment import ExperimentKind, ExperimentRequest, ExperimentStatus
from trade.shared.utils.atomic_json import write_json

NOW = "2026-07-30T06:00:00+00:00"


def _candidate(created_at: str = "2026-07-29T23:30:00+00:00") -> dict:
    return {
        "schema_version": "candidate.v1",
        "trading_date": "2026-07-30",
        "market": "KR",
        "scan_mode": "PREMARKET",
        "created_at_utc": created_at,
        "expires_at": "2026-07-30T06:30:00+00:00",
        "data_quality": {"status": "OK", "provider": "fixture", "stale_symbols": []},
        "candidates": [],
    }


def _request(path, *, pit_cutoff: str = NOW) -> ExperimentRequest:
    return ExperimentRequest.new(
        kind=ExperimentKind.MANAGE_REPLAY,
        pit_cutoff=pit_cutoff,
        strategy_manifest={"revision": "strategy.rev1"},
        scenario_manifest={"revision": "scenario.rev1"},
        manage_manifest={"revision": "manage.rev1", "params": {}},
        dataset_paths=[path],
        parameters={"forward_days": 20, "risk_budget_krw": 1_000_000.0},
        requested_at_utc=NOW,
    )


def test_experiment_identity_is_content_addressed_and_dataset_change_changes_it(tmp_path):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    first = _request(path)
    second = _request(path)

    assert first.experiment_id == second.experiment_id
    assert first.datasets[0].sha256

    changed = deepcopy(_candidate())
    changed["data_quality"]["provider"] = "fixture-v2"
    write_json(path, changed)
    assert _request(path).experiment_id != first.experiment_id


def test_future_dataset_fails_before_executor_and_writes_terminal_receipt(tmp_path):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate(created_at="2026-07-30T07:00:00+00:00"))
    request = _request(path)
    calls = []

    receipt = run_experiment(
        tmp_path, request, executor=lambda _request: calls.append(1) or {}, now_utc=NOW,
    )

    assert receipt.status is ExperimentStatus.FAILED
    assert "after PIT cutoff" in receipt.detail
    assert calls == []
    assert ExperimentStore(tmp_path).receipt(request.experiment_id) == receipt


def test_manage_replay_uses_injected_shared_decision_executor_and_records_coverage(tmp_path):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    request = _request(path)
    calls = []

    receipt = run_experiment(
        tmp_path,
        request,
        executor=lambda observed: calls.append(observed.experiment_id) or {
            "n_campaigns": 3, "n_skipped": 1, "mean_net_r": 0.25,
        },
        now_utc=NOW,
    )

    assert calls == [request.experiment_id]
    assert receipt.status is ExperimentStatus.COMPLETED
    assert receipt.coverage == {
        "dataset_count": 1, "dataset_bytes": request.datasets[0].size_bytes,
        "candidate_documents": 1, "candidate_rows": 0,
    }
    assert receipt.decision_contract["manage"] == "trade.manage.position_manager.PositionManager"
    assert receipt.decision_contract["replay"] == (
        "trade.learn.measurement.manage_resim_replay.load_and_replay"
    )
    progress = ExperimentStore(tmp_path).progress_record(request.experiment_id)
    assert progress["phase"] == "COMPLETED"
    assert progress["completed_steps"] == progress["total_steps"] == 2


def test_dataset_digest_race_is_rejected(tmp_path):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    request = _request(path)
    changed = _candidate()
    changed["data_quality"]["provider"] = "changed-after-request"
    write_json(path, changed)

    receipt = run_experiment(tmp_path, request, executor=lambda _request: {}, now_utc=NOW)

    assert receipt.status is ExperimentStatus.FAILED
    assert "dataset digest changed" in receipt.detail


def test_default_executor_delegates_to_existing_manage_replay_contract(tmp_path, monkeypatch):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    request = _request(path)
    calls = []

    def fake_load(paths, **kwargs):
        calls.append((paths, kwargs))
        return [], SimpleNamespace(to_dict=lambda: {"n_campaigns": 2, "mean_net_r": 0.1})

    monkeypatch.setattr(
        "trade.learn.measurement.manage_resim_replay.load_and_replay", fake_load,
    )
    receipt = run_experiment(tmp_path, request, now_utc=NOW)

    assert receipt.status is ExperimentStatus.COMPLETED
    assert calls[0][0] == [str(path.resolve())]
    assert calls[0][1]["now_iso"] == request.pit_cutoff
    assert calls[0][1]["forward_days"] == 20
    assert receipt.result["n_campaigns"] == 2


def test_mutated_nested_manifest_is_rejected_before_persistence(tmp_path):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    request = _request(path)
    request.manage_manifest["revision"] = "tampered"

    try:
        ExperimentStore(tmp_path).submit(request)
    except ValueError as exc:
        assert "immutable inputs changed" in str(exc)
    else:
        raise AssertionError("mutated frozen request must fail")
    assert not (tmp_path / "experiments" / "requests").exists()


def test_lab_cli_creates_manifest_pinned_request_for_separate_worker(tmp_path, monkeypatch):
    from scripts import run_stock_lab as cli

    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    captured = []
    fake_receipt = SimpleNamespace(
        status=ExperimentStatus.COMPLETED,
        to_dict=lambda: {"status": "COMPLETED"},
    )
    monkeypatch.setattr(
        cli, "run_experiment", lambda state, request: captured.append((state, request)) or fake_receipt,
    )

    result = cli.main([
        "--state-dir", str(tmp_path), "--candidate", str(path),
        "--pit-cutoff", NOW, "--strategy-revision", "strategy.rev1",
        "--scenario-revision", "scenario.rev1", "--manage-revision", "manage.rev1",
    ])

    assert result == 0
    assert captured[0][1].strategy_manifest["revision"] == "strategy.rev1"
    assert ExperimentStore(tmp_path).request(captured[0][1].experiment_id) is not None
