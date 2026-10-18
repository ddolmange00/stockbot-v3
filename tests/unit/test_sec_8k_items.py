"""The SEC 8-K item registry and the filing capsule's 8-K gate.

The US disclosure rows were built by the Python producer's ``sec_company_filing.build_sec_disclosures``
until T4.1-B; the Rust assembler builds them now (``company_us/disclosures.rs``, its parity tests hold
the extractor and the metadata-row cases). The capsule's gate here reads the Python reference row
that parity keeps (``rust/stock-analysis/tests/fixtures/company_us/disclosures_python.jsonl``)."""
from __future__ import annotations

import copy
import json
from pathlib import Path

from stockbot.analysis.filing_intelligence import (
    build_filing_capsule,
    build_filing_findings,
)
from stockbot.markets.us.sources.sec_8k_items import SEC_8K_ITEMS, normalize_8k_items

_PYTHON_ROWS = (
    Path(__file__).resolve().parents[2]
    / "rust" / "stock-analysis" / "tests" / "fixtures" / "company_us" / "disclosures_python.jsonl"
)


def _python_row(case: str) -> dict:
    for line in _PYTHON_ROWS.read_text(encoding="utf-8").splitlines():
        doc = json.loads(line)
        if doc["case"] == case:
            return doc["row"]
    raise LookupError(case)


def test_registry_is_the_complete_32_item_contract() -> None:
    assert len(SEC_8K_ITEMS) == 32
    assert {spec.section for spec in SEC_8K_ITEMS.values()} == set(range(1, 10))
    assert {
        code for code, spec in SEC_8K_ITEMS.items() if spec.deterministic_block
    } == {"1.03", "3.01", "4.02"}
    assert normalize_8k_items("Item 1.5, 4.02; 12.34") == ("1.05", "4.02", "12.34")


def test_capsule_hard_gate_is_recent_and_surfaces_unknown_items() -> None:
    meta = _python_row("meta")  # an 8-K with items 3.01 and 9.01, metadata only, filed 2026-10-01
    row = copy.deepcopy(meta)
    row["filing_items"] = [*row["filing_items"], "12.34"]
    row["findings"].append({**row["findings"][-1], "finding_id": "F-000123-unknown",
                            "category": "sec_8k_unknown_item", "filing_item": "12.34"})  # fmt: skip
    capsule = build_filing_capsule([row], as_of="2026-10-12T00:00:00+00:00")

    gate = capsule["deterministic_gate"]
    assert gate["hard_block"] is True
    assert gate["reasons"] == ["SEC_8K_ITEM_3.01"]
    assert gate["unknown_items"] == ["12.34"]
    assert capsule["filings"][0]["filing_items"] == ["3.01", "9.01", "12.34"]

    stale = build_filing_capsule([row], as_of="2027-03-15T00:00:00+00:00")["deterministic_gate"]
    assert stale["hard_block"] is False
    assert stale["stale_reasons"] == ["SEC_8K_ITEM_3.01"]


def test_sector_specific_rules_change_actual_extraction_not_only_lenses() -> None:
    sentence = (
        "Annual recurring revenue grew while net retention remained stable and deferred "
        "revenue increased during the reported period."
    )

    software = build_filing_findings(
        sentence, receipt_no="0000000001-26-000001", sector="Technology", industry="Software",
    )
    general = build_filing_findings(
        sentence, receipt_no="0000000001-26-000001", sector="Diversified", industry="Other",
    )

    assert any(finding.category == "operating_metrics" for finding in software)
    assert general == ()
