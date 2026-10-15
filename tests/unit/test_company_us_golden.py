"""The Rust US company analysis document (``stock_analysis::company_us``) against the Python contract.

The golden ``rust/stock-analysis/tests/fixtures/company_us/AAPL.json`` is written by the Rust test
``company_us_golden`` (``STOCK_ANALYSIS_UPDATE_GOLDEN=company_us``) from a fixed draft of every section the
assembler fills. Here: the Python contract parses it (every shape, pin and cross-check of
``CompanyAnalysis.__post_init__``), and the Python rules recompute its ``analysis_id`` and
``evidence_set_id`` from its own content — so the Rust document is what the Python producer would have
stored for the same facts, byte-level digests included.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.shared.contracts.company_analysis import parse_company_analysis

GOLDEN = (
    Path(__file__).resolve().parents[2]
    / "rust" / "stock-analysis" / "tests" / "fixtures" / "company_us" / "AAPL.json"
)


def _raw() -> dict:
    return json.loads(GOLDEN.read_text(encoding="utf-8"))


def test_the_rust_document_parses_under_the_python_contract() -> None:
    raw = _raw()
    analysis = parse_company_analysis(raw)
    assert analysis.identity.symbol == "AAPL" and analysis.identity.market == "US"
    assert analysis.institutional_ownership is not None
    assert analysis.short_interest is not None and analysis.short_flow is not None
    assert analysis.us_research is not None
    assert analysis.piotroski is not None
    assert analysis.valuation is None
    # The stored text is the Python store's (`json_document_text`): indent 2, non-ASCII kept, a new line.
    assert GOLDEN.read_text(encoding="utf-8") == json.dumps(raw, ensure_ascii=False, indent=2) + "\n"


def test_the_digests_are_the_python_rules() -> None:
    raw = _raw()
    content = {key: value for key, value in raw.items()
               if key not in {"schema_version", "analysis_id", "reprocessing"}}
    assert content_analysis_id(content) == raw["analysis_id"]
    evidence = raw["evidence"]
    encoded = json.dumps(
        {"symbol": evidence["symbol"], "market": evidence["market"],
         "pit_cutoff": evidence["pit_cutoff"], "sections": evidence["sections"]},
        sort_keys=True, ensure_ascii=False, separators=(",", ":"),
    ).encode("utf-8")
    assert evidence["evidence_set_id"] == "evidence_" + hashlib.sha256(encoded).hexdigest()[:24]
