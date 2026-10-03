from __future__ import annotations

import hashlib
from dataclasses import replace

import pytest

from stockbot.markets.us.sources.sec_research import (
    build_segment_component,
    extract_segment_records,
)
from stockbot.markets.us.sources.sec_submissions import SecFiling
from stockbot.shared.contracts.us_research import UsResearchRecord


def test_inline_xbrl_segment_fact_requires_explicit_member() -> None:
    filing = SecFiling(
        accession_number="0001-26-000001", filed_date="2026-05-01",
        accepted_at="2026-05-01T12:00:00+00:00", report_date="2026-03-31", form="10-Q",
        primary_document="x.htm", items=(),
        archive_url="https://www.sec.gov/Archives/edgar/data/1/x.htm",
    )
    document = b"""
      <html xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:xbrldi="http://xbrl.org/2006/xbrldi"
            xmlns:ix="http://www.xbrl.org/2013/inlineXBRL" xmlns:iso4217="http://www.xbrl.org/2003/iso4217"
            xmlns:ixt="http://www.xbrl.org/inlineXBRL/transformation/2022-02-16"><body>
      <xbrli:unit id="USD"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
      <xbrli:context id="C1"><xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-03-31</xbrli:endDate></xbrli:period>
      <xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">0000000001</xbrli:identifier></xbrli:entity>
      <xbrli:scenario><xbrldi:explicitMember dimension="aapl:ProductAxis">aapl:IPhoneMember</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="C1" unitRef="USD" scale="6" format="ixt:num-dot-decimal">10,000</ix:nonFraction>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="NO_DIM" unitRef="USD">20</ix:nonFraction>
      </body></html>
    """
    rows = extract_segment_records(document, filing)
    assert len(rows) == 1
    assert rows[0].title == "aapl:IPhoneMember"
    assert next(m.value for m in rows[0].metrics if m.key == "value") == 10_000_000_000


def _filing():
    return SecFiling(accession_number="0000000001-26-000001", filed_date="2026-05-01",
        accepted_at="2026-05-01T12:00:00+00:00", report_date="2026-03-31", form="10-Q",
        primary_document="x.htm", items=(), archive_url="https://www.sec.gov/Archives/edgar/data/1/x.htm")


def _document(facts: str, *, unit: str | None = "iso4217:USD", entity: str = "0000000001"):
    unit_xml = f'<xbrli:unit id="currency"><xbrli:measure>{unit}</xbrli:measure></xbrli:unit>' if unit else ''
    return f'''<html xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:xbrldi="http://xbrl.org/2006/xbrldi"
        xmlns:ix="http://www.xbrl.org/2013/inlineXBRL" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
        xmlns:iso4217="http://www.xbrl.org/2003/iso4217"
        xmlns:ixt="http://www.xbrl.org/inlineXBRL/transformation/2022-02-16">
        <body>{unit_xml}<xbrli:context id="C1">
        <xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">{entity}</xbrli:identifier></xbrli:entity>
        <xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-03-31</xbrli:endDate></xbrli:period>
        <xbrli:scenario><xbrldi:explicitMember dimension="test:GeographyAxis">country:US</xbrldi:explicitMember>
        <xbrldi:explicitMember dimension="test:ProductAxis">test:WidgetMember</xbrldi:explicitMember></xbrli:scenario>
        </xbrli:context>{facts}</body></html>'''.encode()


def _fact(text="123.45", **attributes):
    attrs = {"name": "us-gaap:Revenue", "contextRef": "C1", "unitRef": "currency", **attributes}
    return '<ix:nonFraction ' + ' '.join(f'{key}="{value}"' for key, value in attrs.items()) + f'>{text}</ix:nonFraction>'


def test_dimension_evidence_preserves_raw_input_units_pairs_document_and_round_trip():
    document = _document(_fact("1.234,56", format="ixt:num-comma-decimal", scale="3", sign="-", id="F1", decimals="-3"), unit="iso4217:EUR")
    [row] = extract_segment_records(document, _filing())
    assert row.xbrl_evidence.value_status == "OBSERVED"
    assert row.xbrl_evidence.dimensions == (("test:GeographyAxis", "country:US"), ("test:ProductAxis", "test:WidgetMember"))
    assert row.xbrl_evidence.raw_text == "1.234,56" and row.xbrl_evidence.unit_ref == "currency"
    assert row.xbrl_evidence.document_sha256 == hashlib.sha256(document).hexdigest()
    value = next(item for item in row.metrics if item.key == "value")
    assert value.value == -1_234_560 and value.unit == "EUR"
    assert UsResearchRecord.from_dict(row.to_dict()) == row
    assert row.to_dict()["xbrl_evidence"]["document_capture_status"] == "NOT_PROVIDED_BY_BYTES_LOADER"


@pytest.mark.parametrize(("text", "attrs", "unit", "entity", "reason"), [
    ("1,234.56", {}, "iso4217:USD", "1", "INVALID_DECIMAL_WITHOUT_TRANSFORMATION"),
    ("1.234,56", {"format": "ixt:num-dot-decimal"}, "iso4217:USD", "1", "INVALID_TRANSFORMED_NUMBER"),
    ("1", {"format": "custom:guess"}, "iso4217:USD", "1", "UNSUPPORTED_TRANSFORMATION"),
    ("0", {"xsi:nil": "true"}, "iso4217:USD", "1", "NIL_FACT"),
    ("1", {"scale": "9999"}, "iso4217:USD", "1", "NONFINITE_OR_UNDERFLOW_NUMBER"),
    ("1", {"scale": "-9999"}, "iso4217:USD", "1", "NONFINITE_OR_UNDERFLOW_NUMBER"),
    ("1", {"sign": "+"}, "iso4217:USD", "1", "INVALID_SCALE_OR_SIGN"),
    ("1", {"scale": ""}, "iso4217:USD", "1", "INVALID_SCALE_OR_SIGN"),
    ("1", {"format": ""}, "iso4217:USD", "1", "INVALID_EMPTY_TRANSFORMATION_ATTRIBUTE"),
    ("1", {}, None, "1", "UNRESOLVED_OR_COMPOUND_UNIT"),
    ("1", {}, "iso4217:USD", "2", "CONTEXT_ENTITY_NOT_VERIFIED"),
])
def test_unknown_or_invalid_quantity_is_not_a_usable_zero(text, attrs, unit, entity, reason):
    [row] = extract_segment_records(_document(_fact(text, **attrs), unit=unit, entity=entity), _filing())
    assert row.xbrl_evidence.value_status == "NOT_READY"
    assert row.xbrl_evidence.exclusion_reason == reason
    assert row.xbrl_evidence.raw_text == text
    if "scale" in attrs:
        assert row.xbrl_evidence.scale == attrs["scale"]
    if "format" in attrs:
        assert row.xbrl_evidence.format == attrs["format"]
    assert not any(item.key == "value" for item in row.metrics)
    assert UsResearchRecord.from_dict(row.to_dict()) == row


def test_equal_values_in_different_currencies_and_axes_are_not_deduplicated():
    document = _document(_fact("0"))
    extra_context = '<xbrli:context id="C2"><xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">1</xbrli:identifier></xbrli:entity><xbrli:period><xbrli:instant>2026-03-31</xbrli:instant></xbrli:period><xbrli:scenario><xbrldi:explicitMember dimension="test:CustomerAxis">country:US</xbrldi:explicitMember></xbrli:scenario></xbrli:context>'
    document = document.replace(b'</body>', ('<xbrli:unit id="euro"><xbrli:measure>iso4217:EUR</xbrli:measure></xbrli:unit>' + extra_context + _fact("0", unitRef="euro") + _fact("0", contextRef="C2") + '</body>').encode())
    rows = extract_segment_records(document, _filing())
    assert len(rows) == 3 and len({row.record_id for row in rows}) == 3
    assert [next(m.unit for m in row.metrics if m.key == "value") for row in rows] == ["USD", "EUR", "USD"]
    assert all(row.xbrl_evidence.value_status == "OBSERVED" for row in rows)


def test_nested_inline_facts_and_excluded_footnote_text_keep_both_source_locations():
    document = _document(_fact('1<ix:exclude>note</ix:exclude>' + _fact('2', name="test:Sales"), name="us-gaap:Revenue"))
    rows = extract_segment_records(document, _filing())
    assert [row.xbrl_evidence.raw_text for row in rows] == ["12", "2"]
    assert len({row.xbrl_evidence.locator for row in rows}) == 2


def test_segment_component_reports_source_failure_and_covers_successful_documents_only():
    first = _filing()
    second = replace(first, accession_number="0000000001-26-000002", archive_url=first.archive_url + "missing")

    class Submissions:
        def fetch_filings(self, *_args, **_kwargs):
            return (first, second)

    def fetch(url):
        if url == second.archive_url:
            raise OSError("fixture source unavailable")
        return _document(_fact())

    component = build_segment_component(Submissions(), cik=1, pit_cutoff="2026-05-02T00:00:00Z", fetch_bytes=fetch)
    assert component.health == "LIVE" and component.coverage == .25
    assert "실패 1/2" in component.blank_reason and len(component.records) == 1

    def unavailable(_url):
        raise OSError("fixture all unavailable")

    broken = build_segment_component(Submissions(), cik=1, pit_cutoff="2026-05-02T00:00:00Z", fetch_bytes=unavailable)
    assert broken.health == "BROKEN" and broken.coverage == 0 and broken.records == ()


def test_research_projection_and_budget_tightening_keep_the_source_evidence():
    from stockbot.analysis.company_research_advisor import (
        _project_us_research,
        _tighten_optional_section,
    )

    [row] = extract_segment_records(_document(_fact()), _filing())
    projected = _project_us_research({"components": [{"key": "segment_facts", "records": [row.to_dict()]}]})
    assert projected["components"][0]["records"][0]["xbrl_evidence"] == row.xbrl_evidence.to_dict()
    tightened = _tighten_optional_section("official_us_research", projected)
    assert tightened["components"][0]["records"][0]["xbrl_evidence"] == row.xbrl_evidence.to_dict()

    full = {"components": [{"key": "segment_facts", "records": [row.to_dict()] * 8}]}
    projected = _project_us_research(full)
    tightened = _tighten_optional_section("official_us_research", projected)
    assert tightened["components"][0]["records_coverage"]["total_rows"] == 8
    assert tightened["components"][0]["records_coverage"]["omitted_rows"] == 7
    projected["components"][0]["records"][0]["xbrl_evidence"]["decoded_value"] = 1
    assert full["components"][0]["records"][0]["xbrl_evidence"]["decoded_value"] == row.xbrl_evidence.decoded_value


@pytest.mark.parametrize("change", ["amount", "unit", "namespace", "period", "period_start"])
def test_source_evidence_rejects_inconsistent_display_or_context(change):
    [row] = extract_segment_records(_document(_fact()), _filing())
    raw = row.to_dict()
    if change == "amount":
        next(m for m in raw["metrics"] if m["key"] == "value")["value"] += 1
    elif change == "unit":
        next(m for m in raw["metrics"] if m["key"] == "value")["unit"] = "EUR"
    elif change == "namespace":
        raw["xbrl_evidence"]["unit_measures"] = ["{https://unknown.invalid}USD"]
    elif change == "period":
        raw["period"] = "2026-02-28"
    else:
        next(m for m in raw["metrics"] if m["key"] == "period_start")["value"] = "2025-01-01"
    with pytest.raises(ValueError):
        UsResearchRecord.from_dict(raw)


@pytest.mark.parametrize(("version", "format_name", "text", "expected"), [
    ("2015-02-26", "numdotdecimal", "1,234.56", 1234.56),
    ("2015-02-26", "numdotdecimal", "1,23.56", None),
    ("2015-02-26", "numcommadecimal", "1.234,56", 1234.56),
    ("2015-02-26", "numcommadecimal", ",5", None),
    ("2022-02-16", "num-dot-decimal", ".5", .5),
    ("2022-02-16", "num-comma-decimal", ",5", .5),
    ("2022-02-16", "num-dot-decimal", "1,2.3", 12.3),
    ("2022-02-16", "num-dot-decimal", "1\t234.5\n6", 1234.56),
])
def test_registry_versions_keep_their_own_lexical_rules(version, format_name, text, expected):
    from stockbot.markets.us.sources.inline_xbrl_numbers import decode_inline_number

    value, reason = decode_inline_number(text, scale="0", sign="", format_name=f"ixt:{format_name}",
        namespaces={"ixt": f"http://www.xbrl.org/inlineXBRL/transformation/{version}"})
    assert value == expected
    assert (reason is None) == (expected is not None)


def _dimension_analysis():
    from stockbot.shared.contracts.company_analysis import (
        CompanyAnalysis,
        CompanyIdentity,
    )
    from stockbot.shared.contracts.instrument_evidence import (
        EvidenceHealth,
        InstrumentEvidence,
        SourceEvidence,
    )
    from stockbot.shared.contracts.us_research import UsResearchComponent, UsResearchSnapshot

    [row] = extract_segment_records(_document(_fact()), _filing())
    cutoff = "2026-05-02T00:00:00Z"
    component = UsResearchComponent(key="segment_facts", label="fixture dimensions", source="SEC inline XBRL",
        cadence="quarterly", health="LIVE", as_of=cutoff, revision="component-v2", records=(row,))
    snapshot = UsResearchSnapshot(observed_at=cutoff, source_revision="snapshot-v2", components=(component,))
    evidence = InstrumentEvidence(evidence_set_id="fixture-evidence", symbol="FIX", market="US", pit_cutoff=cutoff,
        sections=(SourceEvidence(source="fixture", section="us_research", revision=snapshot.source_revision,
            member_revisions=(component.revision,), as_of=cutoff, health=EvidenceHealth.LIVE),))
    return CompanyAnalysis(analysis_id="analysis-dimension-fixture", revision="fixture-v2", pit_cutoff=cutoff,
        evidence=evidence, identity=CompanyIdentity(symbol="FIX", market="US", name="fixture"), us_research=snapshot)


@pytest.mark.parametrize(("change", "reason"), [
    ("namespace", "UNVERIFIED_XBRL_TAG_NAMESPACE"),
    ("mixed_period", "MIXED_PERIOD_CONTEXT"),
    ("duplicate_period", "DUPLICATE_CONTEXT_FIELDS"),
    ("typed_dimension", "UNSUPPORTED_TYPED_DIMENSION"),
])
def test_ambiguous_xbrl_structure_keeps_raw_evidence_and_excludes_the_value(change, reason):
    body = _document(_fact())
    if change == "namespace":
        body = body.replace(b'xmlns:ix="http://www.xbrl.org/2013/inlineXBRL"', b'xmlns:ix="https://unknown.invalid"')
    elif change == "typed_dimension":
        body = body.replace(b'</xbrli:scenario>', b'<xbrldi:typedMember dimension="test:OtherAxis"><test:Value>other</test:Value></xbrldi:typedMember></xbrli:scenario>')
    else:
        extra = b'<xbrli:instant>2026-03-31</xbrli:instant>' if change == "mixed_period" else b'<xbrli:startDate>2026-01-01</xbrli:startDate>'
        body = body.replace(b'</xbrli:period>', extra + b'</xbrli:period>')
    [row] = extract_segment_records(body, _filing())
    assert row.xbrl_evidence.exclusion_reason == reason
    assert row.xbrl_evidence.raw_text == "123.45"
    assert not any(metric.key == "value" for metric in row.metrics)


def test_source_revision_changes_with_acceptance_metadata_even_when_body_is_identical():
    class Source:
        filing = _filing()

        def fetch_filings(self, *_args, **_kwargs):
            return (self.filing,)

    source = Source()
    first = build_segment_component(source, cik=1, pit_cutoff="2026-05-02T00:00:00Z", fetch_bytes=lambda _url: _document(_fact()))
    source.filing = replace(source.filing, accepted_at="2026-05-01T12:01:00+00:00")
    second = build_segment_component(source, cik=1, pit_cutoff="2026-05-02T00:00:00Z", fetch_bytes=lambda _url: _document(_fact()))
    assert first.records[0].xbrl_evidence.document_sha256 == second.records[0].xbrl_evidence.document_sha256
    assert first.revision != second.revision
