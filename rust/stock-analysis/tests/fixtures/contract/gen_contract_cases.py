#!/usr/bin/env python3
"""Contract cases for ``tests/scores_contract.rs``: what ``parse_company_analysis`` says of edited documents.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -B rust/stock-analysis/tests/fixtures/contract/gen_contract_cases.py

Run from the worktree root (the script puts the root on ``sys.path``; no env file, no network, no data).
Each case edits the ``input`` document of one ``tests/fixtures/scores/<base>.json`` with JSON-pointer
operations (``set`` · ``del`` · ``append`` · ``copy`` from another pointer) and records whether the
Python contract (``stockbot/shared/contracts/company_analysis.py`` — it stays: the producers build
documents through it) accepts it, and when it refuses, the exception's type and message.
``score_formulas::contract`` must give the same outcome — and, for a ``CompanyAnalysisContractError``,
the same message. Only the checks the Rust port covers are edited (its module documentation lists
them); a case the port does not cover would be a refusal Rust lets through.

Writes ``contract_cases.json`` next to this file.
"""
from __future__ import annotations

import copy
import json
import sys
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3].parent
sys.path.insert(0, str(ROOT))

from stockbot.shared.contracts.company_analysis import parse_company_analysis  # noqa: E402

SCORES = HERE.parent / "scores"


def base(name: str) -> dict[str, Any]:
    return json.loads((SCORES / f"{name}.json").read_text(encoding="utf-8"))["input"]


def pointer(doc: Any, path: str) -> tuple[Any, str]:
    parts = path.lstrip("/").split("/")
    node = doc
    for part in parts[:-1]:
        node = node[int(part)] if isinstance(node, list) else node[part]
    return node, parts[-1]


def get(doc: Any, path: str) -> Any:
    parent, key = pointer(doc, path)
    return parent[int(key)] if isinstance(parent, list) else parent[key]


def apply(doc: dict[str, Any], edits: list[dict[str, Any]]) -> dict[str, Any]:
    out = copy.deepcopy(doc)
    for edit in edits:
        op, path = edit["op"], edit["path"]
        if op == "append":
            get(out, path).append(copy.deepcopy(edit["value"]))
            continue
        parent, key = pointer(out, path)
        if op == "del":
            if isinstance(parent, list):
                del parent[int(key)]
            else:
                del parent[key]
        else:
            value = copy.deepcopy(get(out, edit["from"]) if op == "copy" else edit["value"])
            if isinstance(parent, list):
                parent[int(key)] = value
            else:
                parent[key] = value
    return out


def s(path: str, value: Any) -> dict[str, Any]:
    return {"op": "set", "path": path, "value": value}


def d(path: str) -> dict[str, Any]:
    return {"op": "del", "path": path}


def a(path: str, value: Any) -> dict[str, Any]:
    return {"op": "append", "path": path, "value": value}


def c(path: str, source: str) -> dict[str, Any]:
    return {"op": "copy", "path": path, "from": source}


def section_index(doc: dict[str, Any], name: str) -> int:
    return next(i for i, item in enumerate(doc["evidence"]["sections"]) if item.get("section") == name)


def cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    rich, aapl = base("kr_rich"), base("real_us_aapl")
    fund = section_index(rich, "fundamentals")
    price = section_index(aapl, "price_bars")
    late = "2099-01-01T00:00:00+00:00"
    out: list[tuple[str, str, list[dict[str, Any]]]] = [
        # The document.
        ("schema", "kr_rich", [s("/schema_version", "company_analysis.v0")]),
        ("analysis_id_blank", "kr_rich", [s("/analysis_id", " ")]),
        ("revision_missing", "kr_rich", [d("/revision")]),
        ("pit_naive", "kr_rich", [s("/pit_cutoff", rich["pit_cutoff"][:19])]),
        ("pit_unreadable", "kr_rich", [s("/pit_cutoff", "yesterday at noon")]),
        ("pit_differs_from_evidence", "kr_rich", [s("/pit_cutoff", "2026-07-28T00:00:00+00:00")]),
        ("news_missing", "kr_rich", [d("/news")]),
        ("disclosures_null", "kr_rich", [s("/disclosures", None)]),
        ("period_not_object", "kr_rich", [a("/financial_periods", "2025FY")]),
        ("unknown_top_level_key", "kr_rich", [s("/unrelated_extra", {"x": 1})]),
        ("market_snapshot_text", "kr_rich", [s("/market_snapshot", "price 1")]),
        ("governance_list", "kr_rich", [s("/governance", [])]),
        # Identity.
        ("identity_other_symbol", "kr_rich", [s("/identity/symbol", "000660")]),
        ("identity_market", "kr_rich", [s("/identity/market", "JP"), s("/evidence/market", "JP")]),
        ("identity_name_missing", "kr_rich", [d("/identity/name")]),
        ("identity_fiscal_month", "kr_rich", [s("/identity/fiscal_month", 13)]),
        ("identity_fiscal_month_bool", "kr_rich", [s("/identity/fiscal_month", True)]),
        ("identity_homepage", "kr_rich", [s("/identity/homepage_url", "ftp://example.com")]),
        ("identity_market_cap", "kr_rich", [s("/identity/market_cap_krw", -1)]),
        ("identity_established", "kr_rich", [s("/identity/established_date", "2001-2-3")]),
        ("identity_sector_blank", "kr_rich", [s("/identity/sector", "")]),
        # Evidence.
        ("evidence_schema_missing", "kr_rich", [d("/evidence/schema_version")]),
        ("evidence_set_id_missing", "kr_rich", [d("/evidence/evidence_set_id")]),
        ("evidence_no_sections", "kr_rich", [s("/evidence/sections", [])]),
        ("evidence_health_unknown", "kr_rich", [s(f"/evidence/sections/{fund}/health", "GOOD")]),
        ("evidence_as_of_after_cutoff", "kr_rich", [s(f"/evidence/sections/{fund}/as_of", late)]),
        ("evidence_duplicate_section", "kr_rich", [c("/evidence/sections/0/section", "/evidence/sections/1/section")]),
        ("evidence_live_without_as_of", "kr_rich", [s(f"/evidence/sections/{fund}/as_of", None),
                                                    s(f"/evidence/sections/{fund}/health", "LIVE")]),
        ("evidence_members_without_revision", "kr_rich", [s(f"/evidence/sections/{fund}/revision", None),
                                                          s(f"/evidence/sections/{fund}/member_revisions", ["m1"])]),
        ("evidence_members_repeated", "kr_rich", [s(f"/evidence/sections/{fund}/member_revisions", ["m1", "m1"])]),
        ("evidence_coverage", "kr_rich", [s(f"/evidence/sections/{fund}/coverage", 2)]),
        ("evidence_latency_negative", "kr_rich", [s(f"/evidence/sections/{fund}/latency_ms", -5)]),
        ("evidence_broken_without_reason", "kr_rich", [s(f"/evidence/sections/{fund}/health", "BROKEN"),
                                                       d(f"/evidence/sections/{fund}/blank_reason")]
         if "blank_reason" in rich["evidence"]["sections"][fund] else
         [s(f"/evidence/sections/{fund}/health", "BROKEN")]),
        ("evidence_unsupported_with_reason", "kr_rich", [a("/evidence/sections",
            {"source": "x", "section": "credit_extra", "health": "UNSUPPORTED", "blank_reason": "none"})]),
        ("evidence_fundamentals_broken", "kr_rich", [s(f"/evidence/sections/{fund}/health", "BROKEN"),
                                                     s(f"/evidence/sections/{fund}/blank_reason", "down")]),
        # Arrays and pins.
        ("periods_repeated", "kr_rich", [a("/financial_periods", rich["financial_periods"][0])]),
        ("period_unpinned", "kr_rich", [s("/financial_periods/0/source_revision", "unpinned")]),
        ("period_pinned_by_member", "kr_rich", [
            s(f"/evidence/sections/{fund}/member_revisions", ["fund_member_1"]),
            s("/financial_periods/0/source_revision", "fund_member_1")]),
        ("capabilities_repeated", "kr_rich", [s("/missing_capabilities", ["a", "a"])]),
        ("capabilities_blank", "kr_rich", [s("/missing_capabilities", [" "])]),
        ("valuation_price_unpinned", "kr_rich", [s("/valuation/price_revision", "unpinned")]),
        ("valuation_fundamentals_unpinned", "kr_rich", [s("/valuation/fundamentals_revision", "unpinned")]),
        ("technicals_unpinned", "kr_rich", [s("/technicals/bar_revision", "unpinned")]),
        ("market_snapshot_unpinned", "kr_rich", [s("/market_snapshot/bar_revision", "unpinned")]),
        ("derived_source_unpinned", "kr_rich", [s("/derived_metrics/source_revision", "unpinned")]),
        ("derived_bars_unpinned", "kr_rich", [s("/derived_metrics/bar_revision", "unpinned")]),
        ("piotroski_unpinned", "kr_rich", [s("/piotroski/fundamentals_revision", "unpinned")]),
        ("disclosure_unpinned", "kr_rich", [s("/disclosures/0/source_revision", "unpinned")]),
        ("news_unpinned", "kr_rich", [s("/news/0/source_revision", "unpinned")]),
        # The daily basis, its agreements and the derived metrics against it.
        ("tech_basis_count", "real_us_aapl", [s("/technicals/daily_basis/included_count",
                                                aapl["technicals"]["daily_basis"]["included_count"] + 1)]),
        ("basis_market", "real_us_aapl", [s("/market_snapshot/daily_basis/market", "KR"),
                                          s("/technicals/daily_basis/market", "KR")]),
        ("basis_status", "real_us_aapl", [s("/market_snapshot/daily_basis/status", "BOGUS")]),
        ("basis_extra_key", "real_us_aapl", [s("/market_snapshot/daily_basis/extra", 1)]),
        ("basis_missing_key", "real_us_aapl", [d("/market_snapshot/daily_basis/calendar_source")]),
        ("basis_completed_after_cutoff", "real_us_aapl", [s("/market_snapshot/daily_basis/completed_at", late),
                                                          s("/technicals/daily_basis/completed_at", late)]),
        ("basis_differs", "real_us_aapl", [s("/technicals/daily_basis/calendar_source", "OTHER")]),
        ("tech_basis_only_market", "real_us_aapl", [d("/technicals/daily_basis")]),
        ("market_bar_differs_from_basis", "real_us_aapl", [s("/market_snapshot/bar_revision", "other_bars")]),
        ("derived_bar_differs", "real_us_aapl", [s("/derived_metrics/bar_revision", "other_bars")]),
        ("drawdown_lookback", "real_us_aapl", [s("/derived_metrics/drawdown/lookback_bars",
                                                 aapl["derived_metrics"]["drawdown"]["lookback_bars"] + 1)]),
        ("basis_cutoff_after_pit", "real_us_aapl", [s("/market_snapshot/daily_basis/cutoff", late),
                                                    s("/technicals/daily_basis/cutoff", late)]),
        ("intraday_pin_unpinned", "real_us_aapl", [s("/market_snapshot/intraday_bar_revisions",
                                                     {"1m": "unpinned"})]),
        ("intraday_pins_list", "real_us_aapl", [s("/market_snapshot/intraday_bar_revisions", ["x"])]),
        ("price_pins_broken", "real_us_aapl", [s(f"/evidence/sections/{price}/health", "BROKEN"),
                                               s(f"/evidence/sections/{price}/blank_reason", "down")]),
        # Piotroski's original annual pair.
        ("piotroski_basis", "real_us_aapl", [s("/piotroski/period_basis", "LEGACY_UNVERIFIED_ACCOUNT_PERIODS")]),
        ("piotroski_prior_unpinned", "real_us_aapl", [s("/piotroski/prior_fundamentals_revision", "unpinned")]),
        ("piotroski_pair_missing", "real_us_aapl", [s("/piotroski/current_period", "1999FY")]),
        # The reprocessing receipt.
        ("reprocessing_same_parent", "daily_basis_reprocessing", [
            c("/reprocessing/parent_analysis_id", "/analysis_id")]),
        ("reprocessing_before_cutoff", "daily_basis_reprocessing", [
            s("/reprocessing/reprocessed_at", "2000-01-01T00:00:00+00:00")]),
        ("reprocessing_basis", "daily_basis_reprocessing", [s("/reprocessing/basis_revision", "daily_basis_other")]),
        ("reprocessing_field_missing", "daily_basis_reprocessing", [d("/reprocessing/benchmark_status")]),
        ("reprocessing_v2_shape", "daily_basis_reprocessing", [s("/reprocessing/schema_version",
                                                                 "analysis_reprocessing.v2")]),
        ("reprocessing_v1_claims_restoration", "daily_basis_reprocessing", [
            s("/reprocessing/corrected_section", "us_research")]),
        ("reprocessing_text", "daily_basis_reprocessing", [s("/reprocessing", "yes")]),
        # US research.
        ("us_research_on_kr", "us_flow_matching", [s("/identity/market", "KR"), s("/evidence/market", "KR")]),
        ("us_research_unpinned", "us_flow_matching", [s("/us_research/source_revision", "unpinned")]),
    ]
    return out


def main() -> int:
    rows = []
    for name, source, edits in cases():
        doc = apply(base(source), edits)
        try:
            parse_company_analysis(doc)
            refusal = None
        except Exception as exc:  # the job counted every exception as the document's failure
            refusal = {"type": type(exc).__name__, "message": str(exc)}
        rows.append({"name": name, "base": source, "edits": edits, "refusal": refusal})
    out = {"source": "stockbot.shared.contracts.company_analysis.parse_company_analysis", "cases": rows}
    (HERE / "contract_cases.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    refused = sum(row["refusal"] is not None for row in rows)
    print(f"{len(rows)} cases, {refused} refused")
    for row in rows:
        print(f"  {row['name']:38s} {row['refusal']['type'] + ': ' + row['refusal']['message'] if row['refusal'] else 'accepted'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
