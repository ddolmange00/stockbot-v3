from __future__ import annotations

from dataclasses import replace

from stockbot.analysis.build_company_analysis import build_company_analysis
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.shared.paths import company_analysis_dir, company_analysis_path
from tests.unit.test_company_analysis import _analysis


def test_builder_creates_content_addressed_analysis_and_store_round_trip(tmp_path) -> None:
    source = _analysis()
    built = build_company_analysis(
        revision=source.revision,
        evidence=source.evidence,
        identity=source.identity,
        business_facts=source.business_facts,
        financial_periods=source.financial_periods,
        disclosures=source.disclosures,
        market_snapshot=source.market_snapshot,
        news=source.news,
        missing_capabilities=source.missing_capabilities,
    )
    changed = build_company_analysis(
        revision=source.revision,
        evidence=source.evidence,
        identity=source.identity,
        business_facts=(replace(source.business_facts[0], text="변경된 검증 문장"),),
        financial_periods=source.financial_periods,
        disclosures=source.disclosures,
        market_snapshot=source.market_snapshot,
        news=source.news,
        missing_capabilities=source.missing_capabilities,
    )
    store = CompanyAnalysisStore(tmp_path)

    saved = store.save(built)

    assert built.analysis_id.startswith("analysis_")
    assert changed.analysis_id != built.analysis_id
    assert saved == company_analysis_path(tmp_path, "KR", "005930")
    assert store.load("KR", "005930") == built


def test_store_catalog_isolates_one_corrupt_analysis_file(tmp_path) -> None:
    source = _analysis()
    store = CompanyAnalysisStore(tmp_path)
    store.save(source)
    bad = company_analysis_dir(tmp_path) / "KR_000660.json"
    bad.write_text("{broken", encoding="utf-8")

    catalog = store.load_all()

    assert [item.identity.symbol for item in catalog.analyses] == ["005930"]
    assert catalog.errors == (("KR_000660.json", "unreadable JSON"),)


def test_store_missing_analysis_is_honest_none(tmp_path) -> None:
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") is None
