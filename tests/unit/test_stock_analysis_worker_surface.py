import ast
import contextlib
import importlib.util
import threading
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import pytest

from stockbot.markets.us.sources.kis_us_quote_feed import UsSessionTrade
from stockbot.scenario.watchlist import (
    WatchlistCurationStore,
    add_registration,
)
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_SETUP_WAIT,
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
)
from stockbot.shared.paths import external_broker_snapshot_path, watchlist_path
from stockbot.shared.utils.atomic_json import write_json


def _worker_module():
    path = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
    spec = importlib.util.spec_from_file_location("stock_analysis_worker_surface_test", path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def test_worker_local_ollama_slot_is_single_flight_and_main_loop_never_waits() -> None:
    worker = _worker_module()
    first_entered = threading.Event()
    release_first = threading.Event()
    second_entered = threading.Event()
    results: list[str] = []

    def first() -> str:
        first_entered.set()
        release_first.wait(timeout=5)
        return "first"

    def second() -> str:
        second_entered.set()
        return "second"

    first_thread = threading.Thread(
        target=lambda: results.append(worker._run_local_llm("first", first))
    )
    first_thread.start()
    assert first_entered.wait(timeout=2)

    # 시세 폴을 소유한 메인 루프는 슬롯을 기다리며 멈추지 않고 다음 틱으로 리포트를 미룬다.
    ran, value = worker._try_run_local_llm("report", second)
    assert (ran, value) == (False, None)
    assert not second_entered.is_set()

    second_thread = threading.Thread(
        target=lambda: results.append(worker._run_local_llm("second", second))
    )
    second_thread.start()
    assert not second_entered.wait(timeout=0.1)
    release_first.set()
    first_thread.join(timeout=2)
    second_thread.join(timeout=2)

    assert not first_thread.is_alive() and not second_thread.is_alive()
    assert second_entered.is_set()
    assert results == ["first", "second"]


def test_worker_local_ollama_slot_is_released_after_producer_failure() -> None:
    worker = _worker_module()

    def fail() -> None:
        raise RuntimeError("model failed")

    with pytest.raises(RuntimeError, match="model failed"):
        worker._run_local_llm("broken", fail)
    assert worker._run_local_llm("recovery", lambda: "ok") == "ok"


def test_worker_routes_every_local_ollama_consumer_through_one_slot() -> None:
    """새 데몬을 더할 때 producer 직접호출로 단일 GPU 슬롯을 우회하지 못하게 잠근다."""
    path = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
    tree = ast.parse(path.read_text(encoding="utf-8"))
    producers = {
        "refresh_interpretation_brief",
        "produce_filing_digest",
        "produce_public_figure_digest",
        "produce_symbol_judgment",
        "enrich_one_report_summary",
        "drain_report_inbox",
    }
    direct_calls: set[str] = set()
    routed: set[str] = set()
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call) or not isinstance(node.func, ast.Name):
            continue
        if node.func.id in producers:
            direct_calls.add(node.func.id)
        if node.func.id not in {"_run_local_llm", "_try_run_local_llm"} or len(node.args) < 2:
            continue
        producer = node.args[1]
        if isinstance(producer, ast.Name):
            routed.add(producer.id)

    assert direct_calls == set()
    assert routed == producers


def test_worker_surface_refresh_requests_network_and_yields_to_runtime_writer(
    monkeypatch,
) -> None:
    worker = _worker_module()
    settings = object()
    calls: list[tuple[object, dict]] = []
    refreshed: list[tuple] = []

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (Path("state"), Path("observe"), Path("ledger")))
    monkeypatch.setattr(worker, "resolve_state_dir", lambda _settings: Path("state"))
    monkeypatch.setattr(worker, "_desk_earnings_symbols", lambda _settings: ["005930"])
    monkeypatch.setattr(
        worker, "refresh_desk_market_data",
        lambda actual, **kwargs: refreshed.append((actual, kwargs)),
    )
    monkeypatch.setattr(
        worker,
        "export_surface_snapshot",
        lambda actual, **kwargs: calls.append((actual, kwargs)),
    )

    assert worker._refresh_snapshot() is True
    assert len(refreshed) == 1
    assert refreshed[0][0] is settings
    assert refreshed[0][1]["state_dir"] == Path("state")
    assert refreshed[0][1]["earnings_symbols"] == ["005930"]
    assert "market_context_refresh" not in refreshed[0][1]
    assert calls == [(
        settings,
        {
            "allow_network_enrichment": True,
            "archive_market_brief": True,
            "require_inactive_writer": True,
        },
    )]


def test_worker_starts_one_daemon_surface_enrichment_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_surface_enrichment()
    second = worker._start_surface_enrichment()

    assert first is second
    assert len(created) == 1
    assert created[0].started is True
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-surface-enrichment"


def test_surface_enrichment_loop_refreshes_immediately_before_first_wait(monkeypatch) -> None:
    """앱이 워커를 띄우면 60초 타이머를 먼저 기다리지 않고 최신 시장판부터 만든다."""
    worker = _worker_module()
    calls: list[str] = []
    monkeypatch.setattr(
        worker,
        "_refresh_snapshot",
        lambda *, startup=False: calls.append("startup" if startup else "refresh"),
    )

    def stop_after_first_refresh(_seconds):
        calls.append("sleep")
        raise KeyboardInterrupt

    monkeypatch.setattr(worker.time, "sleep", stop_after_first_refresh)
    with contextlib.suppress(KeyboardInterrupt):
        worker._surface_enrichment_loop()

    assert calls == ["startup", "refresh", "sleep"]


def test_startup_surface_refresh_forces_only_bounded_briefing_sources(monkeypatch) -> None:
    worker = _worker_module()
    settings = object()
    refresh_calls: list[dict] = []
    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(worker, "resolve_state_dir", lambda _settings: Path("state"))
    monkeypatch.setattr(worker, "_desk_earnings_symbols", lambda _settings: ["005930"])
    monkeypatch.setattr(
        worker, "refresh_desk_market_data",
        lambda _settings, **kwargs: refresh_calls.append(kwargs),
    )
    monkeypatch.setattr(worker, "export_surface_snapshot", lambda *_a, **_k: None)

    assert worker._refresh_snapshot(startup=True) is True

    assert refresh_calls[0]["only_sources"] == worker._STARTUP_BRIEFING_SOURCES
    assert refresh_calls[0]["force_sources"] == worker._STARTUP_BRIEFING_SOURCES


def _filing_digest_fixture(tmp_path, receipts: int):
    """관측 루트에 KR 분석 1건(실계약) + 원문 캐시 N건을 심는다(네트워크 0)."""
    from dataclasses import replace

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.analysis.filing_digest import document_fingerprint
    from stockbot.shared.contracts.company_analysis import DisclosureFact
    from tests.unit.test_company_analysis import _analysis

    observe = tmp_path / "observe"
    cache_dir = observe / "dart_analysis_cache"
    cache_dir.mkdir(parents=True, exist_ok=True)
    disclosures = []
    for index in range(receipts):
        receipt = f"2026081200{index:04d}"
        html = f"<html><body><p>공시 본문 {index} 입니다.</p></body></html>"
        write_json(cache_dir / f"doc_html_{receipt}.json", {
            "receipt_no": receipt,
            "parser_revision": "test",
            "source_sha256": "0" * 64,
            "html": html,
        })
        disclosures.append(DisclosureFact(
            receipt_no=receipt,
            title=f"공시 {index}",
            filed_at="2026-08-12T00:00:00+09:00",
            risk_level="INFO",
            source_revision=f"dart:disclosure:{receipt}:{document_fingerprint(html)}",
            document_status="PARSED",
        ))
    base = _analysis()
    evidence = replace(
        base.evidence,
        sections=tuple(
            replace(
                section,
                member_revisions=tuple(item.source_revision for item in disclosures),
            ) if section.section == "disclosures" else section
            for section in base.evidence.sections
        ),
    )
    analysis = replace(base, evidence=evidence, disclosures=tuple(disclosures))
    assert analysis.identity.market == "KR"
    CompanyAnalysisStore(observe).save(analysis)
    dirs = (tmp_path / "state", observe, tmp_path / "ledger")
    return dirs, cache_dir


def test_filing_digest_slot_caps_the_local_llm_work_per_cycle(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    dirs, cache_dir = _filing_digest_fixture(tmp_path, receipts=5)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    calls: list[str] = []

    def fake_produce(**kwargs):
        calls.append(kwargs["receipt_no"])
        assert Path(kwargs["document_cache_dir"]) == cache_dir
        assert kwargs["document_html"]
        return {"status": "PRODUCED", "reject_reason": None}

    monkeypatch.setattr(worker, "produce_filing_digest", fake_produce)
    monkeypatch.setattr(
        worker, "filing_digest_status", lambda *_args, **_kwargs: None,
    )

    assert worker._refresh_filing_digest_once() is True
    assert len(calls) == 3  # 사이클당 상한 — 나머지는 다음 주기가 이어서 처리한다
    assert len(set(calls)) == 3


def test_filing_digest_slot_skips_receipts_that_already_have_a_verdict(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    dirs, _cache_dir = _filing_digest_fixture(tmp_path, receipts=2)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    monkeypatch.setattr(
        worker, "filing_digest_status", lambda *_args, **_kwargs: "REJECTED",
    )
    monkeypatch.setattr(
        worker, "produce_filing_digest",
        lambda **_kwargs: pytest.fail("이미 판정된 원문을 다시 요약하면 안 된다"),
    )

    assert worker._refresh_filing_digest_once() is False


def test_filing_digest_slot_still_reads_a_receipt_merged_with_structured_risk(
    monkeypatch, tmp_path,
) -> None:
    """구조화 사실이 합쳐지면 지문이 source_revision 중간으로 들어간다 — 그래도 요약 대상이다."""
    from dataclasses import replace

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    dirs, _cache_dir = _filing_digest_fixture(tmp_path, receipts=1)
    store = CompanyAnalysisStore(dirs[1])
    analysis = store.load("KR", "005930")
    merged = replace(
        analysis.disclosures[0],
        source_revision=(
            f"{analysis.disclosures[0].source_revision}"
            "+dart:structured:capital_increase:20260812000000:abcd123456"
        ),
    )
    section = next(
        item for item in analysis.evidence.sections if item.section == "disclosures"
    )
    evidence = replace(
        analysis.evidence,
        sections=tuple(
            replace(item, member_revisions=(merged.source_revision,))
            if item is section else item
            for item in analysis.evidence.sections
        ),
    )
    store.save(replace(analysis, evidence=evidence, disclosures=(merged,)))

    worker = _worker_module()
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    monkeypatch.setattr(worker, "filing_digest_status", lambda *_args, **_kwargs: None)
    calls: list[str] = []
    monkeypatch.setattr(worker, "produce_filing_digest", lambda **kwargs: (
        calls.append(kwargs["receipt_no"])
        or {"status": "PRODUCED", "reject_reason": None}
    ))

    assert worker._refresh_filing_digest_once() is True
    assert calls == ["20260812000000"]


def test_filing_digest_slot_stops_the_cycle_when_the_local_llm_is_down(
    monkeypatch, tmp_path, capsys,
) -> None:
    worker = _worker_module()
    dirs, _cache_dir = _filing_digest_fixture(tmp_path, receipts=3)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    monkeypatch.setattr(
        worker, "filing_digest_status", lambda *_args, **_kwargs: None,
    )
    calls: list[str] = []
    monkeypatch.setattr(worker, "produce_filing_digest", lambda **kwargs: (
        calls.append(kwargs["receipt_no"])
        or {
            "status": "REJECTED",
            "reject_reason": f"{worker.TRANSPORT_REJECT_PREFIX}ConnectError",
        }
    ))

    assert worker._refresh_filing_digest_once() is False
    assert len(calls) == 1  # 로컬 LLM 이 죽었으면 남은 공시로 실패를 확대하지 않는다
    assert "로컬 LLM 미응답" in capsys.readouterr().err


def test_filing_digest_slot_ignores_a_document_the_analysis_did_not_pin(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    dirs, cache_dir = _filing_digest_fixture(tmp_path, receipts=1)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    monkeypatch.setattr(
        worker, "filing_digest_status", lambda *_args, **_kwargs: None,
    )
    monkeypatch.setattr(
        worker, "produce_filing_digest",
        lambda **_kwargs: pytest.fail("다른 원문 위에서 요약을 만들면 안 된다"),
    )
    cached_path = next(cache_dir.glob("doc_html_*.json"))
    write_json(cached_path, {
        "receipt_no": cached_path.stem.removeprefix("doc_html_"),
        "parser_revision": "test",
        "source_sha256": "0" * 64,
        "html": "<html><body><p>정정된 다른 원문입니다.</p></body></html>",
    })

    assert worker._refresh_filing_digest_once() is False


def test_worker_starts_one_daemon_filing_digest_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_filing_digest()
    second = worker._start_filing_digest()

    assert first is second
    assert len(created) == 1
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-filing-digest"


def test_fast_watchlist_feed_documents_are_summarized_before_analysis_catalog(
    monkeypatch, tmp_path,
) -> None:
    from stockbot.analysis.filing_digest import document_fingerprint
    from stockbot.shared.paths import watchlist_disclosures_path

    worker = _worker_module()
    observe = tmp_path / "observe"
    cache = observe / "dart_analysis_cache"
    receipt = "20260821000001"
    html = "<html><body><p>신규 공급계약 공시 본문</p></body></html>"
    fingerprint = document_fingerprint(html)
    write_json(cache / f"doc_html_{receipt}.json", {"receipt_no": receipt, "html": html})
    write_json(watchlist_disclosures_path(observe), {
        "schema_version": "watchlist_disclosures.v1",
        "rows": [{
            "source": "OpenDART", "symbol": "005930", "receipt_no": receipt,
            "title": "단일판매ㆍ공급계약체결", "document_status": "PARSED",
            "source_doc_fingerprint": fingerprint, "findings": [],
        }],
    })
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger"),
    )
    monkeypatch.setattr(worker, "filing_digest_status", lambda *_args, **_kwargs: None)
    calls: list[str] = []
    monkeypatch.setattr(worker, "produce_filing_digest", lambda **kwargs: (
        calls.append(kwargs["receipt_no"])
        or {"status": "PRODUCED", "reject_reason": None}
    ))

    assert worker._refresh_filing_digest_once(limit=1) is True
    assert calls == [receipt]


def test_worker_starts_one_daemon_watchlist_disclosure_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_watchlist_disclosures()
    second = worker._start_watchlist_disclosures()

    assert first is second
    assert len(created) == 1
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-watchlist-disclosures"


def _scenario_evaluation_fixture(tmp_path):
    """관측 루트에 분석 1건(price_bars LIVE)을 심고 (state, observe, ledger) 를 돌려준다.

    데스크 평가 요청은 **저장 분석 정본**을 근거로만 만들어진다(D-047). 여기서는 그 정본만 심고,
    후보 근거는 일부러 두지 않는다 — 근거 없는 요청이 좌표를 합성하지 않고 durable ``REJECTED``
    로 끝나는 것이 이 슬롯의 계약이기 때문이다.
    """
    from dataclasses import replace

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    base = _analysis()
    analysis = replace(
        base,
        evidence=replace(
            base.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base.evidence.sections
            ),
        ),
    )
    observe = tmp_path / "observe"
    CompanyAnalysisStore(observe).save(analysis)
    return (tmp_path / "state", observe, tmp_path / "ledger"), analysis


def _submit_desk_evaluation(state_dir, analysis, *, request_id: str):
    from stockbot.analysis.evaluate_scenarios_jobs import submit_scenario_evaluation

    assert analysis.market_snapshot is not None
    return submit_scenario_evaluation(
        state_dir,
        symbol=analysis.identity.symbol,
        actor="desk",
        market=analysis.identity.market,
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
        requested_at="2026-08-17T01:00:00+00:00",
        request_id=request_id,
    )


def test_scenario_evaluation_slot_drains_desk_requests_to_a_terminal_receipt(
    monkeypatch, tmp_path,
) -> None:
    """PENDING 요청 → 워커 슬롯 1회 → durable 판정. 근거 없으면 좌표 대신 REJECTED 를 남긴다."""
    from stockbot.analysis.evaluate_scenarios_jobs import (
        ScenarioEvaluationJobStatus,
        ScenarioEvaluationJobStore,
    )

    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    _submit_desk_evaluation(dirs[0], analysis, request_id="evaluate-desk-drain")

    assert worker._drain_scenario_evaluations_once() == 1

    stored = ScenarioEvaluationJobStore(dirs[0]).load("evaluate-desk-drain")
    assert stored is not None
    assert stored.status is ScenarioEvaluationJobStatus.REJECTED
    assert stored.match_set is None  # 근거 없이 좌표를 만들지 않는다
    assert stored.missing_capabilities == (
        "candidate_evidence", "allowed_playbooks", "key_levels",
    )
    assert stored.completed_at is not None
    # 같은 슬롯을 다시 돌려도 terminal job 은 다시 처리되지 않는다(PENDING 만 드레인).
    assert worker._drain_scenario_evaluations_once() == 0


def test_scenario_evaluation_slot_runs_the_matcher_for_pinned_candidate_evidence(
    monkeypatch, tmp_path,
) -> None:
    """후보 근거가 exact 하게 pin 되면 같은 matcher 가 돌아 SUCCEEDED 좌표가 영속된다."""
    from stockbot.analysis.evaluate_scenarios_jobs import (
        ScenarioEvaluationJobStatus,
        ScenarioEvaluationJobStore,
        submit_scenario_evaluation,
    )
    from stockbot.shared.paths import candidates_dir
    from tests.unit.test_scenario_matcher import _candidate

    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    candidate = _candidate(
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0, support_zone_count=2,
            resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT",),
    )
    evidence = candidate.candidate_evidence
    assert evidence is not None and analysis.market_snapshot is not None
    write_json(candidates_dir(dirs[1]) / "KR_PREMARKET_2026-07-30.json", CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-07-30",
        market="KR",
        scan_mode="PREMARKET",
        created_at_utc="2026-07-30T00:00:00+00:00",
        expires_at="2126-07-31T00:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fixture"),
        candidates=(candidate,),
    ).to_dict())
    submit_scenario_evaluation(
        dirs[0],
        symbol=analysis.identity.symbol,
        actor="desk",
        market=analysis.identity.market,
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        requested_at="2026-08-17T01:00:00+00:00",
        request_id="evaluate-desk-candidate",
    )

    assert worker._drain_scenario_evaluations_once() == 1

    stored = ScenarioEvaluationJobStore(dirs[0]).load("evaluate-desk-candidate")
    assert stored is not None
    assert stored.status is ScenarioEvaluationJobStatus.SUCCEEDED
    assert stored.match_set is not None
    assert stored.match_set.candidate_id == evidence.candidate_id


def test_scenario_evaluation_slot_caps_work_per_cycle(monkeypatch, tmp_path) -> None:
    from stockbot.analysis.evaluate_scenarios_jobs import ScenarioEvaluationJobStore

    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    for index in range(3):
        _submit_desk_evaluation(dirs[0], analysis, request_id=f"evaluate-desk-cap{index}")

    assert worker._drain_scenario_evaluations_once(limit=2) == 2
    # 남은 요청은 사라지지 않고 다음 주기가 이어서 처리한다.
    assert len(ScenarioEvaluationJobStore(dirs[0]).pending()) == 1
    assert worker._drain_scenario_evaluations_once(limit=2) == 1


def test_scenario_evaluation_slot_keeps_draining_after_one_job_fails(
    monkeypatch, tmp_path,
) -> None:
    """한 job 의 실패가 큐와 워커를 죽이지 않는다(fail-soft)."""
    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    _submit_desk_evaluation(dirs[0], analysis, request_id="evaluate-desk-a-broken")
    _submit_desk_evaluation(dirs[0], analysis, request_id="evaluate-desk-b-healthy")
    real_run = worker.run_scenario_evaluation_job

    def flaky(state_dir, observe_dir, *, request_id, completed_at):
        if request_id == "evaluate-desk-a-broken":
            raise OSError("job store unavailable")
        return real_run(
            state_dir, observe_dir, request_id=request_id, completed_at=completed_at,
        )

    monkeypatch.setattr(worker, "run_scenario_evaluation_job", flaky)

    assert worker._drain_scenario_evaluations_once() == 1


def test_scenario_evaluation_slot_makes_no_network_or_order_calls(monkeypatch, tmp_path) -> None:
    """슬롯 계약 = 무네트워크. 판정 경로가 KIS/DART/표면 export 를 부르면 실패한다."""
    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    monkeypatch.setattr(
        worker, "_refresh_snapshot",
        lambda: pytest.fail("평가 슬롯은 표면 export 를 직접 돌리지 않는다(60초 주기 소관)"),
    )
    monkeypatch.setattr(
        worker, "build_quote_client",
        lambda *_a, **_k: pytest.fail("평가 슬롯은 KIS 시세 클라이언트를 만들지 않는다"),
    )
    monkeypatch.setattr(
        worker, "run_without_console",
        lambda *_a, **_k: pytest.fail("평가 슬롯은 외부 프로세스를 띄우지 않는다"),
    )
    _submit_desk_evaluation(dirs[0], analysis, request_id="evaluate-desk-nonetwork")

    assert worker._drain_scenario_evaluations_once() == 1


def test_worker_starts_one_daemon_scenario_evaluation_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_scenario_evaluations()
    second = worker._start_scenario_evaluations()

    assert first is second
    assert len(created) == 1
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-scenario-evaluations"


def test_desk_evaluation_request_lands_in_the_queue_the_worker_drains(monkeypatch, tmp_path) -> None:
    """폐회로: 데스크 POST 가 쓴 요청을 **같은 루트**에서 워커가 집어 판정한다(CR-9 경로 분기 잠금)."""
    from fastapi.testclient import TestClient

    from stockbot.surface.dashboard.app import create_app

    worker = _worker_module()
    dirs, analysis = _scenario_evaluation_fixture(tmp_path)
    state_dir, observe_dir, ledger_dir = dirs
    state_dir.mkdir(parents=True, exist_ok=True)
    ledger_dir.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    client = TestClient(create_app(
        state_dir, ledger_dir,
        surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=tmp_path / "inbox",
        knowledge_root=tmp_path / "knowledge",
    ))

    submitted = client.post(
        "/api/stock/evaluate_scenarios", json={"symbol": analysis.identity.symbol},
    ).json()
    assert submitted["status"] == "PENDING"

    assert worker._drain_scenario_evaluations_once() == 1

    from stockbot.analysis.evaluate_scenarios_jobs import ScenarioEvaluationJobStore

    stored = ScenarioEvaluationJobStore(state_dir).load(submitted["request_id"])
    assert stored is not None and stored.status.value == "REJECTED"
    assert stored.actor == "desk"


def test_sector_flow_refresh_runs_once_for_latest_completed_session(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    env_file = tmp_path / "trade.env"
    env_file.write_text("SAFE=1\n", encoding="utf-8")
    observe = tmp_path / "observe"
    state = tmp_path / "state"
    calls: list[list[str]] = []

    monkeypatch.setattr(worker, "_ANALYZE_ENV", env_file)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, tmp_path / "ledger"))
    monkeypatch.setattr(worker, "_latest_completed_sector_flow_date", lambda *_args: "2026-08-05")
    monkeypatch.setattr(
        worker,
        "run_without_console",
        lambda command, **_kwargs: (
            calls.append(command)
            or SimpleNamespace(returncode=0, stdout="ok\n", stderr="")
        ),
    )

    assert worker._refresh_sector_flow_once() is True
    assert calls == [[
        worker._python(), "scripts/run_eod_sector_flow.py",
        "--kis-env-file", str(env_file), "--date", "2026-08-05",
    ]]

    from stockbot.shared.paths import sector_flow_snapshot_path
    from stockbot.shared.utils.atomic_json import write_json
    write_json(sector_flow_snapshot_path(observe, market="KR"), {
        "schema_version": "sector_flow.v1", "market": "KR", "data_date": "2026-08-05",
    })
    assert worker._refresh_sector_flow_once() is False
    assert len(calls) == 1


def test_sector_flow_date_ignores_weekend_none_markers(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    state = tmp_path / "state"
    from stockbot.markets.kr.market_context.krx_index_history import save_cache
    from stockbot.shared.paths import index_history_cache_path

    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, tmp_path / "observe", tmp_path / "ledger"))
    state.mkdir()
    for board in ("KOSPI", "KOSDAQ"):
        save_cache(
            index_history_cache_path(board, state),
            {"20260807": [1.0, 2.0, 0.5, 1.5], "20260808": None},
            idx_name=board,
        )

    assert worker._latest_completed_sector_flow_date(
        datetime(2026, 8, 9, 1, tzinfo=UTC)
    ) == "2026-08-07"


def test_us_research_bulk_refresh_is_daily_and_uses_worker_observe_root(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    observe = tmp_path / "observe"
    calls: list[tuple[list[str], dict]] = []
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger"),
    )
    monkeypatch.setattr(
        worker,
        "run_without_console",
        lambda command, **kwargs: (
            calls.append((command, kwargs))
            or SimpleNamespace(returncode=0, stdout="", stderr="")
        ),
    )
    now = datetime(2026, 8, 13, 1, tzinfo=UTC)

    assert worker._refresh_us_research_bulk_once(now) is True
    assert worker._refresh_us_research_bulk_once(now) is False
    assert [call[0][1] for call in calls] == [
        "scripts/ingest_sec_ftd.py", "scripts/ingest_sec_nport.py",
    ]
    assert calls[0][0][-1] == str(observe / "sec_ftd")
    assert calls[1][0][-1] == str(observe / "sec_nport")
    assert all(call[1]["timeout"] == 3600 for call in calls)
    stamp = (observe / "us_research_bulk_refresh.json").read_text(encoding="utf-8")
    assert '"refresh_date":"2026-08-13"' in stamp.replace(" ", "").replace("\n", "")

    restarted = _worker_module()
    monkeypatch.setattr(
        restarted,
        "worker_dirs",
        lambda: (tmp_path / "state", observe, tmp_path / "ledger"),
    )
    monkeypatch.setattr(
        restarted,
        "run_without_console",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(AssertionError("reran")),
    )
    assert restarted._refresh_us_research_bulk_once(now) is False


def test_worker_starts_one_daemon_us_research_bulk_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_us_research_bulk_refresh()
    second = worker._start_us_research_bulk_refresh()

    assert first is second
    assert len(created) == 1
    assert created[0].started is True
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-us-research-bulk"


def test_us_research_bulk_failure_is_not_marked_complete(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    calls = 0

    def fail(_command, **_kwargs):
        nonlocal calls
        calls += 1
        return SimpleNamespace(returncode=1, stdout="", stderr="provider unavailable")

    monkeypatch.setattr(
        worker,
        "worker_dirs",
        lambda: (tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"),
    )
    monkeypatch.setattr(worker, "run_without_console", fail)
    now = datetime(2026, 8, 13, 1, tzinfo=UTC)

    assert worker._refresh_us_research_bulk_once(now) is False
    assert worker._refresh_us_research_bulk_once(now) is False
    assert calls == 2
    assert not (tmp_path / "observe" / "us_research_bulk_refresh.json").exists()


def test_kr_research_scan_slots_skip_weekends_and_match_weekday_phases() -> None:
    worker = _worker_module()

    assert worker._kr_research_scan_slot(datetime(2026, 8, 9, 0, tzinfo=UTC)) is None
    assert worker._kr_research_scan_slot(datetime(2026, 8, 10, 0, 10, tzinfo=UTC)) == (
        "INTRADAY", "intraday_hot", "2026-08-10",
    )
    assert worker._kr_research_scan_slot(datetime(2026, 8, 10, 6, 40, tzinfo=UTC)) == (
        "CLOSE", "close_review", "2026-08-10",
    )


class _FakeKrCalendar:
    """주입용 거래일 캘린더 — 날짜별 ``is_open_day`` 판정을 고정한다(실 XKRX 의존 제거)."""

    def __init__(self, verdicts: dict[str, bool | None], *, raises: bool = False) -> None:
        self._verdicts = verdicts
        self._raises = raises
        self.asked: list[str] = []

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        self.asked.append(yyyymmdd)
        if self._raises:
            raise RuntimeError("date out of calendar bounds")
        return self._verdicts.get(yyyymmdd)


# KST 2026-08-17(월) 12:00 = 광복절 대체공휴일 장중 시각 / 2026-08-18(화) 12:00 = 개장 평일.
_KR_HOLIDAY_NOON = datetime(2026, 8, 17, 3, 0, tzinfo=UTC)
_KR_OPEN_NOON = datetime(2026, 8, 18, 3, 0, tzinfo=UTC)


def test_kr_research_scan_slot_closes_every_slot_on_a_confirmed_exchange_holiday(monkeypatch) -> None:
    """2026-08-17 실사고 회귀: 휴장 평일에는 세 슬롯 모두 열리지 않는다.

    슬롯이 열리면 scan_runner 가 F13-f 로 INTRADAY_HOT→CLOSE_REVIEW 강등해 ``KR_CLOSE_*.json`` 을
    내는데, 호출부(:func:`_refresh_kr_research_scan_once`)는 ``KR_INTRADAY_*.json`` 을 기다리므로
    산출을 영원히 못 찾고 매 주기 재스폰한다(휴장일 내내 스캔 무한 반복). 슬롯을 먼저 닫아
    그 불일치 자체를 만들지 않는다.
    """
    worker = _worker_module()
    calendar = _FakeKrCalendar({"20260817": False, "20260818": True})
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: calendar)

    assert worker._kr_research_scan_slot(datetime(2026, 8, 16, 22, 0, tzinfo=UTC)) is None  # 07:00 PRE
    assert worker._kr_research_scan_slot(_KR_HOLIDAY_NOON) is None                          # 12:00 INTRA
    assert worker._kr_research_scan_slot(datetime(2026, 8, 17, 8, 0, tzinfo=UTC)) is None    # 17:00 CLOSE
    # 개장 평일은 기존 동작 그대로(게이트가 과차단이 아님).
    assert worker._kr_research_scan_slot(_KR_OPEN_NOON) == (
        "INTRADAY", "intraday_hot", "2026-08-18",
    )
    assert calendar.asked == ["20260817", "20260817", "20260817", "20260818"]


def test_kr_research_scan_slot_keeps_the_weekday_fallback_when_the_holiday_is_unknown(
    monkeypatch,
) -> None:
    """``is False``(확정 휴장)만 차단한다 — 모름·미가용·조회예외는 기존 요일 폴백을 유지한다.

    미장 슬롯의 ``is not True`` 보다 관대한 것이 의도다: XKRX 패키지가 없는 환경에서 KR 자동
    스캔 전체가 조용히 죽으면 안 된다(F13-f 강등·``is_kr_continuous_session`` 과 같은 관례).
    """
    worker = _worker_module()
    expected = ("INTRADAY", "intraday_hot", "2026-08-17")

    monkeypatch.setattr(
        worker, "_kr_holiday_calendar_or_none", lambda: _FakeKrCalendar({"20260817": None}),
    )
    assert worker._kr_research_scan_slot(_KR_HOLIDAY_NOON) == expected

    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: None)  # 캘린더 미가용
    assert worker._kr_research_scan_slot(_KR_HOLIDAY_NOON) == expected

    monkeypatch.setattr(  # 범위 밖 조회 예외(XKRX 세션 범위 = 구성 시점 ±1년) = 모름과 동급
        worker, "_kr_holiday_calendar_or_none", lambda: _FakeKrCalendar({}, raises=True),
    )
    assert worker._kr_research_scan_slot(_KR_HOLIDAY_NOON) == expected


def test_kr_holiday_calendar_is_constructed_once_per_process_even_when_unavailable(
    monkeypatch,
) -> None:
    """XKRX 구성은 첫 호출에 수 초 걸린다 — 5분 주기 슬롯 판정이 매번 재구성하면 안 된다."""
    worker = _worker_module()
    builds = {"n": 0}

    def _build():
        builds["n"] += 1
        return None

    monkeypatch.setattr(worker, "xkrx_calendar_or_none", _build)

    assert worker._kr_holiday_calendar_or_none() is None
    assert worker._kr_holiday_calendar_or_none() is None
    assert builds["n"] == 1


def test_kr_research_scan_slot_reads_the_real_exchange_calendar_on_the_2026_08_17_holiday() -> None:
    """회귀 앵커: 주입 없이 **실 XKRX** 로도 광복절 대체공휴일이 닫히고 다음 거래일은 열린다."""
    worker = _worker_module()

    assert worker._kr_holiday_calendar_or_none() is not None  # 의존성 부재면 배선 회귀
    assert worker._kr_research_scan_slot(_KR_HOLIDAY_NOON) is None
    assert worker._kr_research_scan_slot(_KR_OPEN_NOON) == (
        "INTRADAY", "intraday_hot", "2026-08-18",
    )


def _write_kr_candidate_file(path: Path, *, scan_mode: str, trading_date: str) -> None:
    """유효(미만료) KR 후보 파일 1개. 만료 시각은 실행 시각과 무관하게 미래로 고정한다."""
    write_json(path, CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market="KR",
        scan_mode=scan_mode,
        created_at_utc=f"{trading_date}T00:10:00+00:00",
        expires_at="2099-01-01T00:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="test"),
        candidates=(),
    ).to_dict())


def _kr_scan_harness(worker, monkeypatch, tmp_path, *, slot):
    """``_refresh_kr_research_scan_once`` 를 무네트워크로 돌리는 최소 배선(스폰 argv 기록)."""
    observe = tmp_path / "observe"
    settings = worker.Settings({"DATA_OBSERVE_DIR": str(observe)}, "test")
    spawns: list[list[str]] = []
    analyze_env = tmp_path / "analyze.env"
    analyze_env.write_text("", encoding="utf-8")

    import stockbot.app.scan.scan_runner as scan_runner

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(worker, "_kr_research_scan_slot", lambda *_a, **_k: slot)
    monkeypatch.setattr(worker, "_ANALYZE_ENV", analyze_env)
    monkeypatch.setattr(scan_runner, "_runner_is_live", lambda _settings: None)
    monkeypatch.setattr(worker, "_refresh_snapshot", lambda *_a, **_k: None)
    monkeypatch.setattr(
        worker, "run_without_console",
        lambda command, **_kwargs: (
            spawns.append(command) or SimpleNamespace(returncode=0, stdout="", stderr="")
        ),
    )
    return worker.candidates_dir(observe), spawns


def test_kr_research_scan_accepts_the_holiday_downgraded_artifact_instead_of_respawning(
    monkeypatch, tmp_path,
) -> None:
    """DK-7 잔여: INTRADAY 슬롯이 열린 채 스캔이 F13-f 강등 산출(``KR_CLOSE_*``)을 낸 경우.

    실사고 사슬은 "슬롯은 INTRADAY 를 기대 · 강등은 CLOSE 를 냄 → 산출을 못 찾아 매 주기 재스폰"
    이었다(10:45·11:40 실측). 강등은 오류가 아니라 정당한 산출이므로 슬롯을 만족시켜야 한다.
    """
    worker = _worker_module()
    candidates, spawns = _kr_scan_harness(
        worker, monkeypatch, tmp_path, slot=("INTRADAY", "intraday_hot", "2026-08-17"),
    )
    candidates.mkdir(parents=True, exist_ok=True)
    _write_kr_candidate_file(
        candidates / "KR_CLOSE_2026-08-17.json", scan_mode="CLOSE", trading_date="2026-08-17",
    )

    assert worker._refresh_kr_research_scan_once() is False
    assert spawns == []  # 재스폰 0 — 루프가 닫혔다


def test_kr_research_scan_premarket_slot_does_not_accept_a_close_artifact(
    monkeypatch, tmp_path,
) -> None:
    """강등 규칙이 없는 슬롯까지 넓히지 않는다 — F13-f 는 INTRADAY_HOT→CLOSE_REVIEW 하나뿐.

    PREMARKET 이 CLOSE 산출로 만족되면 전날 리뷰 파일 때문에 진짜 장전 스캔이 사라진다.
    """
    worker = _worker_module()
    candidates, spawns = _kr_scan_harness(
        worker, monkeypatch, tmp_path, slot=("PREMARKET", "premarket_daily", "2026-08-18"),
    )
    candidates.mkdir(parents=True, exist_ok=True)
    _write_kr_candidate_file(
        candidates / "KR_CLOSE_2026-08-18.json", scan_mode="CLOSE", trading_date="2026-08-18",
    )

    assert worker._refresh_kr_research_scan_once() is False  # 스폰했으나 기대 산출이 없다
    assert [command[3] for command in spawns] == ["--env-file"]  # 정확히 1회 스폰
    assert spawns[0][spawns[0].index("--scan-mode") + 1] == "PREMARKET"


def test_kr_research_scan_still_produces_when_the_expected_artifact_is_absent(
    monkeypatch, tmp_path,
) -> None:
    """게이트가 과차단이 아님: 산출이 없으면 스폰하고, 기대 mode 산출이 나오면 성공 처리한다."""
    worker = _worker_module()
    candidates, spawns = _kr_scan_harness(
        worker, monkeypatch, tmp_path, slot=("INTRADAY", "intraday_hot", "2026-08-18"),
    )

    def _spawn(command, **_kwargs):
        spawns.append(command)
        candidates.mkdir(parents=True, exist_ok=True)
        _write_kr_candidate_file(
            candidates / "KR_INTRADAY_2026-08-18.json",
            scan_mode="INTRADAY", trading_date="2026-08-18",
        )
        return SimpleNamespace(returncode=0, stdout="", stderr="")

    monkeypatch.setattr(worker, "run_without_console", _spawn)

    assert worker._refresh_kr_research_scan_once() is True
    assert len(spawns) == 1
    assert worker._refresh_kr_research_scan_once() is False  # 2회차는 산출 재사용
    assert len(spawns) == 1


def test_kr_holiday_downgrade_table_matches_the_scan_side_rule() -> None:
    """강등 표는 스캔 쪽 1차 출처와 같아야 한다(둘이 갈라지면 재스폰 루프가 되살아난다)."""
    from stockbot.app.scan.scan_profile_resolver import _holiday_downgraded_profile
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import policy_for

    worker = _worker_module()
    downgraded = {
        policy_for(profile).legacy_scan_mode: policy_for(
            _holiday_downgraded_profile(profile, "2026-08-17", lambda _d: False)
        ).legacy_scan_mode
        for profile in (ScanProfile.PREMARKET_DAILY, ScanProfile.INTRADAY_HOT, ScanProfile.CLOSE_REVIEW)
    }
    assert {
        mode: target for mode, target in downgraded.items() if target != mode
    } == worker._KR_HOLIDAY_DOWNGRADED_SCAN_MODE


def test_us_auto_scan_marks_done_only_after_valid_candidate_artifact(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    us_observe = tmp_path / "us-observe"
    us_state = tmp_path / "us-state"
    settings = worker.Settings({
        "US_DATA_OBSERVE_DIR": str(us_observe),
        "US_DATA_STATE_DIR": str(us_state),
    }, "test")
    calls: list[list[str]] = []
    valid = {"value": False}

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(
        worker, "_us_auto_scan_slot", lambda *_args, **_kwargs: ("CLOSE", "2026-08-05", None),
    )
    monkeypatch.setattr(
        worker, "_valid_us_candidate", lambda *_args, **_kwargs: valid["value"],
    )

    def _run(command, **_kwargs):
        calls.append(command)
        valid["value"] = True
        return SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

    monkeypatch.setattr(worker, "run_without_console", _run)

    assert worker._refresh_us_scan_once() is True
    assert calls == [[worker._python(), "-m", "stockbot.app.us_scan_runner"]]
    marker = us_state / "scan_markers" / "us_scan.CLOSE.2026-08-05.done"
    assert marker.is_file()
    assert worker._refresh_us_scan_once() is False
    assert len(calls) == 1


def test_us_auto_scan_regular_slot_waits_for_complete_opening_window() -> None:
    worker = _worker_module()
    before = datetime(2026, 8, 5, 13, 59, tzinfo=UTC)  # 09:59 ET
    ready = datetime(2026, 8, 5, 14, 0, tzinfo=UTC)     # 10:00 ET

    assert worker._us_auto_scan_slot(now=before) is None
    assert worker._us_auto_scan_slot(now=ready) == ("INTRADAY", "2026-08-05", "1000")


def test_us_auto_scan_repairs_an_expired_artifact_even_when_a_done_marker_exists(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    us_observe = tmp_path / "us-observe"
    us_state = tmp_path / "us-state"
    settings = worker.Settings({
        "US_DATA_OBSERVE_DIR": str(us_observe),
        "US_DATA_STATE_DIR": str(us_state),
    }, "test")
    marker = us_state / "scan_markers" / "us_scan.CLOSE.2026-08-05.done"
    marker.parent.mkdir(parents=True)
    marker.touch()
    calls: list[list[str]] = []
    validity = iter((False, True))

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(
        worker, "_us_auto_scan_slot", lambda *_args, **_kwargs: ("CLOSE", "2026-08-05", None),
    )
    monkeypatch.setattr(worker, "_valid_us_candidate", lambda *_args, **_kwargs: next(validity))
    monkeypatch.setattr(
        worker,
        "run_without_console",
        lambda command, **_kwargs: (
            calls.append(command)
            or SimpleNamespace(returncode=0, stdout="repaired\n", stderr="")
        ),
    )

    assert worker._refresh_us_scan_once() is True
    assert calls == [[worker._python(), "-m", "stockbot.app.us_scan_runner"]]
    assert marker.is_file()


def test_us_scan_does_not_dump_candidates_into_watchlist_and_migrates_legacy_auto(
    tmp_path,
) -> None:
    worker = _worker_module()
    state = tmp_path / "us-state"
    store = WatchlistCurationStore(watchlist_path(state))
    rows = add_registration({}, "AAPL", "manual", "desk", on_date="2026-08-01")
    rows = add_registration(
        rows,
        "TSLA",
        "auto",
        "us_scan:SWING_TREND",
        on_date="2026-08-01",
    )
    rows = add_registration(
        rows,
        "AMD",
        "auto",
        "scenario_unfilled:US-S02_52W_HIGH_PULLBACK",
        on_date="2026-08-01",
        action_state=WATCHLIST_ACTION_SETUP_WAIT,
    )
    rows = add_registration(
        rows,
        "NVDA",
        "auto",
        "us_scan:SWING_TREND",
        on_date="2026-01-01",
        classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    )
    store.save(rows)

    def write_scan(path: Path, trading_date: str, symbols: tuple[str, ...]) -> None:
        candidates = tuple(
            CandidateItem(
                symbol=symbol,
                rank=index,
                context_score=85.0,
                intraday_potential_score=80.0,
                swing_context_score=90.0,
                candidate_types=("SWING_TREND",),
                engine_family_scores=EngineFamilyScores(),
                allowed_playbooks=(),
                key_levels=KeyLevels(),
                activation_required=(),
                risk_flags=(),
                engine_votes=({"engine": "US_MOMENTUM_12_1", "pctile": 90.0},),
                capture_price=200.0 + index,
            )
            for index, symbol in enumerate(symbols, start=1)
        )
        write_json(path, CandidateFile(
            schema_version=SCHEMA_VERSION,
            trading_date=trading_date,
            market="US",
            scan_mode="CLOSE",
            created_at_utc=f"{trading_date}T21:00:00+00:00",
            expires_at=f"{trading_date}T23:59:00+00:00",
            data_quality=DataQuality(status="OK", provider="test"),
            candidates=candidates,
        ).to_dict())

    first = tmp_path / "US_CLOSE_2026-08-01.json"
    write_scan(first, "2026-08-01", ("AAPL", "TSLA"))
    assert worker._update_us_watchlist_from_scan(first, state) is True
    rows = store.load()
    assert rows["AAPL"].active is True and rows["AAPL"].registration_source == "manual"
    assert rows["TSLA"].active is False
    assert rows["TSLA"].removal_reason == "policy_migration:scan_shortlist_not_curated"
    assert rows["NVDA"].active is True, "operator-classified core must survive policy migration"

    later = tmp_path / "US_CLOSE_2026-08-08.json"
    write_scan(later, "2026-08-08", ("NVDA",))
    assert worker._update_us_watchlist_from_scan(later, state) is True
    rows = store.load()
    assert rows["AAPL"].active is True, "manual membership must be stale-exempt"
    assert rows["AMD"].active is False and rows["AMD"].removal_reason == "stale:7d"
    assert rows["NVDA"].active is True, "core thesis must be stale-exempt"


def test_us_universe_download_failure_has_backoff_instead_of_retry_storm(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    calls: list[float] = []
    clock = {"now": 100.0}
    monkeypatch.setattr(worker, "_us_universe_date", None)
    monkeypatch.setattr(worker, "_us_universe_retry_after_monotonic", 0.0)
    monkeypatch.setattr(worker.time, "monotonic", lambda: clock["now"])
    monkeypatch.setattr(worker, "market_trading_date", lambda *_args: "2026-08-05")
    monkeypatch.setattr(worker, "utc_now", lambda: object())
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", tmp_path / "observe", tmp_path / "ledger")
    )
    monkeypatch.setattr(worker, "_settings", lambda: {})

    def fail(*_args, **_kwargs):
        calls.append(clock["now"])
        raise OSError("provider unavailable")

    monkeypatch.setattr(worker, "refresh_us_universe_master", fail)

    worker._refresh_us_universe()
    clock["now"] = 101.0
    worker._refresh_us_universe()
    clock["now"] = 401.0
    worker._refresh_us_universe()

    assert calls == [100.0, 401.0]


def test_quote_poll_wires_the_us_session_fetcher_and_keeps_active_views_at_seven_seconds(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    captured = {}
    def us_fetch(_symbol):
        return None
    monkeypatch.setattr(worker, "_quote_client_or_none", lambda: object())
    monkeypatch.setattr(worker, "_us_quote_fetcher_or_none", lambda: us_fetch)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (tmp_path, tmp_path, tmp_path))
    monkeypatch.setattr(worker, "load_active_watches", lambda _state: [object()])
    monkeypatch.setattr(worker, "_poll_symbols", lambda *_args: worker._QuotePollSymbols())
    monkeypatch.setattr(worker.time, "monotonic", lambda: 100.0)
    worker._last_base_poll = None
    worker._last_active_poll = None

    def fake_poll_once(**kwargs):
        captured.update(kwargs)
        return SimpleNamespace(
            fetched=0, attempted=0, active=1, kr_session=False, us_session=False,
            skipped_reasons=(),
        )

    monkeypatch.setattr(worker, "poll_once", fake_poll_once)
    worker._drain_quote_poll()

    assert captured["us_fetch_fn"] is us_fetch
    assert worker.OFF_HOURS_ACTIVE_INTERVAL_SEC == worker.ACTIVE_INTERVAL_SEC == 7.0


def test_quote_poll_symbols_read_us_partition_portfolio_watchlist_and_all_shadow_books(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    kr_state = tmp_path / "kr" / "state"
    kr_ledger = tmp_path / "kr" / "ledger"
    us_state = tmp_path / "us" / "state"
    us_ledger = tmp_path / "us" / "ledger"

    monkeypatch.setattr(worker, "worker_us_dirs", lambda: (us_state, tmp_path / "observe", us_ledger))
    monkeypatch.setattr(worker, "load_core_book", lambda **_kwargs: SimpleNamespace(book=None))
    monkeypatch.setattr(
        worker, "load_target_set", lambda **_kwargs: SimpleNamespace(target_set=None),
    )
    monkeypatch.setattr(
        worker,
        "load_us_portfolio",
        lambda _ledger: {"targets": [{"symbol": "AAPL"}]},
    )

    kr_store = WatchlistCurationStore(watchlist_path(kr_state))
    kr_store.save(add_registration(
        {}, "005930", "manual", "KR", on_date="2026-08-05",
    ))
    us_store = WatchlistCurationStore(watchlist_path(us_state))
    us_store.save(add_registration(
        {}, "INHD", "manual", "US", on_date="2026-08-05",
    ))

    def book(path: Path, *, position: str, pending: str) -> None:
        write_json(path, {
            "schema_version": "us_shadow_book.v1",
            "positions": {position: {"symbol": position}},
            "pending": [{"symbol": pending}],
            "realized_net_usd_total": 0.0,
        })

    book(us_state / "us_shadow_book.json", position="MSFT", pending="NVDA")
    comparison = list(worker.ShadowComparisonArm)
    book(
        worker.shadow_comparison_book_dir(us_state, comparison[0].value)
        / "us_shadow_book.json",
        position="AMD",
        pending="PLTR",
    )
    book(
        worker.shadow_comparison_book_dir(us_state, comparison[1].value)
        / "us_shadow_book.json",
        position="TSLA",
        pending="META",
    )

    write_json(external_broker_snapshot_path(kr_state), {
        "schema_version": "external_broker_snapshot.v1",
        "positions": [
            {"symbol": "000660", "market": "KR"},
            {"symbol": "AAPL", "market": "US"},
        ],
    })

    symbols = worker._poll_symbols(kr_state, kr_ledger)

    assert symbols.kr_watchlist == ("005930",)
    assert "000660" in symbols.kr_holdings
    assert "AAPL" in symbols.us_holdings
    assert symbols.us_watchlist == ("INHD",)
    assert set(symbols.us_holdings) == {"MSFT", "AMD", "TSLA", "AAPL"}
    assert symbols.us_targets == ("AAPL", "NVDA", "PLTR", "META")


def test_after_hours_regular_close_ignores_the_moving_partial_daily_bar(monkeypatch) -> None:
    worker = _worker_module()
    worker._us_session_ladder_cache.clear()
    trade = SimpleNamespace(symbol="AAPL", excd="NAS", session="AFTER")
    def bar(clock, close):
        return SimpleNamespace(date="20260805", time=clock, close=close)
    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 23, tzinfo=UTC))
    monkeypatch.setattr(
        worker, "fetch_us_minute_history",
        lambda *_args, **_kwargs: [bar("085900", 309.18), bar("155900", 310.99), bar("180000", 312.7)],
    )
    prices, regular_close = worker._us_session_ladder(object(), trade)

    assert regular_close == 310.99
    assert prices["REGULAR"] == 310.99


def test_session_ladder_keeps_the_previous_completed_regular_close(monkeypatch) -> None:
    worker = _worker_module()
    worker._us_session_ladder_cache.clear()
    trade = SimpleNamespace(symbol="TSLA", excd="NAS", session="CLOSED")

    def bar(date, clock, close):
        return SimpleNamespace(date=date, time=clock, close=close)

    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 8, 2, tzinfo=UTC))
    monkeypatch.setattr(
        worker,
        "fetch_us_minute_history",
        lambda *_args, **_kwargs: [
            bar("20260806", "155900", 319.53),
            bar("20260807", "155900", 328.55),
        ],
    )

    prices, regular_close = worker._us_session_ladder(object(), trade)

    assert regular_close == 328.55
    assert prices == {"REGULAR": 328.55, "PREVIOUS_REGULAR": 319.53}


def test_premarket_regular_close_comes_from_the_previous_completed_regular_session(
    monkeypatch,
) -> None:
    """프리/데이의 비교 분모는 당일 진행 세션이 아니라 직전 정규장 종가다."""
    worker = _worker_module()
    worker._us_session_ladder_cache.clear()
    trade = SimpleNamespace(symbol="AAPL", excd="NAS", session="PRE")

    def bar(date, clock, close):
        return SimpleNamespace(date=date, time=clock, close=close)

    captured = {}

    def minute_history(*_args, **kwargs):
        captured.update(kwargs)
        return [
            bar("20260804", "155900", 309.75),
            bar("20260805", "085900", 311.20),
        ]

    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 12, tzinfo=UTC))
    monkeypatch.setattr(worker, "fetch_us_minute_history", minute_history)
    prices, regular_close = worker._us_session_ladder(object(), trade)

    assert captured["include_prev_day"] is True
    assert regular_close == 309.75
    assert prices == {"REGULAR": 309.75}


def test_us_session_ladder_refreshes_when_the_market_phase_changes(monkeypatch) -> None:
    """프리 때 만든 분모를 애프터까지 캐시하면 당일 정규장 종가를 놓친다."""
    worker = _worker_module()
    worker._us_session_ladder_cache.clear()
    calls = []

    def bar(date, clock, close):
        return SimpleNamespace(date=date, time=clock, close=close)

    def minute_history(*_args, **_kwargs):
        calls.append(1)
        if len(calls) == 1:
            return [bar("20260804", "155900", 309.75), bar("20260805", "085900", 311.20)]
        return [bar("20260805", "155900", 314.20), bar("20260805", "180000", 315.10)]

    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 23, tzinfo=UTC))
    monkeypatch.setattr(worker, "fetch_us_minute_history", minute_history)
    pre = SimpleNamespace(symbol="AAPL", excd="NAS", session="PRE")
    after = SimpleNamespace(symbol="AAPL", excd="NAS", session="AFTER")
    assert worker._us_session_ladder(object(), pre)[1] == 309.75
    assert worker._us_session_ladder(object(), after)[1] == 314.20
    assert len(calls) == 2


def test_us_display_session_uses_day_window_and_the_exchange_calendar() -> None:
    worker = _worker_module()
    calendar = worker.UsTradingCalendar()

    assert worker._expected_us_display_session(
        datetime(2026, 8, 6, 1, 30, tzinfo=UTC), calendar,
    ) == "DAY"       # 10:30 KST
    assert worker._expected_us_display_session(
        datetime(2026, 8, 6, 12, 0, tzinfo=UTC), calendar,
    ) == "PRE"       # 08:00 ET
    assert worker._expected_us_display_session(
        datetime(2026, 8, 6, 14, 0, tzinfo=UTC), calendar,
    ) == "REGULAR"   # 10:00 ET
    assert worker._expected_us_display_session(
        datetime(2026, 8, 6, 21, 0, tzinfo=UTC), calendar,
    ) == "AFTER"     # 17:00 ET
    assert worker._expected_us_display_session(
        datetime(2026, 8, 6, 0, 30, tzinfo=UTC), calendar,
    ) == "CLOSED"    # 20:30 ET / 09:30 KST gap


def test_us_quote_fetcher_promotes_the_day_market_price_to_the_active_quote(monkeypatch) -> None:
    worker = _worker_module()
    client = object()
    day = UsSessionTrade(
        symbol="AAPL", excd="NAS", last=311.20, diff=None, rate=None,
        volume=10.0, cumulative_volume=10.0, session="DAY", clock="021500",
        session_prices=None, regular_close=None,
    )
    monkeypatch.setattr(worker, "_us_quote_client_or_none", lambda: client)
    monkeypatch.setattr(worker, "_expected_us_display_session", lambda *_args: "DAY")
    monkeypatch.setattr(worker, "fetch_us_day_trade", lambda actual, symbol: day)
    monkeypatch.setattr(
        worker, "_us_session_ladder",
        lambda actual, trade: ({"REGULAR": 309.75}, 309.75),
    )

    quote = worker._us_quote_fetcher_or_none()("AAPL")

    assert quote.session == "DAY"
    assert quote.last == 311.20
    assert quote.regular_close == 309.75
    assert quote.session_prices == {"REGULAR": 309.75, "DAY": 311.20}


def test_us_quote_fetcher_rejects_a_trade_from_a_nonactive_session(monkeypatch) -> None:
    worker = _worker_module()
    client = object()
    stale_after = SimpleNamespace(symbol="AAPL", excd="NAS", session="AFTER")
    monkeypatch.setattr(worker, "_us_quote_client_or_none", lambda: client)
    monkeypatch.setattr(worker, "_expected_us_display_session", lambda *_args: "PRE")
    monkeypatch.setattr(worker, "fetch_us_session_trade", lambda actual, symbol: stale_after)

    assert worker._us_quote_fetcher_or_none()("AAPL") is None


def test_us_quote_fetcher_treats_prior_session_trade_as_no_current_session_print(
    monkeypatch,
) -> None:
    worker = _worker_module()
    client = object()
    prior_regular = UsSessionTrade(
        symbol="PAA", excd="NYS", last=24.59, diff=0.0, rate=0.0,
        volume=1.0, cumulative_volume=1.0, session="REGULAR", clock="155959",
        session_prices=None, regular_close=None,
    )
    official = SimpleNamespace(
        symbol="PAA", excd="NYS", last=24.59, diff=0.0, rate=0.0,
    )
    monkeypatch.setattr(worker, "_us_quote_client_or_none", lambda: client)
    monkeypatch.setattr(worker, "_expected_us_display_session", lambda *_args: "PRE")
    monkeypatch.setattr(
        worker, "fetch_us_session_trade", lambda actual, symbol: prior_regular,
    )
    monkeypatch.setattr(
        worker, "fetch_us_quote", lambda actual, symbol, *, excd: official,
    )

    quote = worker._us_quote_fetcher_or_none()("PAA")

    assert quote.session == "CLOSED_REFERENCE"
    assert quote.status == "REFERENCE"
    assert quote.expected_session == "PRE"
    assert quote.failure_code == "NO_TRADE_THIS_SESSION"
    assert "프리마켓 신규 체결 없음" in quote.failure_reason
    assert "마지막 확인 체결은 정규장" in quote.failure_reason
    assert quote.last == 24.59
    assert quote.regular_close == 24.59


def test_us_quote_fetcher_promotes_matching_pre_trade_to_live(monkeypatch) -> None:
    worker = _worker_module()
    client = object()
    pre = UsSessionTrade(
        symbol="PAA", excd="NYS", last=24.84, diff=0.25, rate=1.02,
        volume=10.0, cumulative_volume=10.0, session="PRE", clock="081500",
        session_prices=None, regular_close=None,
    )
    monkeypatch.setattr(worker, "_us_quote_client_or_none", lambda: client)
    monkeypatch.setattr(worker, "_expected_us_display_session", lambda *_args: "PRE")
    monkeypatch.setattr(worker, "fetch_us_session_trade", lambda actual, symbol: pre)
    monkeypatch.setattr(
        worker, "_us_session_ladder",
        lambda actual, trade: ({"REGULAR": 24.59}, 24.59),
    )

    quote = worker._us_quote_fetcher_or_none()("PAA")

    assert quote.session == "PRE"
    assert quote.status == "LIVE"
    assert quote.last == 24.84
    assert quote.regular_close == 24.59
    assert quote.session_prices == {"REGULAR": 24.59, "PRE": 24.84}
    assert quote.failure_code is None


def test_us_quote_fetcher_closed_keeps_regular_day_return(monkeypatch) -> None:
    worker = _worker_module()
    client = object()
    latest = UsSessionTrade(
        symbol="TSLA", excd="NAS", last=329.10, diff=None, rate=None,
        volume=10.0, cumulative_volume=10.0, session="AFTER", clock="195959",
        session_prices=None, regular_close=None,
    )
    monkeypatch.setattr(worker, "_us_quote_client_or_none", lambda: client)
    monkeypatch.setattr(worker, "_expected_us_display_session", lambda *_args: "CLOSED")
    monkeypatch.setattr(worker, "fetch_us_session_trade", lambda actual, symbol: latest)
    monkeypatch.setattr(
        worker,
        "_us_session_ladder",
        lambda actual, trade: ({"REGULAR": 328.55}, 328.55),
    )
    monkeypatch.setattr(
        worker,
        "fetch_us_quote",
        lambda actual, symbol, *, excd: SimpleNamespace(last=328.55, base=319.53),
    )

    quote = worker._us_quote_fetcher_or_none()("TSLA")

    assert quote.session == "CLOSED"
    assert quote.last == 328.55
    assert quote.diff == pytest.approx(9.02)
    assert quote.rate == pytest.approx((328.55 / 319.53 - 1.0) * 100.0)
    assert quote.session_prices == {
        "REGULAR": 328.55,
        "PREVIOUS_REGULAR": 319.53,
    }


# ── DK-8: 신호 스코어카드 정산 슬롯 ────────────────────────────────────────────────────
def test_worker_starts_one_daemon_signal_scorecard_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_signal_scorecard_settle()
    second = worker._start_signal_scorecard_settle()

    assert first is second
    assert len(created) == 1
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-signal-scorecard-settle"


def test_signal_scorecard_settle_runs_once_per_kst_date(monkeypatch, tmp_path) -> None:
    """스탬프 = KST 날짜당 1회. 정산 0 건이어도 시도는 기록해 sqlite 반복 접근을 막는다."""
    worker = _worker_module()
    observe = tmp_path / "observe"
    observe.mkdir(parents=True)
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger"),
    )
    calls: list[dict] = []
    monkeypatch.setattr(
        worker, "settle_external_context_signals",
        lambda **kwargs: calls.append(kwargs) or {"status": "NO_STORE", "settled": 0},
    )
    now = datetime(2026, 6, 15, 1, 0, tzinfo=UTC)  # 10:00 KST

    assert worker._run_signal_scorecard_settle_once(now=now) is True
    assert worker._run_signal_scorecard_settle_once(now=now) is False  # 같은 KST 날짜 no-op
    assert len(calls) == 1

    stamp = worker.read_json_or_none(observe / "signal_scorecard_settle.json")
    assert stamp["refresh_date"] == "2026-06-15"
    assert stamp["report"]["status"] == "NO_STORE"


def test_signal_scorecard_settle_passes_the_desk_us_state_root(monkeypatch, tmp_path) -> None:
    """US 정산 원장은 데스크·US 스캔과 **같은** 오버라이드 해석(worker_us_dirs)이어야 한다.

    여기서 갈리면 워커가 빈 디렉터리를 보고 US 신호를 영원히 ``US_CLOSES_UNAVAILABLE`` 로 남긴다.
    """
    worker = _worker_module()
    observe = tmp_path / "observe"
    observe.mkdir(parents=True)
    us_state = tmp_path / "us" / "state"
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger"),
    )
    monkeypatch.setattr(
        worker, "worker_us_dirs", lambda: (us_state, observe, tmp_path / "us" / "ledger"),
    )
    calls: list[dict] = []
    monkeypatch.setattr(
        worker, "settle_external_context_signals",
        lambda **kwargs: calls.append(kwargs) or {
            "status": "OK", "settled": 0,
            "markets": {"US": {
                "status": "NO_CLOSES", "reason": "US_CLOSES_UNAVAILABLE", "signals": 3,
            }},
        },
    )

    assert worker._run_signal_scorecard_settle_once(
        now=datetime(2026, 6, 15, 1, 0, tzinfo=UTC)
    ) is True

    assert calls[0]["us_state_dir"] == us_state
    assert calls[0]["state_dir"] == tmp_path / "state"
    stamp = worker.read_json_or_none(observe / "signal_scorecard_settle.json")
    assert stamp["report"]["markets"]["US"]["reason"] == "US_CLOSES_UNAVAILABLE"


# ── DK-8: 외부 컨텍스트 LLM 판단 슬롯 ─────────────────────────────────────────────────
_JUDGMENT_POLICY = {
    "schema": "external_context_policy.v1",
    "version": "test-policy.v1",
    "authority": "SHADOW_DECISION",
    "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
    "min_entry_coverage": 0.75,
    "llm_max_abs_delta": 10.0,
}


def _bundle_entry(symbol: str, aggregate: float) -> dict:
    bundle = {
        "schema": "decision_feature_bundle.v1",
        "bundle_id": f"dfb_{symbol}",
        "market": "KR",
        "symbol": symbol,
        "pit_cutoff_utc": "2026-06-15T05:00:00+00:00",
        "authority": "SHADOW_DECISION",
        "policy_version": "test-policy.v1",
        "coverage": 1.0,
        "quality_status": "USABLE",
        "features": {
            "flow": {
                "group": "flow", "score": 0.6, "confidence": 0.3,
                "evidence_ids": [f"flow:{symbol}"], "status": "OBSERVED",
                "as_of_utc": "2026-06-15T04:00:00+00:00", "reason_codes": [],
            }
        },
        "aggregate_score": aggregate,
        "calibrated_probability": None,
    }
    return {
        "market": "KR", "bundle": bundle, "evidence_ids": [f"flow:{symbol}"],
        "group_notes": {}, "reason_codes": ["AUTHORITY_SHADOW_DECISION"],
    }


def _judgment_fixture(tmp_path, monkeypatch, worker, symbols, *, policy_version="test-policy.v1"):
    """durable 번들 문서 + 워커 루트를 심는다(네트워크 0 · 로컬 파일만)."""
    from stockbot.shared.paths import external_context_bundles_path

    state = tmp_path / "state"
    state.mkdir(parents=True, exist_ok=True)
    doc = {
        "schema": "external_context_bundles.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "pit_cutoff_utc": "2026-06-15T05:00:00+00:00",
        "policy_version": policy_version,
        "authority": "SHADOW_DECISION",
        "symbols": {symbol: _bundle_entry(symbol, score) for symbol, score in symbols.items()},
    }
    write_json(external_context_bundles_path(state), doc)
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (state, tmp_path / "observe", tmp_path / "ledger"),
    )
    monkeypatch.setattr(worker, "load_external_context_policy", lambda: dict(_JUDGMENT_POLICY))
    return state, external_context_bundles_path(state)


def _fake_outcome(entry, symbol, *, status="JUDGED", delta=-4.0):
    from stockbot.analysis.external_context_features import (
        JudgmentOutcome,
        bundle_evidence_fingerprint,
    )

    record = {
        "schema": "external_context_judgment.v1",
        "status": status,
        "bundle_id": entry["bundle"]["bundle_id"],
        "evidence_fingerprint": bundle_evidence_fingerprint(entry["bundle"]),
        "applied_score_delta": delta,
        "score_with_llm": entry["bundle"]["aggregate_score"] + delta,
        "score_without_llm": entry["bundle"]["aggregate_score"],
        "clamped": False,
        "abstain": status != "JUDGED",
        "abstain_reason": None if status == "JUDGED" else "MODEL_ABSTAIN",
    }
    return JudgmentOutcome(symbol, status, record, None)


def test_external_judgment_slot_caps_symbols_and_puts_the_watchlist_first(
    monkeypatch, tmp_path,
) -> None:
    """사이클 예산 3 + 관심종목 우선. 나머지는 다음 주기가 이어서 판단한다."""
    worker = _worker_module()
    state, path = _judgment_fixture(tmp_path, monkeypatch, worker, {
        "AAA": 51.0, "BBB": 90.0, "CCC": 10.0, "DDD": 80.0,
    })
    WatchlistCurationStore(watchlist_path(state)).save(
        add_registration({}, "AAA", "manual", "owner note", on_date="2026-06-15")
    )
    seen: list[str] = []

    def fake_produce(entry, *, symbol, policy, now, **_kwargs):
        assert policy["version"] == "test-policy.v1"
        assert entry["bundle"]["symbol"] == symbol  # 그 심볼의 번들만 넘어간다
        seen.append(symbol)
        return _fake_outcome(entry, symbol)

    monkeypatch.setattr(worker, "produce_symbol_judgment", fake_produce)

    assert worker._refresh_external_judgment_once() is True
    assert seen == ["AAA", "BBB", "CCC"]  # 관심종목 → |aggregate-50| 큰 순
    stored = worker.read_json_or_none(path)["symbols"]
    assert {symbol for symbol, entry in stored.items() if "judgment" in entry} == {
        "AAA", "BBB", "CCC",
    }
    assert stored["AAA"]["judgment"]["applied_score_delta"] == -4.0


def test_external_judgment_slot_skips_symbols_that_already_have_a_verdict(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    state, path = _judgment_fixture(tmp_path, monkeypatch, worker, {"AAA": 90.0})
    doc = worker.read_json_or_none(path)
    doc["symbols"]["AAA"]["judgment"] = _fake_outcome(
        doc["symbols"]["AAA"], "AAA", status="ABSTAINED",
    ).record
    write_json(path, doc)
    monkeypatch.setattr(
        worker, "produce_symbol_judgment",
        lambda *_args, **_kwargs: pytest.fail("이미 판단이 있는 번들을 다시 물었다"),
    )

    assert worker._refresh_external_judgment_once() is False
    assert state.exists()


def test_external_judgment_slot_stops_the_cycle_when_the_local_llm_is_down(
    monkeypatch, tmp_path,
) -> None:
    """전송 실패는 그 사이클을 접을 뿐 판단으로 영속되지 않는다(기권 위장 금지)."""
    worker = _worker_module()
    _state, path = _judgment_fixture(tmp_path, monkeypatch, worker, {"AAA": 90.0, "BBB": 80.0})
    from stockbot.analysis.external_context_features import JudgmentOutcome

    seen: list[str] = []

    def fake_produce(entry, *, symbol, policy, now, **_kwargs):
        seen.append(symbol)
        return JudgmentOutcome(symbol, "TRANSPORT_FAILED", None, "llm_call_failed:TimeoutError")

    monkeypatch.setattr(worker, "produce_symbol_judgment", fake_produce)

    assert worker._refresh_external_judgment_once() is False
    assert seen == ["AAA"]  # 첫 실패에서 사이클을 접는다
    stored = worker.read_json_or_none(path)["symbols"]
    assert all("judgment" not in entry for entry in stored.values())


def test_external_judgment_slot_refuses_a_bundle_from_another_policy_version(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    _state, _path = _judgment_fixture(
        tmp_path, monkeypatch, worker, {"AAA": 90.0}, policy_version="other-policy.v9",
    )
    monkeypatch.setattr(
        worker, "produce_symbol_judgment",
        lambda *_args, **_kwargs: pytest.fail("정책이 다른 번들 위에서 판단했다"),
    )

    assert worker._refresh_external_judgment_once() is False


def test_external_judgment_slot_is_inert_without_a_bundle_document(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    state = tmp_path / "state"
    state.mkdir()
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (state, tmp_path / "observe", tmp_path / "ledger"),
    )
    monkeypatch.setattr(
        worker, "produce_symbol_judgment",
        lambda *_args, **_kwargs: pytest.fail("번들 없이 로컬 LLM 을 불렀다"),
    )

    assert worker._refresh_external_judgment_once() is False


def test_worker_starts_one_daemon_external_judgment_thread(monkeypatch) -> None:
    worker = _worker_module()
    created = []

    class FakeThread:
        def __init__(self, **kwargs):
            self.kwargs = kwargs
            self.started = False
            created.append(self)

        def is_alive(self):
            return self.started

        def start(self):
            self.started = True

    monkeypatch.setattr(worker.threading, "Thread", FakeThread)

    first = worker._start_external_judgment()
    second = worker._start_external_judgment()

    assert first is second
    assert len(created) == 1
    assert created[0].kwargs["daemon"] is True
    assert created[0].kwargs["name"] == "desk-external-judgment"


# ══════════════════════════════════════════════════════════════════════════════════════
# U-D DAY 레인 관측 창 — INTRADAY 스캔 슬롯 하루 1회 → 하루 N회
# ══════════════════════════════════════════════════════════════════════════════════════


def test_us_intraday_slots_open_at_each_configured_time_not_once_a_day() -> None:
    """옛 규칙은 10:00 ET 이후 아무 때나 1회였다 — 이제 슬롯마다 열린다."""
    worker = _worker_module()

    def slot_at(hour: int, minute: int):
        # 2026-08-05(수) 정규장. ET = UTC-4 (DST).
        return worker._us_auto_scan_slot(
            now=datetime(2026, 8, 5, hour + 4, minute, tzinfo=UTC)
        )

    assert slot_at(9, 59) is None            # 첫 슬롯 전에는 열지 않는다
    assert slot_at(10, 0) == ("INTRADAY", "2026-08-05", "1000")
    assert slot_at(11, 29) == ("INTRADAY", "2026-08-05", "1000")   # 아직 같은 슬롯
    assert slot_at(11, 30) == ("INTRADAY", "2026-08-05", "1130")
    assert slot_at(13, 59) == ("INTRADAY", "2026-08-05", "1130")
    assert slot_at(14, 0) == ("INTRADAY", "2026-08-05", "1400")
    assert slot_at(15, 59) == ("INTRADAY", "2026-08-05", "1400")


def test_a_late_start_takes_only_the_newest_slot_instead_of_backfilling() -> None:
    """분봉은 늘 '지금까지'라 지난 슬롯을 뒤늦게 돌리면 같은 단면을 두 번 적는 셈이 된다."""
    worker = _worker_module()
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 8, 5, 19, 30, tzinfo=UTC),  # 15:30 ET — 세 슬롯 모두 지남
    ) == ("INTRADAY", "2026-08-05", "1400")


def test_non_regular_slots_keep_their_single_daily_shape() -> None:
    worker = _worker_module()
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 8, 5, 12, 0, tzinfo=UTC),  # 08:00 ET
    ) == ("PREMARKET", "2026-08-05", None)
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 8, 5, 21, 0, tzinfo=UTC),  # 17:00 ET
    ) == ("CLOSE", "2026-08-05", None)
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 9, 5, 15, 0, tzinfo=UTC),  # 휴장일(토요일)
    ) is None


def test_an_early_close_day_never_opens_the_afternoon_slot() -> None:
    """2026-11-27 은 13:00 ET 폐장 — 14:00 슬롯은 국면 자체가 AFTER 라 자동 배제된다."""
    worker = _worker_module()
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 11, 27, 15, 30, tzinfo=UTC),  # 10:30 ET
    ) == ("INTRADAY", "2026-11-27", "1000")
    assert worker._us_auto_scan_slot(
        now=datetime(2026, 11, 27, 19, 0, tzinfo=UTC),  # 14:00 ET — 이미 폐장
    ) == ("CLOSE", "2026-11-27", None)


class TestUsIntradaySlotKnob:
    """``US_SCAN_INTRADAY_SLOTS`` 파싱. 기본값은 UNMEASURED_PRIOR 이며 표본 전 변경 금지."""

    def test_the_prior_is_three_slots_and_survives_an_absent_knob(self) -> None:
        worker = _worker_module()
        assert worker._US_INTRADAY_SLOT_PRIOR == ((10, 0), (11, 30), (14, 0))
        assert worker._parse_us_intraday_slots(None) == worker._US_INTRADAY_SLOT_PRIOR
        assert worker._parse_us_intraday_slots("  ") == worker._US_INTRADAY_SLOT_PRIOR

    def test_slots_are_deduped_and_ordered(self) -> None:
        worker = _worker_module()
        assert worker._parse_us_intraday_slots(
            "15:30, 10:00 ,10:00,09:45",
        ) == ((9, 45), (10, 0), (15, 30))

    def test_a_slot_outside_the_observation_window_fails_loud(self) -> None:
        worker = _worker_module()
        # 09:44 → 완료봉 15개(커널 최소)를 만들 수 없는 자리
        with pytest.raises(ValueError, match="observation window"):
            worker._parse_us_intraday_slots("09:44")
        with pytest.raises(ValueError, match="observation window"):
            worker._parse_us_intraday_slots("16:00")
        with pytest.raises(ValueError, match="HH:MM"):
            worker._parse_us_intraday_slots("1000")

    def test_a_broken_knob_is_announced_and_does_not_take_the_other_lanes_down(
        self, capsys,
    ) -> None:
        worker = _worker_module()
        settings = worker.Settings({"US_SCAN_INTRADAY_SLOTS": "nonsense"}, "test")
        assert worker._us_intraday_slots(settings) == worker._US_INTRADAY_SLOT_PRIOR
        assert "US_SCAN_INTRADAY_SLOTS invalid" in capsys.readouterr().err

    def test_the_knob_actually_moves_the_slot_boundary(self) -> None:
        worker = _worker_module()
        slots = worker._parse_us_intraday_slots("10:00,15:30")
        assert worker._us_auto_scan_slot(
            now=datetime(2026, 8, 5, 18, 0, tzinfo=UTC), slots=slots,  # 14:00 ET
        ) == ("INTRADAY", "2026-08-05", "1000")
        assert worker._us_auto_scan_slot(
            now=datetime(2026, 8, 5, 19, 30, tzinfo=UTC), slots=slots,  # 15:30 ET
        ) == ("INTRADAY", "2026-08-05", "1530")


def _us_scan_fixture(worker, monkeypatch, tmp_path, *, slot):
    """INTRADAY 슬롯 1회 실행 환경. 반환 = (설정, 마커 디렉토리, 산출 파일, 호출 로그)."""
    us_observe = tmp_path / "us-observe"
    us_state = tmp_path / "us-state"
    settings = worker.Settings({
        "US_DATA_OBSERVE_DIR": str(us_observe),
        "US_DATA_STATE_DIR": str(us_state),
    }, "test")
    artifact = us_observe / "candidates" / "US_INTRADAY_2026-08-05.json"
    calls: list[list[str]] = []
    written = {"count": 0}

    def _run(command, **_kwargs):
        calls.append(command)
        written["count"] += 1
        artifact.parent.mkdir(parents=True, exist_ok=True)
        # 새 스캔은 run_id/created_at 이 달라 내용이 반드시 바뀐다.
        artifact.write_text(f'{{"run": {written["count"]}}}', encoding="utf-8")
        return SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(worker, "_valid_us_candidate", lambda *_a, **_k: artifact.is_file())
    monkeypatch.setattr(worker, "run_without_console", _run)
    monkeypatch.setattr(worker, "_update_us_watchlist_from_scan", lambda *_a, **_k: True)
    monkeypatch.setattr(
        worker, "_us_auto_scan_slot",
        lambda *_a, **_k: ("INTRADAY", "2026-08-05", slot["value"]),
    )
    return settings, us_state / "scan_markers", artifact, calls


def test_each_intraday_slot_rescans_even_though_the_candidate_file_is_still_valid(
    monkeypatch, tmp_path,
) -> None:
    """산출 파일은 20:00 ET 까지 유효해서 옛 게이트로는 10:00 하나가 하루를 다 막았다."""
    worker = _worker_module()
    slot = {"value": "1000"}
    _settings, marker_dir, artifact, calls = _us_scan_fixture(
        worker, monkeypatch, tmp_path, slot=slot,
    )

    assert worker._refresh_us_scan_once() is True
    assert calls == [[
        worker._python(), "-m", "stockbot.app.us_scan_runner", "--slot", "1000",
    ]]
    # 레거시 하루-1회 마커는 이름 그대로 남고(옛 판독자 무영향), 슬롯 마커가 옆에 추가된다.
    assert (marker_dir / "us_scan.INTRADAY.2026-08-05.done").is_file()
    assert (marker_dir / "us_scan.INTRADAY.2026-08-05.1000.done").is_file()

    # 같은 슬롯 재호출(워커 5분 주기·재시작 포함) = 멱등, 재스캔 없음.
    assert worker._refresh_us_scan_once() is False
    assert len(calls) == 1

    # 다음 슬롯이 열리면 산출 파일이 유효해도 새 단면을 뜬다.
    slot["value"] = "1130"
    assert worker._refresh_us_scan_once() is True
    assert calls[-1][-2:] == ["--slot", "1130"]
    assert (marker_dir / "us_scan.INTRADAY.2026-08-05.1130.done").is_file()
    assert artifact.read_text(encoding="utf-8") == '{"run": 2}'  # 덮어쓰기 유지


def test_a_slot_that_produced_no_new_artifact_is_not_marked_done(
    monkeypatch, tmp_path, capsys,
) -> None:
    """다른 스캔이 ``.us_scan.lock`` 을 쥐면 러너는 아무것도 안 쓰고 exit 0 을 낸다."""
    worker = _worker_module()
    slot = {"value": "1000"}
    _settings, marker_dir, artifact, calls = _us_scan_fixture(
        worker, monkeypatch, tmp_path, slot=slot,
    )
    artifact.parent.mkdir(parents=True, exist_ok=True)
    artifact.write_text('{"run": 0}', encoding="utf-8")  # 유효한 옛 산출
    monkeypatch.setattr(
        worker, "run_without_console",
        lambda command, **_k: (
            calls.append(command)
            or SimpleNamespace(returncode=0, stdout="skip duplicate\n", stderr="")
        ),
    )

    assert worker._refresh_us_scan_once() is False
    assert len(calls) == 1  # 시도는 했고
    assert not (marker_dir / "us_scan.INTRADAY.2026-08-05.1000.done").exists()
    assert "slot marker withheld" in capsys.readouterr().err


def test_us_close_artifact_is_validated_on_the_observation_day_not_its_target_session(
    tmp_path,
) -> None:
    """W1-fix 회귀: CLOSE 산출의 payload ``trading_date`` 는 다음 세션이다.

    슬롯 게이트가 그 값을 관측일과 비교하면 방금 만든 산출이 매 사이클 "무효"로 읽혀
    ``us_scan_runner`` 가 무한 재실행된다(6천 심볼 벌크 재조회). 대조 축은 관측일이다.
    """
    from stockbot.strategies.us_candidate_writer import write_us_candidate_file

    worker = _worker_module()
    observe = tmp_path / "candidates"
    dest, _run_id = write_us_candidate_file(
        [], output_dir=observe, trading_date="2026-09-04", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    now = datetime(2026, 9, 4, 22, 0, tzinfo=UTC)  # 18:00 ET, 관측 당일 AFTER
    assert worker._valid_us_candidate(
        dest, mode="CLOSE", trading_date="2026-09-04", now=now,
    ) is True
    # 대상 세션 날짜로는 잡히지 않는다(슬롯 축 = 관측일 하나).
    assert worker._valid_us_candidate(
        dest, mode="CLOSE", trading_date="2026-09-08", now=now,
    ) is False


def test_us_watchlist_lifecycle_dates_use_the_observation_day(tmp_path) -> None:
    """stale 일수·제거 기록 날짜는 '마지막으로 본 날' 축이라 관측일이어야 한다(미래일 금지)."""
    from stockbot.strategies.us_candidate_writer import write_us_candidate_file

    worker = _worker_module()
    state = tmp_path / "us-state"
    store = WatchlistCurationStore(watchlist_path(state))
    store.save(add_registration(
        {}, "AMD", "auto", "scenario_unfilled:US-S02_52W_HIGH_PULLBACK",
        on_date="2026-08-01", action_state=WATCHLIST_ACTION_SETUP_WAIT,
    ))
    dest, _run_id = write_us_candidate_file(
        [], output_dir=tmp_path / "candidates", trading_date="2026-09-04", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    assert worker._update_us_watchlist_from_scan(dest, state) is True
    removed = store.load()["AMD"]
    assert removed.active is False
    # 관측일(09-04) 기준 34일 경과 — 대상 세션(09-08)으로 재면 38일로 날짜가 미래로 밀린다.
    assert removed.removed_at == "2026-09-04"


# ══════════════════════════════════════════════════════════════════════════════════════
# S2-B ③ — PRE 레인은 러너-OFF 폴백(스케줄 권위 = 러너 21:00 KST 슬롯)
# ══════════════════════════════════════════════════════════════════════════════════════


def _us_premarket_fixture(worker, monkeypatch, tmp_path):
    """PRE 슬롯 1회 실행 환경. 반환 = (설정, US state 루트, 산출 파일, 자식 호출 로그)."""
    us_observe = tmp_path / "us-observe"
    us_state = tmp_path / "us-state"
    settings = worker.Settings({
        "US_DATA_OBSERVE_DIR": str(us_observe),
        "US_DATA_STATE_DIR": str(us_state),
    }, "test")
    artifact = us_observe / "candidates" / "US_PREMARKET_2026-08-05.json"
    calls: list[list[str]] = []

    def _run(command, **_kwargs):
        calls.append(command)
        artifact.parent.mkdir(parents=True, exist_ok=True)
        artifact.write_text(f'{{"run": {len(calls)}}}', encoding="utf-8")
        return SimpleNamespace(returncode=0, stdout="ok", stderr="")

    monkeypatch.setattr(worker, "_surface_settings", lambda: settings)
    monkeypatch.setattr(
        worker, "_us_auto_scan_slot",
        lambda *_a, **_k: ("PREMARKET", "2026-08-05", None),
    )
    monkeypatch.setattr(worker, "_valid_us_candidate", lambda *_a, **_k: artifact.is_file())
    monkeypatch.setattr(worker, "run_without_console", _run)
    return settings, us_state, artifact, calls


def test_the_premarket_fallback_opens_only_after_the_runner_slot_window() -> None:
    """워커 폴백 개시 시각 = 러너 ``us_premarket`` 슬롯 만료(21:45 KST)."""
    worker = _worker_module()
    assert worker._US_PREMARKET_FALLBACK_KST_HHMM == 2145
    # 2026-08-05 12:44Z = 21:44 KST · 12:45Z = 21:45 KST
    assert worker._us_premarket_fallback_due(datetime(2026, 8, 5, 12, 44, tzinfo=UTC)) is False
    assert worker._us_premarket_fallback_due(datetime(2026, 8, 5, 12, 45, tzinfo=UTC)) is True


def test_worker_does_not_scan_inside_the_runner_premarket_window(monkeypatch, tmp_path) -> None:
    """21:45 KST 전에는 러너 슬롯이 소유한다 — 워커가 같은 벌크를 겹쳐 돌리지 않는다."""
    worker = _worker_module()
    _settings, _state, artifact, calls = _us_premarket_fixture(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(worker, "_update_us_watchlist_from_scan", lambda *_a, **_k: True)

    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 12, 0, tzinfo=UTC))
    assert worker._refresh_us_scan_once() is False
    assert calls == []
    assert not artifact.exists()

    # 창이 닫혔는데도 산출이 없다 = 러너-OFF(또는 슬롯 포기) → 같은 one-shot 을 워커가 띄운다.
    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 12, 45, tzinfo=UTC))
    assert worker._refresh_us_scan_once() is True
    assert calls == [[worker._python(), "-m", "stockbot.app.us_scan_runner"]]


def test_a_runner_produced_premarket_artifact_still_drives_watchlist_curation(
    monkeypatch, tmp_path,
) -> None:
    """스캔을 러너가 띄워도 관심종목 수명주기 정리 소비자는 워커가 승계한다."""
    worker = _worker_module()
    _settings, us_state, artifact, calls = _us_premarket_fixture(worker, monkeypatch, tmp_path)
    curated: list[Path] = []
    monkeypatch.setattr(
        worker, "_update_us_watchlist_from_scan",
        lambda path, _state: (curated.append(path), True)[1],
    )
    monkeypatch.setattr(worker, "utc_now", lambda: datetime(2026, 8, 5, 12, 0, tzinfo=UTC))
    artifact.parent.mkdir(parents=True, exist_ok=True)
    artifact.write_text('{"run": 1}', encoding="utf-8")   # 러너 21:00 슬롯 산출

    assert worker._refresh_us_scan_once() is False
    assert curated == [artifact] and calls == []
    assert (us_state / "scan_markers" / "us_scan.PREMARKET.2026-08-05.done").is_file()

    assert worker._refresh_us_scan_once() is False        # 5분 주기 재호출 = 멱등
    assert len(curated) == 1

    artifact.write_text('{"run": 2}', encoding="utf-8")   # 같은 날 새 산출(러너 재시도)
    assert worker._refresh_us_scan_once() is False
    assert len(curated) == 2                              # 마커 존재만으로 건너뛰지 않는다
