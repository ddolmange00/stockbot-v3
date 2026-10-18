"""The Rust KR company analysis document (``stock_analysis::company_kr``) against the Python contract.

The golden ``rust/stock-analysis/tests/fixtures/company_kr/005930.json`` is written by the Rust test
``company_kr_golden`` (``STOCK_ANALYSIS_UPDATE_GOLDEN=company_kr``) from a fixed draft of every section the
KR assembler fills. Here: the Python contract parses it (every shape, pin and cross-check of
``CompanyAnalysis.__post_init__``), the Python rules recompute its ``analysis_id`` and ``evidence_set_id``,
the completed chart set re-derives under ``verify_completed_daily_derivation`` and the technicals and the
drawdown are the Python chain's over the pinned set — so the Rust document is what the Python producer
would have stored for the same facts.
"""
from __future__ import annotations

import hashlib
import json
import math
from pathlib import Path

from stockbot.analysis.build_company_analysis import (
    compute_drawdown_from_high,
    content_analysis_id,
    derive_technicals,
)
from stockbot.analysis.daily_analysis_basis import verify_completed_daily_derivation
from stockbot.shared.contracts.chart_series import parse_chart_series
from stockbot.shared.contracts.company_analysis import parse_company_analysis

FIXTURES = Path(__file__).resolve().parents[2] / "rust" / "stock-analysis" / "tests" / "fixtures" / "company_kr"
GOLDEN = FIXTURES / "005930.json"


def _raw() -> dict:
    return json.loads(GOLDEN.read_text(encoding="utf-8"))


def _fixture(name: str) -> dict:
    return json.loads((FIXTURES / name).read_text(encoding="utf-8"))


def _same(left: object, right: object, path: str = "") -> None:
    """Equal, floats within 1e-12 relative (the Rust kernels keep Python's operation order)."""
    if isinstance(left, float) or isinstance(right, float):
        assert isinstance(left, (int, float)) and isinstance(right, (int, float)), path
        assert math.isclose(left, right, rel_tol=1e-12, abs_tol=0.0), (path, left, right)
    elif isinstance(left, dict):
        assert isinstance(right, dict) and list(left) == list(right), path
        for key in left:
            _same(left[key], right[key], f"{path}.{key}")
    elif isinstance(left, list):
        assert isinstance(right, list) and len(left) == len(right), path
        for i, (a, b) in enumerate(zip(left, right, strict=True)):
            _same(a, b, f"{path}[{i}]")
    else:
        assert left == right, (path, left, right)


def test_the_rust_document_parses_under_the_python_contract() -> None:
    raw = _raw()
    analysis = parse_company_analysis(raw)
    assert analysis.identity.symbol == "005930" and analysis.identity.market == "KR"
    assert [item.section for item in analysis.evidence.sections] == [
        "identity", "business", "fundamentals", "disclosures", "price_bars", "news", "ownership",
        "short", "consensus", "investor_flow", "short_flow", "derived_metrics", "governance",
        "credit_balance",
    ]
    for name in ("supply_snapshot", "short_interest", "consensus", "investor_flow", "short_flow",
                 "derived_metrics", "governance", "credit_balance", "piotroski", "technicals"):
        assert getattr(analysis, name) is not None, name
    assert analysis.institutional_ownership is None and analysis.us_research is None
    # KR disclosures from the lakes (T4.1-KR): the four filings and the audit opinion's own row, the
    # 거래정지 merged with its structured default event, the DRGEM original's contract numbers.
    assert len(analysis.disclosures) == 5
    by_receipt = {fact.receipt_no: fact for fact in analysis.disclosures}
    assert by_receipt["20260810000010"].risk_level == "CRITICAL"
    assert "+dart:structured:dfOcr:" in by_receipt["20260810000010"].source_revision
    assert by_receipt["20260812000012"].document_status == "PARSED"
    assert "metric:supply_contract" in by_receipt["20260812000012"].filing_items
    assert by_receipt["20260803000003"].document_status == "METADATA_ONLY"
    assert by_receipt["20260814000014"].document_status == "FETCH_FAILED"
    assert by_receipt["20260310000784"].document_status == "STRUCTURED"
    # KR news by content (정민님 2026-10-18 저녁 ②): no article in the document, the headline tone counts.
    assert analysis.news == ()
    assert analysis.news_activity is not None
    assert analysis.news_activity.tone == "BAD"
    assert (analysis.news_activity.recent_good, analysis.news_activity.recent_bad) == (1, 2)
    assert [item.tone for item in analysis.news_activity.items][:3] == ["BAD", "BAD", "GOOD"]
    # The base window inside the 20 held days (G2-T4 2026-10-19: no count kept past an item's 21 days).
    assert analysis.news_activity.base_days == 15
    assert (analysis.news_activity.base_good, analysis.news_activity.base_neutral) == (15, 15)
    assert analysis.news_activity.sources == ("company_news",)
    assert analysis.valuation is None
    assert analysis.derived_metrics.preferred_spread is not None
    assert analysis.derived_metrics.market_cap is not None
    assert analysis.derived_metrics.market_cap.sector_rank == 1
    assert analysis.market_snapshot.shares_basis == "COMMON_LISTED"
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
    analysis = parse_company_analysis(_raw())
    source = parse_chart_series(_fixture("005930.chart_raw.json"))
    completed = parse_chart_series(_fixture("005930.chart_completed.json"))
    snapshot = analysis.market_snapshot
    assert snapshot is not None and snapshot.daily_basis is not None
    assert source.timezone == "Asia/Seoul" and completed.session == "KR_COMPLETED_REGULAR"
    verify_completed_daily_derivation(source, completed, snapshot.daily_basis)
    assert snapshot.bar_revision == completed.bar_set_id
    assert snapshot.price_status in {"CLOSE", "REFERENCE"} and snapshot.price_as_of == analysis.pit_cutoff
    assert snapshot.completed_close == completed.bars[-1].close
    for name in ("005930.chart_raw.json", "005930.chart_completed.json"):
        text = (FIXTURES / name).read_text(encoding="utf-8")
        assert text == json.dumps(json.loads(text), ensure_ascii=False, indent=2) + "\n"


def test_the_technicals_are_the_python_chain_over_the_pinned_set() -> None:
    analysis = parse_company_analysis(_raw())
    completed = parse_chart_series(_fixture("005930.chart_completed.json"))
    expected = derive_technicals(
        completed,
        analysis.market_snapshot,
        benchmark_label="KOSPI",
        benchmark_closes=_fixture("005930.benchmark.json"),
    )
    assert expected is not None and analysis.technicals is not None
    assert expected.beta is not None and expected.vp_poc is not None
    _same(analysis.technicals.to_dict(), expected.to_dict(), "technicals")
    assert analysis.derived_metrics is not None and analysis.derived_metrics.drawdown is not None
    _same(
        analysis.derived_metrics.drawdown.to_dict(),
        compute_drawdown_from_high(completed, analysis.market_snapshot.price).to_dict(),
        "drawdown",
    )
