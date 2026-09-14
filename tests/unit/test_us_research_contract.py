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
