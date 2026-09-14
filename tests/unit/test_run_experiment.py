from __future__ import annotations

from copy import deepcopy
from types import SimpleNamespace
from typing import ClassVar

from stockbot.learning.run_experiment import ExperimentStore, run_experiment
from stockbot.shared.contracts.experiment import ExperimentKind, ExperimentRequest, ExperimentStatus
from stockbot.shared.utils.atomic_json import write_json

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


def _request(
    path, *, pit_cutoff: str = NOW, bars_archive: str | None = None
) -> ExperimentRequest:
    parameters: dict = {"forward_days": 20, "risk_budget_krw": 1_000_000.0}
    if bars_archive is not None:
        parameters["bars_archive"] = bars_archive
    return ExperimentRequest.new(
        kind=ExperimentKind.MANAGE_REPLAY,
        pit_cutoff=pit_cutoff,
        strategy_manifest={"revision": "strategy.rev1"},
        scenario_manifest={"revision": "scenario.rev1"},
        manage_manifest={"revision": "manage.rev1", "params": {}},
        dataset_paths=[path],
        parameters=parameters,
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
    assert receipt.decision_contract["manage"] == "stockbot.position.position_manager.PositionManager"
    assert receipt.decision_contract["replay"] == (
        "stockbot.learning.measurement.manage_resim_replay.load_and_replay"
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


class _FakeArchive:
    """봉 아카이브 더블 — 실 SQLite(형제 프로젝트 orca)에 붙지 않는 무I/O 대역."""

    opened: ClassVar[list[str]] = []
    closed: ClassVar[int] = 0

    def __init__(self, db_path):
        type(self).opened.append(str(db_path))

    def history_fn(self, start, end, ticker):
        return ()

    def close(self):
        type(self).closed += 1


def _patch_archive(monkeypatch):
    _FakeArchive.opened = []
    _FakeArchive.closed = 0
    monkeypatch.setattr(
        "stockbot.learning.measurement.archive_bar_source.ArchiveBarSource", _FakeArchive
    )
    return _FakeArchive


def test_default_executor_delegates_to_existing_manage_replay_contract(tmp_path, monkeypatch):
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    request = _request(path)
    calls = []
    archive = _patch_archive(monkeypatch)

    def fake_load(paths, **kwargs):
        calls.append((paths, kwargs))
        return [], SimpleNamespace(to_dict=lambda: {"n_campaigns": 2, "mean_net_r": 0.1})

    monkeypatch.setattr(
        "stockbot.learning.measurement.manage_resim_replay.load_and_replay", fake_load,
    )
    receipt = run_experiment(tmp_path, request, now_utc=NOW)

    assert receipt.status is ExperimentStatus.COMPLETED
    assert calls[0][0] == [str(path.resolve())]
    assert calls[0][1]["now_iso"] == request.pit_cutoff
    assert calls[0][1]["forward_days"] == 20
    assert receipt.result["n_campaigns"] == 2
    # DK-18 S8: 봉 소스를 안 넘기면 load_and_replay 가 fail-loud → 모든 LAB 요청이 영구 FAILED.
    assert callable(calls[0][1]["history_provider"])
    assert archive.closed == 1  # 소스 수명은 executor 가 닫는다(핸들 누수 금지)


def test_default_executor_uses_the_archive_ssot_default_and_honors_the_parameter(
    tmp_path, monkeypatch
):
    """봉 아카이브 경로 = ``parameters['bars_archive']`` · 미지정이면 SSOT 기본 상수."""
    from stockbot.markets.kr.sources.archive_daily_source import DEFAULT_ARCHIVE_DB

    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    archive = _patch_archive(monkeypatch)
    monkeypatch.setattr(
        "stockbot.learning.measurement.manage_resim_replay.load_and_replay",
        lambda paths, **kwargs: ([], SimpleNamespace(to_dict=lambda: {"n_campaigns": 0})),
    )

    run_experiment(tmp_path, _request(path), now_utc=NOW)
    assert archive.opened == [str(DEFAULT_ARCHIVE_DB)]

    pinned = tmp_path / "pinned.sqlite3"
    run_experiment(
        tmp_path,
        _request(path, bars_archive=str(pinned)),
        now_utc=NOW,
    )
    assert archive.opened[-1] == str(pinned)


def test_unreadable_archive_becomes_a_terminal_failed_receipt(tmp_path, monkeypatch):
    """아카이브 부재는 **사유가 적힌 FAILED 영수증**이지 워커 크래시가 아니다."""
    path = tmp_path / "candidate.json"
    write_json(path, _candidate())

    def boom(_db_path):
        raise RuntimeError("no such archive")

    monkeypatch.setattr(
        "stockbot.learning.measurement.archive_bar_source.ArchiveBarSource", boom
    )
    receipt = run_experiment(tmp_path, _request(path), now_utc=NOW)

    assert receipt.status is ExperimentStatus.FAILED
    assert "bars archive unavailable" in receipt.detail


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
    # 봉 소스가 identity 에 실린다(기본 = archive_daily_source SSOT 상수).
    from stockbot.markets.kr.sources.archive_daily_source import DEFAULT_ARCHIVE_DB

    assert captured[0][1].parameters["bars_archive"] == str(DEFAULT_ARCHIVE_DB)


def test_lab_cli_pins_an_explicit_bars_archive_into_the_experiment_identity(tmp_path, monkeypatch):
    """``--bars-archive`` 가 다르면 **다른 실험**이다 — 결과가 같은 id 아래로 뭉개지면 안 된다."""
    from scripts import run_stock_lab as cli

    path = tmp_path / "candidate.json"
    write_json(path, _candidate())
    captured = []
    monkeypatch.setattr(
        cli, "run_experiment",
        lambda state, request: captured.append(request) or SimpleNamespace(
            status=ExperimentStatus.COMPLETED, to_dict=lambda: {},
        ),
    )
    base = [
        "--state-dir", str(tmp_path), "--candidate", str(path),
        "--pit-cutoff", NOW, "--strategy-revision", "strategy.rev1",
        "--scenario-revision", "scenario.rev1", "--manage-revision", "manage.rev1",
    ]

    cli.main([*base, "--bars-archive", str(tmp_path / "a.sqlite3")])
    cli.main([*base, "--bars-archive", str(tmp_path / "b.sqlite3")])

    assert captured[0].parameters["bars_archive"] != captured[1].parameters["bars_archive"]
    assert captured[0].experiment_id != captured[1].experiment_id
