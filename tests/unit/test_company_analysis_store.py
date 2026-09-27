from __future__ import annotations

import json
from dataclasses import replace

import pytest

from stockbot.analysis.build_company_analysis import build_company_analysis
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore, document_text
from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError
from stockbot.shared.utils.atomic_json import write_json
from tests.unit.test_company_analysis import _analysis

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "analysis_deep_put"):
    pytest.skip("stockcore without the analysis lake binding", allow_module_level=True)


def _rebuilt(source, **changes):
    fields = {
        "revision": source.revision,
        "evidence": source.evidence,
        "identity": source.identity,
        "business_facts": source.business_facts,
        "financial_periods": source.financial_periods,
        "disclosures": source.disclosures,
        "market_snapshot": source.market_snapshot,
        "news": source.news,
        "missing_capabilities": source.missing_capabilities,
    }
    fields.update(changes)
    return build_company_analysis(**fields)


def test_builder_creates_content_addressed_analysis_and_store_round_trip(tmp_path) -> None:
    source = _analysis()
    built = _rebuilt(source)
    changed = _rebuilt(
        source, business_facts=(replace(source.business_facts[0], text="변경된 검증 문장"),)
    )
    observe = tmp_path / "data" / "observe"
    store = CompanyAnalysisStore(observe)

    saved = store.save(built)

    assert built.analysis_id.startswith("analysis_")
    assert changed.analysis_id != built.analysis_id
    assert saved == built.analysis_id
    assert store.lake_dir == tmp_path / "data" / "lake" / "analysis"
    assert (store.lake_dir / "analysis_deep" / "market=KR").is_dir()
    assert not (observe / "company_analysis").exists(), "no JSON file store"
    assert store.load("KR", "005930") == built


def test_stored_text_is_the_old_files_json(tmp_path) -> None:
    analysis = _analysis()
    store = CompanyAnalysisStore(tmp_path / "observe")
    store.save(analysis)
    legacy = tmp_path / "legacy.json"
    write_json(legacy, analysis.to_dict())

    text = store.load_text("KR", "005930")

    assert text == document_text(analysis)
    # The old file is the same text, with the platform's line ends (text-mode write).
    assert text == legacy.read_bytes().decode("utf-8").replace("\r\n", "\n")


def test_a_reanalysis_is_current_and_the_earlier_revision_stays_by_id(tmp_path) -> None:
    source = _analysis()
    newer = _rebuilt(source, revision=source.revision + "+later")
    newer_doc = newer.to_dict()
    store = CompanyAnalysisStore(tmp_path / "observe")
    store.save(source)
    assert store.save_many([source]) == {"added": 0, "unchanged": 1}, "same id = same row"
    # A later cutoff makes it the current analysis.
    later = dict(newer_doc, pit_cutoff="2099-01-01T00:00:00+00:00")
    stockcore.analysis_deep_put(
        str(store.lake_dir), "KR", [json.dumps(later)], writer="test"
    )

    assert json.loads(store.load_text("KR", "005930"))["pit_cutoff"] == later["pit_cutoff"]
    assert store.load("KR", "005930", analysis_id=source.analysis_id) == source
    assert [item["symbol"] for item in store.index("KR")] == ["005930"]
    assert len(store.texts("KR", all_revisions=True)) == 2


def test_store_catalog_isolates_one_analysis_that_breaks_the_contract(tmp_path) -> None:
    source = _analysis()
    store = CompanyAnalysisStore(tmp_path / "observe")
    store.save(source)
    # Passes the lake's identity checks, not the Python contract.
    stockcore.analysis_deep_put(
        str(store.lake_dir),
        "KR",
        [json.dumps({
            "schema_version": "company_analysis.v1", "analysis_id": "analysis_x",
            "revision": "r", "pit_cutoff": "2026-09-01T00:00:00+00:00",
            "identity": {"market": "KR", "symbol": "000660"},
        })],
        writer="test",
    )

    catalog = store.load_all()

    assert [item.identity.symbol for item in catalog.analyses] == ["005930"]
    assert [label for label, _reason in catalog.errors] == ["KR_000660"]


def test_store_missing_analysis_is_honest_none(tmp_path) -> None:
    store = CompanyAnalysisStore(tmp_path / "observe")
    assert store.load("KR", "005930") is None
    assert store.load_all().analyses == ()
    with pytest.raises(ValueError):
        store.load("JP", "7203")


def test_an_unreadable_lake_is_a_contract_error_not_absence(tmp_path) -> None:
    store = CompanyAnalysisStore(tmp_path / "observe")
    store.save(_analysis())
    partition = next((store.lake_dir / "analysis_deep" / "market=KR").iterdir())
    generation = (partition / "CURRENT").read_text().strip()
    part = next((partition / f"gen-{generation}").glob("*.parquet"))
    data = bytearray(part.read_bytes())
    data[len(data) // 2] ^= 0xFF
    part.write_bytes(bytes(data))

    with pytest.raises(CompanyAnalysisContractError):
        store.load("KR", "005930")
