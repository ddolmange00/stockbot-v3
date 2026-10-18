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

import math

from stockbot.analysis.build_company_analysis import (
    compute_drawdown_from_high,
    content_analysis_id,
    derive_technicals,
)
from stockbot.analysis.daily_analysis_basis import verify_completed_daily_derivation
from stockbot.shared.contracts.chart_series import parse_chart_series
from stockbot.shared.contracts.company_analysis import parse_company_analysis

FIXTURES = Path(__file__).resolve().parents[2] / "rust" / "stock-analysis" / "tests" / "fixtures" / "company_us"
GOLDEN = FIXTURES / "AAPL.json"


def _raw() -> dict:
    return json.loads(GOLDEN.read_text(encoding="utf-8"))


def _fixture(name: str) -> dict:
    return json.loads((FIXTURES / name).read_text(encoding="utf-8"))


def _same(left: object, right: object, path: str = "") -> None:
    """Equal, floats within 1e-12 relative (the Rust kernels keep Python's operation order; a last-bit
    difference of a libm call is not a different formula)."""
    if isinstance(left, float) or isinstance(right, float):
        assert isinstance(left, (int, float)) and isinstance(right, (int, float)), path
        assert math.isclose(left, right, rel_tol=1e-12, abs_tol=0.0), (path, left, right)
    elif isinstance(left, dict):
        assert isinstance(right, dict) and list(left) == list(right), path
        for key in left:
            _same(left[key], right[key], f"{path}.{key}")
    elif isinstance(left, list):
        assert isinstance(right, list) and len(left) == len(right), path
        for i, (a, b) in enumerate(zip(left, right)):
            _same(a, b, f"{path}[{i}]")
    else:
        assert left == right, (path, left, right)


def test_the_rust_document_parses_under_the_python_contract() -> None:
    raw = _raw()
    analysis = parse_company_analysis(raw)
    assert analysis.identity.symbol == "AAPL" and analysis.identity.market == "US"
    assert analysis.institutional_ownership is not None
    assert analysis.short_interest is not None and analysis.short_flow is not None
    assert analysis.us_research is not None
    assert analysis.piotroski is not None
    assert analysis.valuation is None
    # T4.1-B sections: Form 4 + 13G + capital observations, an 8-K read with its findings.
    assert analysis.governance is not None
    assert analysis.governance.insider_trades and analysis.governance.major_holders
    assert analysis.governance.repurchase_periods and analysis.governance.dilution_proxies
    assert analysis.disclosures and analysis.disclosures[0].findings
    components = {component.key: component for component in analysis.us_research.components}
    assert components["capital_quality"].records and components["equity_supply"].records
    # segment_facts (T4.1-C's component over the 10-Q fixture document) with its XBRL evidence.
    segments = components["segment_facts"]
    assert segments.health == "LIVE" and segments.records
    assert all(record.xbrl_evidence is not None for record in segments.records)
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


def test_the_pinned_chart_sets_are_the_python_derivation() -> None:
    """The stored sets re-derive under the Python rules: the raw and completed ``bar_set_id``s
    (``_assemble``), the completed membership against the receipt (``verify_completed_daily_derivation``),
    and the snapshot pins."""
    analysis = parse_company_analysis(_raw())
    source = parse_chart_series(_fixture("AAPL.chart_raw.json"))
    completed = parse_chart_series(_fixture("AAPL.chart_completed.json"))
    snapshot = analysis.market_snapshot
    assert snapshot is not None and snapshot.daily_basis is not None
    verify_completed_daily_derivation(source, completed, snapshot.daily_basis)
    assert snapshot.bar_revision == completed.bar_set_id
    assert snapshot.price_status in {"CLOSE", "REFERENCE"} and snapshot.price_as_of == analysis.pit_cutoff
    assert snapshot.completed_close == completed.bars[-1].close
    for name in ("AAPL.chart_raw.json", "AAPL.chart_completed.json"):
        text = (FIXTURES / name).read_text(encoding="utf-8")
        assert text == json.dumps(json.loads(text), ensure_ascii=False, indent=2) + "\n"


def test_the_technicals_are_the_python_chain_over_the_pinned_set() -> None:
    """``derive_technicals`` (the Python chain: indicators, price levels, market risk) over the pinned
    completed set and the benchmark's closes gives the document's technicals; the drawdown likewise."""
    analysis = parse_company_analysis(_raw())
    completed = parse_chart_series(_fixture("AAPL.chart_completed.json"))
    expected = derive_technicals(
        completed,
        analysis.market_snapshot,
        benchmark_label="S&P500(SPY)",
        benchmark_closes=_fixture("AAPL.benchmark.json"),
    )
    assert expected is not None and analysis.technicals is not None
    assert expected.beta is not None and expected.supply_bucket is not None and expected.vp_poc is not None
    _same(analysis.technicals.to_dict(), expected.to_dict(), "technicals")
    assert analysis.derived_metrics is not None and analysis.derived_metrics.drawdown is not None
    _same(
        analysis.derived_metrics.drawdown.to_dict(),
        compute_drawdown_from_high(completed, analysis.market_snapshot.price).to_dict(),
        "drawdown",
    )
