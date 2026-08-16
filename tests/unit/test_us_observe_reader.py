from __future__ import annotations

from datetime import UTC, datetime

from trade.shared.contracts.candidate_schema import DataQuality
from trade.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    RejectEvidence,
    ScanRunEvidence,
    SourceEvidence,
)

from dashboard.us_observe_reader import UsObserveReader
from us_trade.observe.us_candidate_writer import write_us_candidate_file

_OK = DataQuality(status="OK", provider="yfinance", stale_symbols=())


def test_reader_rejects_wrong_schema_instead_of_projecting_it_live(tmp_path) -> None:
    path = tmp_path / "US_CLOSE_2026-08-05.json"
    path.write_text('{"schema_version":"wrong","candidates":[]}', encoding="utf-8")
    state = UsObserveReader(tmp_path).state(
        now=datetime(2026, 8, 5, 23, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["error"] and "계약" in state["error"]


def test_reader_does_not_expose_expired_candidate_as_available(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    state = UsObserveReader(tmp_path).state(
        # CLOSE 후보는 다음 거래일(2026-08-06) 20:00 ET까지 유효하다. 그 경계를 지난 21:00 ET.
        now=datetime(2026, 8, 7, 1, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["expired"] is True
    assert "만료" in state["blank_reason"]


def _stamped_evidence(run_id: str) -> ScanRunEvidence:
    stamp = "2026-08-05T20:30:00+00:00"
    return ScanRunEvidence(
        scan_run_id=run_id,
        market="US",
        scan_profile="us_scan_v1",
        pit_cutoff=stamp,
        started_at=stamp,
        completed_at=stamp,
        generator_revision="git:test",
        universe_count=6164,
        filtered_count=2570,
        scout_count=1175,
        candidate_count=0,
        providers=(SourceEvidence(
            source="yfinance", revision="bars:yfinance:2026-08-05", as_of=stamp,
            health=EvidenceHealth.STALE, coverage=0.96,
            blank_reason="partial bar coverage: stale=196 missing_bars=4 failed_batches=0",
        ),),
        rejects=(RejectEvidence(stage="DATA_QUALITY", reason_code="STALE", count=196),),
    )


def test_reader_passes_scan_funnel_evidence_through_untouched(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=_OK, run_id="us-run-1",
        scan_run_evidence=_stamped_evidence("us-run-1"),
    )
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))

    assert state["scan_evidence_status"] == "VALID"
    assert state["scan_evidence_error"] is None
    evidence = state["scan_run_evidence"]
    # 국장 스트립이 읽는 키와 동일 계약 — 재계산·재이름 없이 그대로 통과한다.
    assert evidence["universe_count"] == 6164
    assert evidence["filtered_count"] == 2570
    assert evidence["scout_count"] == 1175
    assert evidence["candidate_count"] == 0
    assert evidence["scan_run_id"] == state["provenance"]["run_id"] == "us-run-1"
    assert evidence["providers"][0]["health"] == "STALE"
    assert evidence["providers"][0]["coverage"] == 0.96
    assert evidence["rejects"][0] == {
        "stage": "DATA_QUALITY", "reason_code": "STALE", "count": 196,
    }


def test_old_file_without_evidence_stays_readable_as_unsupported(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=_OK,
    )
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))

    assert state["scan_run_evidence"] is None
    assert state["scan_evidence_status"] == "UNSUPPORTED"   # 없음을 0 으로 위장하지 않는다
    assert state["error"] is None


def test_offline_state_declares_evidence_unsupported(tmp_path) -> None:
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))
    assert state["available"] is False
    assert state["scan_run_evidence"] is None
    assert state["scan_evidence_status"] == "UNSUPPORTED"
