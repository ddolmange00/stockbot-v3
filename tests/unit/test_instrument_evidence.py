from __future__ import annotations

import json

import pytest

from stockbot.shared.contracts.company_analysis import SupplySnapshot
from stockbot.shared.contracts.instrument_evidence import (
    CandidateEvidence,
    EvidenceContractError,
    EvidenceHealth,
    InstrumentEvidence,
    RejectEvidence,
    ScanRunEvidence,
    SourceEvidence,
    parse_candidate_evidence,
    parse_instrument_evidence,
    parse_scan_run_evidence,
)


def _source() -> SourceEvidence:
    return SourceEvidence(
        source="krx_universe",
        revision="krx:2026-07-30",
        as_of="2026-07-30T06:20:00+00:00",
        health=EvidenceHealth.LIVE,
        coverage=0.997,
        latency_ms=842,
    )


def test_scan_run_evidence_json_round_trip_preserves_identity_and_receipts() -> None:
    evidence = ScanRunEvidence(
        scan_run_id="scan-20260730-001",
        market="KR",
        scan_profile="premarket_daily",
        pit_cutoff="2026-07-30T06:20:00+00:00",
        started_at="2026-07-30T06:20:01+00:00",
        completed_at="2026-07-30T06:20:12+00:00",
        generator_revision="git:abc123",
        universe_count=2801,
        filtered_count=412,
        scout_count=95,
        candidate_count=20,
        providers=(_source(),),
        rejects=(RejectEvidence(stage="SCOUT_SCORE", reason_code="BELOW_FLOOR", count=317),),
    )

    payload = json.loads(json.dumps(evidence.to_dict()))

    assert parse_scan_run_evidence(payload) == evidence
    assert payload["scan_run_id"] == "scan-20260730-001"
    assert payload["providers"][0]["health"] == "LIVE"


def test_candidate_evidence_round_trip_keeps_selection_rank_distinct_from_display_rank() -> None:
    evidence = CandidateEvidence(
        candidate_id="scan-20260730-001:005930",
        scan_run_id="scan-20260730-001",
        symbol="005930",
        market="KR",
        selection_rank=3,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff="2026-07-30T06:20:00+00:00",
        feature_revision="features:v7",
        bar_revision="krx:005930:2026-07-29",
        fundamentals_revision="dart-fs:005930:2026Q1",
        disclosure_revision="dart-disc:005930:2026-07-30T05:00Z",
        supply_snapshot=SupplySnapshot(
            data_date="2026-07-29",
            observed_at="2026-07-30T06:19:00+00:00",
            source_unit="KIS_TR_PBMN",
            source_revision="candidate-supply:1",
            foreign_net_buy=10.0,
        ).to_dict(),
        missing_capabilities=("minute_bars",),
        rejects=(RejectEvidence(stage="DISCLOSURE", reason_code="PROVIDER_TIMEOUT", count=1),),
    )

    assert parse_candidate_evidence(evidence.to_dict()) == evidence
    assert evidence.selection_rank == 3
    assert evidence.display_rank == 1


def test_instrument_evidence_keeps_healthy_section_when_another_section_is_broken() -> None:
    evidence = InstrumentEvidence(
        evidence_set_id="005930:20260730:rev1",
        symbol="005930",
        market="KR",
        pit_cutoff="2026-07-30T06:20:00+00:00",
        sections=(
            SourceEvidence(
                section="price_bars",
                source="kis_daily_price",
                revision="bars:005930:2026-07-29",
                as_of="2026-07-29T06:30:00+00:00",
                health=EvidenceHealth.LIVE,
                coverage=1.0,
            ),
            SourceEvidence(
                section="fundamentals",
                source="dart_financials",
                revision=None,
                as_of=None,
                health=EvidenceHealth.BROKEN,
                blank_reason="provider timeout",
                error_code="TIMEOUT",
            ),
        ),
    )

    parsed = parse_instrument_evidence(evidence.to_dict())

    assert parsed == evidence
    assert parsed.section("price_bars").health is EvidenceHealth.LIVE
    assert parsed.section("fundamentals").health is EvidenceHealth.BROKEN


def test_source_manifest_round_trip_pins_multiple_report_revisions() -> None:
    source = SourceEvidence(
        section="fundamentals",
        source="kis_fundamentals",
        revision="kis:005930:manifest-20260730",
        member_revisions=("kis:005930:202512", "kis:005930:202412"),
        as_of="2026-07-30T06:20:00+00:00",
        health=EvidenceHealth.LIVE,
        coverage=0.76,
    )

    assert SourceEvidence.from_dict(source.to_dict()) == source

    with pytest.raises(EvidenceContractError, match="manifest revision"):
        SourceEvidence(
            section="fundamentals", source="kis_fundamentals", revision=None,
            member_revisions=("kis:005930:202512",), as_of=None,
            health=EvidenceHealth.BROKEN, blank_reason="failed",
        )


def test_empty_source_round_trip_requires_an_explicit_reason() -> None:
    source = SourceEvidence(
        section="consensus", source="kis_consensus", revision=None, as_of=None,
        health=EvidenceHealth.EMPTY, blank_reason="최근 1년 조회 결과 데이터 없음",
    )

    assert SourceEvidence.from_dict(source.to_dict()) == source

    with pytest.raises(EvidenceContractError, match="requires blank_reason"):
        SourceEvidence(
            section="consensus", source="kis_consensus", revision=None, as_of=None,
            health=EvidenceHealth.EMPTY,
        )


@pytest.mark.parametrize(
    ("field", "value"),
    (("universe_count", -1), ("filtered_count", 101)),
)
def test_scan_run_evidence_rejects_impossible_funnel_counts(field: str, value: int) -> None:
    values = {
        "scan_run_id": "scan-1",
        "market": "KR",
        "scan_profile": "close_daily",
        "pit_cutoff": "2026-07-30T06:20:00+00:00",
        "started_at": "2026-07-30T06:20:01+00:00",
        "completed_at": "2026-07-30T06:20:12+00:00",
        "generator_revision": "git:abc123",
        "universe_count": 100,
        "filtered_count": 90,
        "scout_count": 80,
        "candidate_count": 20,
    }
    values[field] = value

    with pytest.raises(EvidenceContractError):
        ScanRunEvidence(**values)
