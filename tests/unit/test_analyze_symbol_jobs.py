from __future__ import annotations

import pytest

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJobError,
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    CandidateAnalysisPin,
    submit_analyze_symbol,
)
from stockbot.shared.contracts.company_analysis import SupplySnapshot
from stockbot.shared.paths import analysis_job_path
from stockbot.shared.utils.atomic_json import write_json


def test_submit_analyze_symbol_is_pending_and_idempotent(tmp_path) -> None:
    first = submit_analyze_symbol(
        tmp_path,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-1",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    second = submit_analyze_symbol(
        tmp_path,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-1",
        requested_at="2026-07-30T01:00:00+00:00",
    )

    assert first == second
    assert first.status is AnalyzeSymbolJobStatus.PENDING
    assert AnalyzeSymbolJobStore(tmp_path).pending() == (first,)


def test_resubmitting_a_finished_request_returns_it_instead_of_raising(tmp_path) -> None:
    """A deterministic ``request_id`` identifies the *request*, not the worker's answer to it.

    Comparing whole records meant a resubmission (always built PENDING) could never equal a
    SUCCEEDED/FAILED record, so callers that retry their own deterministic id were told "different
    payload" and lost the finished result instead of reusing it.
    """
    common = {
        "symbol": "005930",
        "fallback_name": "삼성전자",
        "actor": "shadow_premarket",
        "request_id": "analysis-job-finished",
        "requested_at": "2026-07-30T01:00:00+00:00",
    }
    submit_analyze_symbol(tmp_path, **common)
    store = AnalyzeSymbolJobStore(tmp_path)
    store.start("analysis-job-finished", started_at="2026-07-30T01:00:10+00:00")
    finished = store.succeed(
        "analysis-job-finished",
        completed_at="2026-07-30T01:05:00+00:00",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        surface_snapshot="surface-1",
    )

    assert submit_analyze_symbol(tmp_path, **common) == finished

    with pytest.raises(AnalyzeSymbolJobError, match="different payload"):
        submit_analyze_symbol(tmp_path, **{**common, "symbol": "000660"})
    with pytest.raises(AnalyzeSymbolJobError, match="different payload"):
        submit_analyze_symbol(
            tmp_path, **{**common, "requested_at": "2026-07-30T02:00:00+00:00"}
        )
    assert store.load("analysis-job-finished") == finished


def test_job_transitions_preserve_request_and_result_identity(tmp_path) -> None:
    job = submit_analyze_symbol(
        tmp_path,
        symbol="000660",
        fallback_name="SK하이닉스",
        actor="stock_desk",
        request_id="analysis-job-2",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    store = AnalyzeSymbolJobStore(tmp_path)

    running = store.start(job.request_id, started_at="2026-07-30T01:01:00+00:00")
    succeeded = store.succeed(
        job.request_id,
        completed_at="2026-07-30T01:02:00+00:00",
        analysis_id="analysis-1",
        analysis_revision="analysis.rev1",
        evidence_set_id="evidence-1",
        surface_snapshot="/tmp/surface.json",
    )

    assert running.status is AnalyzeSymbolJobStatus.RUNNING
    assert succeeded.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert succeeded.symbol == "000660"
    assert succeeded.analysis_id == "analysis-1"
    assert store.load(job.request_id) == succeeded
    assert store.pending() == ()


def test_failed_job_is_terminal_and_error_is_bounded(tmp_path) -> None:
    job = submit_analyze_symbol(
        tmp_path,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-3",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    store = AnalyzeSymbolJobStore(tmp_path)
    store.start(job.request_id, started_at="2026-07-30T01:01:00+00:00")

    failed = store.fail(
        job.request_id,
        completed_at="2026-07-30T01:02:00+00:00",
        detail="x" * 1000,
    )

    assert failed.status is AnalyzeSymbolJobStatus.FAILED
    assert len(failed.detail or "") == 300


def test_candidate_analysis_pin_round_trips_exact_scan_bar_and_mark(tmp_path) -> None:
    pin = CandidateAnalysisPin(
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-30T00:59:00+00:00",
        bar_revision="bars.scan1",
        current_price=70100.0,
        current_price_asof="2026-07-30T00:59:30+00:00",
        market_cap_krw=400_000_000_000_000.0,
        supply_snapshot=SupplySnapshot(
            data_date="2026-07-29",
            observed_at="2026-07-30T00:59:40+00:00",
            source_unit="KIS_TR_PBMN",
            source_revision="candidate-supply:1",
            foreign_net_buy=100.0,
            institution_net_buy=50.0,
        ),
    )

    job = submit_analyze_symbol(
        tmp_path,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-pinned",
        requested_at="2026-07-30T01:00:00+00:00",
        candidate_pin=pin,
    )

    assert job.candidate_pin == pin
    assert job.candidate_pin.market_cap_krw == 400_000_000_000_000.0
    assert job.candidate_pin.supply_snapshot == pin.supply_snapshot
    assert AnalyzeSymbolJobStore(tmp_path).load(job.request_id) == job


# ── SU-1 시장 축(KR|US) ─────────────────────────────────────────────────────────────────


def test_us_job_normalizes_the_ticker_and_pins_the_market(tmp_path) -> None:
    job = submit_analyze_symbol(
        tmp_path,
        symbol=" aapl ",
        fallback_name="Apple Inc.",
        actor="desk",
        market="us",
        request_id="analysis-job-us",
        requested_at="2026-08-05T01:00:00+00:00",
    )

    assert job.market == "US"
    assert job.symbol == "AAPL", "티커 대소문자가 갈리면 같은 종목이 두 job 으로 쪼개진다"
    assert job.to_dict()["market"] == "US"
    assert AnalyzeSymbolJobStore(tmp_path).load(job.request_id) == job


def test_us_job_accepts_class_share_tickers(tmp_path) -> None:
    job = submit_analyze_symbol(
        tmp_path, symbol="BRK.A", fallback_name="Berkshire", actor="desk", market="US",
        request_id="analysis-job-brk", requested_at="2026-08-05T01:00:00+00:00",
    )
    assert job.symbol == "BRK.A"


def test_kr_job_accepts_an_alphanumeric_krx_short_code(tmp_path) -> None:
    """2024 년부터 KRX 신규 코드는 영문을 섞는다 — 숫자만 받으면 대회 목록(0220W0 등)이 든 배치가 통째로 멈췄다."""
    job = submit_analyze_symbol(
        tmp_path, symbol="0220W0", fallback_name="한화머시너리앤서비스홀딩스", actor="desk", market="KR",
        request_id="analysis-job-0220w0", requested_at="2026-10-06T01:00:00+00:00",
    )
    assert job.symbol == "0220W0"


@pytest.mark.parametrize(
    ("market", "symbol"),
    [
        ("US", "005930"),        # 숫자 티커는 미장 문법이 아니다
        ("US", "TOOLONGX"),      # 6자 초과
        ("US", ".AAPL"),         # 경로 조작 형태
        ("KR", "AAPL"),          # 국장은 KRX 6자 단축코드만
        ("KR", "0220w0"),        # 단축코드의 영문은 대문자다
        ("JP", "7203"),          # 미지원 시장
    ],
)
def test_unsupported_market_symbol_pairs_are_refused(tmp_path, market, symbol) -> None:
    with pytest.raises(AnalyzeSymbolJobError):
        submit_analyze_symbol(
            tmp_path, symbol=symbol, fallback_name=symbol, actor="desk", market=market,
            request_id=f"analysis-job-{market}-{symbol.strip('.')}",
            requested_at="2026-08-05T01:00:00+00:00",
        )


def test_legacy_job_without_market_key_reads_as_kr(tmp_path) -> None:
    """SU-1 이전 job 파일(market 키 없음)이 계약 오류로 죽지 않고 KR 로 읽혀야 한다."""
    legacy = {
        "schema_version": "analyze_symbol_job.v1",
        "request_id": "analysis-job-legacy",
        "actor": "desk",
        "symbol": "005930",
        "fallback_name": "삼성전자",
        "requested_at": "2026-07-30T01:00:00+00:00",
        "candidate_pin": None,
        "status": "PENDING",
        "started_at": None,
        "completed_at": None,
        "analysis_id": None,
        "analysis_revision": None,
        "evidence_set_id": None,
        "surface_snapshot": None,
        "detail": None,
    }
    write_json(analysis_job_path(tmp_path, "analysis-job-legacy"), legacy)

    job = AnalyzeSymbolJobStore(tmp_path).load("analysis-job-legacy")
    assert job is not None and job.market == "KR"


def test_us_job_cannot_carry_a_kr_candidate_pin(tmp_path) -> None:
    pin = CandidateAnalysisPin(
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-30T00:59:00+00:00",
        bar_revision="bars.scan1",
        current_price=70100.0,
        current_price_asof="2026-07-30T00:59:30+00:00",
    )
    with pytest.raises(AnalyzeSymbolJobError, match="KR"):
        submit_analyze_symbol(
            tmp_path, symbol="AAPL", fallback_name="Apple", actor="desk", market="US",
            request_id="analysis-job-us-pin", requested_at="2026-07-30T01:00:00+00:00",
            candidate_pin=pin,
        )
