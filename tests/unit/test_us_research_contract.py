from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    CompanyIdentity,
    parse_company_analysis,
)
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    InstrumentEvidence,
    SourceEvidence,
)
from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchContractError,
    UsResearchMetric,
    UsResearchRecord,
    UsResearchSnapshot,
    UsResearchStoppedSource,
)


def _component(key: str = "capital_quality") -> UsResearchComponent:
    return UsResearchComponent(
        key=key, label="자본배분", source="SEC", cadence="quarterly", health="LIVE",
        as_of="2026-08-13T00:00:00+00:00", revision="rev-1",
        records=(UsResearchRecord(
            record_id="row-1", kind="ANNUAL", title="FY2025", period="2025-12-31",
            source_url="https://www.sec.gov/example",
            metrics=(UsResearchMetric("cash_conversion", "현금전환", 120.5, "%"),),
        ),), coverage=1.0,
    )


def test_us_research_snapshot_round_trip() -> None:
    snapshot = UsResearchSnapshot(
        observed_at=datetime(2026, 8, 13, tzinfo=UTC).isoformat(),
        source_revision="research-rev", components=(_component(),),
    )
    assert UsResearchSnapshot.from_dict(snapshot.to_dict()) == snapshot


def test_unusable_component_cannot_carry_records() -> None:
    row = _component().records[0]
    with pytest.raises(UsResearchContractError, match="cannot contain records"):
        UsResearchComponent(
            key="capital_quality", label="x", source="x", cadence="x",
            health="UNSUPPORTED", as_of=None, revision=None, records=(row,),
            blank_reason="not available",
        )


def test_company_analysis_pins_and_round_trips_us_research() -> None:
    snapshot = UsResearchSnapshot(
        observed_at="2026-08-13T00:00:00+00:00", source_revision="research-rev",
        components=(_component(),),
    )
    evidence = InstrumentEvidence(
        evidence_set_id="evidence-1", symbol="AAPL", market="US",
        pit_cutoff="2026-08-13T00:00:00+00:00",
        sections=(SourceEvidence(
            source="official-bundle", section="us_research", revision="research-rev",
            member_revisions=("rev-1",),
            as_of="2026-08-13T00:00:00+00:00", health=EvidenceHealth.LIVE,
        ),),
    )
    analysis = CompanyAnalysis(
        analysis_id="analysis-1", revision="v1", pit_cutoff=evidence.pit_cutoff,
        evidence=evidence, identity=CompanyIdentity(symbol="AAPL", market="US", name="Apple"),
        us_research=snapshot,
    )
    assert parse_company_analysis(analysis.to_dict()).us_research == snapshot


def test_stopped_sources_are_the_parts_of_the_blank_reason() -> None:
    """``stopped_sources`` (T4.1-B 2026-10-18): optional — absent from ``to_dict`` when empty, so
    every component without one keeps its shape — and each entry is one ``"; "`` part of the
    sentence (``"<code>: <text>"``), the structure a reader takes instead of splitting it."""
    stop = UsResearchStoppedSource("usaspending", "USASPENDING_TERMS_STOPPED", "읽지 않음")
    component = UsResearchComponent(
        key="sector_official", label="섹터 공식 데이터", source="ClinicalTrials.gov + openFDA",
        cadence="weekly", health="UNSUPPORTED", as_of=None, revision=None,
        blank_reason="ClinicalTrials.gov:HTTP_403; USASPENDING_TERMS_STOPPED: 읽지 않음",
        stopped_sources=(stop,),
    )
    raw = component.to_dict()
    assert raw["stopped_sources"] == [
        {"source": "usaspending", "code": "USASPENDING_TERMS_STOPPED", "text": "읽지 않음"}
    ]
    assert UsResearchComponent.from_dict(raw) == component
    assert "stopped_sources" not in _component().to_dict()
    assert UsResearchComponent.from_dict(_component().to_dict()).stopped_sources == ()
    with pytest.raises(UsResearchContractError, match="stated in blank_reason"):
        UsResearchComponent.from_dict({**raw, "blank_reason": "ClinicalTrials.gov:HTTP_403"})
    with pytest.raises(UsResearchContractError, match="must be unique"):
        UsResearchComponent.from_dict({**raw, "stopped_sources": raw["stopped_sources"] * 2})
    with pytest.raises(UsResearchContractError, match="must be an array"):
        UsResearchComponent.from_dict({**raw, "stopped_sources": None})
