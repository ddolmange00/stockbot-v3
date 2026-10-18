#!/usr/bin/env python3
"""Contract cases for ``tests/scores_contract.rs``: what ``parse_company_analysis`` says of edited documents.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -B rust/stock-analysis/tests/fixtures/contract/gen_contract_cases.py

Run from the worktree root (the script puts the root on ``sys.path``; no env file, no network, no data).
Each case edits the ``input`` document of one ``tests/fixtures/scores/<base>.json`` with JSON-pointer
operations (``set`` · ``del`` · ``append`` · ``copy`` from another pointer) and records whether the
Python contract (``stockbot/shared/contracts/company_analysis.py`` — it stays: the producers build
documents through it) accepts it, and when it refuses, the exception's type and message.
``score_formulas::contract`` must give the same outcome: the same exception class (``check_class``;
an ``AttributeError`` / ``KeyError`` counts as a ``TypeError``) and, for a
``CompanyAnalysisContractError`` or a ``ValueError``, the same message. ``cases()`` holds the
document-level checks and pins; ``section_cases()`` holds at least one edited document per rule of
every section's ``from_dict``/``__post_init__`` and of the nested receipts (flow receipt, cash-flow
derivation, valuation input receipt, candidate source, XBRL evidence, US research).

Writes ``contract_cases.json`` next to this file.
"""
from __future__ import annotations

import copy
import hashlib
import json
import sys
from datetime import date, timedelta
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


# ── every section's own rules (`from_dict` + `__post_init__`) and the nested receipts ─────────────

def _sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _canonical(value: Any) -> str:
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def _live(section: str, revision: str, as_of: str) -> dict[str, Any]:
    return {"source": f"fixture_{section}", "section": section, "revision": revision, "as_of": as_of,
            "health": "LIVE"}


def evidence_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    rich = base("kr_rich")
    fund = section_index(rich, "fundamentals")
    f = f"/evidence/sections/{fund}"
    late = "2099-01-01T00:00:00+00:00"
    return [
        ("ev_not_object", "kr_rich", [s("/evidence", "evidence")]),
        ("ev_sections_not_list", "kr_rich", [s("/evidence/sections", {"a": 1})]),
        ("ev_section_not_object", "kr_rich", [a("/evidence/sections", "receipt")]),
        ("ev_source_blank", "kr_rich", [s(f"{f}/source", " ")]),
        ("ev_section_blank", "kr_rich", [s(f"{f}/section", "")]),
        ("ev_section_missing", "kr_rich", [d(f"{f}/section")]),
        ("ev_revision_blank", "kr_rich", [s(f"{f}/revision", " ")]),
        ("ev_as_of_unreadable", "kr_rich", [s(f"{f}/as_of", "garbage")]),
        ("ev_as_of_naive", "kr_rich", [s(f"{f}/as_of", "2026-03-31T00:00:00")]),
        ("ev_blank_reason_blank", "kr_rich", [s(f"{f}/blank_reason", " ")]),
        ("ev_error_code_number", "kr_rich", [s(f"{f}/error_code", 7)]),
        ("ev_latency_bool", "kr_rich", [s(f"{f}/latency_ms", True)]),
        ("ev_latency_ok", "kr_rich", [s(f"{f}/latency_ms", 12)]),
        ("ev_coverage_bool", "kr_rich", [s(f"{f}/coverage", True)]),
        ("ev_members_text", "kr_rich", [s(f"{f}/member_revisions", "ab")]),
        ("ev_members_null", "kr_rich", [s(f"{f}/member_revisions", None)]),
        ("ev_members_blank_item", "kr_rich", [s(f"{f}/member_revisions", ["m1", " "])]),
        ("ev_members_number_item", "kr_rich", [s(f"{f}/member_revisions", [1])]),
        ("ev_health_missing", "kr_rich", [d(f"{f}/health")]),
        ("ev_health_number", "kr_rich", [s(f"{f}/health", 1)]),
        ("ev_stale_without_as_of", "kr_rich", [s(f"{f}/health", "STALE"), s(f"{f}/as_of", None)]),
        ("ev_empty_with_code", "kr_rich", [s(f"{f}/health", "EMPTY"), s(f"{f}/error_code", "E1")]),
        ("ev_set_id_blank", "kr_rich", [s("/evidence/evidence_set_id", " ")]),
        ("ev_symbol_blank", "kr_rich", [s("/evidence/symbol", "")]),
        ("ev_market_unknown", "kr_rich", [s("/evidence/market", "JP")]),
        ("ev_market_bool", "kr_rich", [s("/evidence/market", True)]),
        ("ev_market_list", "kr_rich", [s("/evidence/market", ["KR"])]),
        ("ev_pit_unreadable", "kr_rich", [s("/evidence/pit_cutoff", "yesterday")]),
        ("ev_pit_naive", "kr_rich", [s("/evidence/pit_cutoff", "2026-07-30T00:00:00")]),
        ("ev_pit_missing", "kr_rich", [d("/evidence/pit_cutoff")]),
        ("ev_schema_other", "kr_rich", [s("/evidence/schema_version", "instrument_evidence.v0")]),
        ("ev_section_quote_late", "kr_rich", [a("/evidence/sections", {
            "source": "x", "section": "o'k", "revision": "r", "as_of": late, "health": "LIVE"})]),
    ]


def identity_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    return [
        ("identity_not_object", "kr_rich", [s("/identity", ["005930"])]),
        ("identity_symbol_blank", "kr_rich", [s("/identity/symbol", " ")]),
        ("identity_market_bool", "kr_rich", [s("/identity/market", True)]),
        ("identity_market_list", "kr_rich", [s("/identity/market", ["KR"])]),
        ("identity_name_blank", "kr_rich", [s("/identity/name", " ")]),
        ("identity_corp_code_number", "kr_rich", [s("/identity/corp_code", 126380)]),
        ("identity_ceo_blank", "kr_rich", [s("/identity/ceo_name", "")]),
        ("identity_market_cap_text", "kr_rich", [s("/identity/market_cap_krw", "1")]),
        ("identity_market_cap_usd_zero", "kr_rich", [s("/identity/market_cap_usd", 0)]),
        ("identity_market_cap_bool", "kr_rich", [s("/identity/market_cap_krw", True)]),
        ("identity_established_blank", "kr_rich", [s("/identity/established_date", "")]),
        ("identity_established_number", "kr_rich", [s("/identity/established_date", 20010203)]),
        ("identity_established_invalid", "kr_rich", [s("/identity/established_date", "2001-02-30")]),
        ("identity_established_ok", "kr_rich", [s("/identity/established_date", "2001-02-03")]),
        ("identity_fiscal_month_float", "kr_rich", [s("/identity/fiscal_month", 12.0)]),
        ("identity_fiscal_month_ok", "kr_rich", [s("/identity/fiscal_month", 12)]),
        ("identity_ir_url_blank", "kr_rich", [s("/identity/ir_url", "")]),
        ("identity_homepage_number", "kr_rich", [s("/identity/homepage_url", 5)]),
        ("identity_homepage_ok", "kr_rich", [s("/identity/homepage_url", "http://example.com")]),
    ]


def fact_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    f = "/business_facts/0"
    return [
        ("fact_not_object", "kr_rich", [s(f, "fact")]),
        ("fact_text_blank", "kr_rich", [s(f"{f}/text", " ")]),
        ("fact_revision_missing", "kr_rich", [d(f"{f}/source_revision")]),
        ("fact_receipt_short", "kr_rich", [s(f"{f}/receipt_no", "123")]),
        ("fact_receipt_letters", "kr_rich", [s(f"{f}/receipt_no", "2026073000012x")]),
        ("fact_receipt_ok", "kr_rich", [s(f"{f}/receipt_no", "20260730000123")]),
        ("fact_receipt_number", "kr_rich", [s(f"{f}/receipt_no", 20260730000123)]),
        ("fact_receipt_short_list", "kr_rich", [s(f"{f}/receipt_no", ["1", "2"])]),
        ("fact_receipt_list_14", "kr_rich", [s(f"{f}/receipt_no", ["1"] * 14)]),
        ("fact_accession_short", "kr_rich", [s(f"{f}/accession_number", "0000320193-25-00007")]),
        ("fact_accession_dashes", "kr_rich", [s(f"{f}/accession_number", "00003201930-2-500007")]),
        ("fact_accession_ok", "kr_rich", [s(f"{f}/accession_number", "0000320193-25-000079")]),
        ("fact_accession_number", "kr_rich", [s(f"{f}/accession_number", 320193)]),
        ("fact_form_type_blank", "kr_rich", [s(f"{f}/form_type", " ")]),
        ("fact_filed_at_naive", "kr_rich", [s(f"{f}/filed_at", "2026-03-31T00:00:00")]),
        ("fact_filed_at_bad", "kr_rich", [s(f"{f}/filed_at", "March")]),
        ("fact_source_url_ftp", "kr_rich", [s(f"{f}/source_url", "ftp://example.com")]),
        ("fact_source_url_blank", "kr_rich", [s(f"{f}/source_url", "")]),
    ]


def period_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    p = "/financial_periods/0"
    return [
        ("period_scope_unknown", "kr_rich", [s(f"{p}/statement_scope", "GROUP")]),
        ("period_scope_missing", "kr_rich", [d(f"{p}/statement_scope")]),
        ("period_label_blank", "kr_rich", [s(f"{p}/period", " ")]),
        ("period_type_monthly", "kr_rich", [s(f"{p}/period_type", "MONTHLY")]),
        ("period_type_list", "kr_rich", [s(f"{p}/period_type", ["ANNUAL"])]),
        ("period_year_bool", "kr_rich", [s(f"{p}/fiscal_year", True)]),
        ("period_year_low", "kr_rich", [s(f"{p}/fiscal_year", 1899)]),
        ("period_year_float", "kr_rich", [s(f"{p}/fiscal_year", 2025.0)]),
        ("period_annual_quarter", "kr_rich", [s(f"{p}/fiscal_quarter", 4)]),
        ("period_quarterly_no_quarter", "kr_rich", [s(f"{p}/period_type", "QUARTERLY")]),
        ("period_quarterly_bool_quarter", "kr_rich", [s(f"{p}/period_type", "QUARTERLY"),
                                                      s(f"{p}/fiscal_quarter", True)]),
        ("period_quarterly_ok", "kr_rich", [s(f"{p}/period_type", "QUARTERLY"), s(f"{p}/fiscal_quarter", 4)]),
        ("period_currency_blank", "kr_rich", [s(f"{p}/currency", "")]),
        ("period_unit_zero", "kr_rich", [s(f"{p}/unit", 0)]),
        ("period_unit_bool", "kr_rich", [s(f"{p}/unit", True)]),
        ("period_unit_float", "kr_rich", [s(f"{p}/unit", 1000000.0)]),
        ("period_revision_number", "kr_rich", [s(f"{p}/source_revision", 5)]),
        ("period_coverage_high", "kr_rich", [s(f"{p}/coverage", 1.5)]),
        ("period_coverage_bool", "kr_rich", [s(f"{p}/coverage", False)]),
        ("period_coverage_missing", "kr_rich", [d(f"{p}/coverage")]),
        ("period_proxy_unknown", "kr_rich", [s(f"{p}/proxy_fields", ["ebitda"])]),
        ("period_proxy_repeated", "kr_rich", [s(f"{p}/proxy_fields", ["revenue", "revenue"])]),
        ("period_proxy_ok", "kr_rich", [s(f"{p}/proxy_fields", ["revenue", "eps"])]),
        ("period_proxy_missing", "kr_rich", [d(f"{p}/proxy_fields")]),
        ("period_proxy_text", "kr_rich", [s(f"{p}/proxy_fields", "revenue")]),
        ("period_proxy_dict_item", "kr_rich", [s(f"{p}/proxy_fields", [{"name": "revenue"}])]),
        ("period_metric_text", "kr_rich", [s(f"{p}/revenue", "300")]),
        ("period_balance_bool", "kr_rich", [s(f"{p}/net_debt", True)]),
        ("period_income_basis_unknown", "kr_rich", [s(f"{p}/income_basis", "MONTHLY")]),
        ("period_cash_basis_number", "kr_rich", [s(f"{p}/cash_flow_basis", 5)]),
        ("period_income_basis_zero", "kr_rich", [s(f"{p}/income_basis", 0)]),
        ("period_annual_quarter_basis", "kr_rich", [s(f"{p}/income_basis", "QUARTER_3M")]),
        ("period_annual_ytd_basis", "kr_rich", [s(f"{p}/cash_flow_basis", "YTD_CUMULATIVE")]),
    ]


def derivation_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    two, one = "/financial_periods/0", "/financial_periods/1"
    r = f"{two}/cash_flow_derivation"
    return [
        ("cfd_not_object", "dart_cash_derivation", [s(r, "derivation")]),
        ("cfd_schema", "dart_cash_derivation", [s(f"{r}/schema", "financial_cash_flow_derivation.v0")]),
        ("cfd_inputs_not_list", "dart_cash_derivation", [s(f"{r}/inputs", {"a": 1})]),
        ("cfd_input_not_object", "dart_cash_derivation", [s(f"{r}/inputs/0", "input")]),
        ("cfd_input_sha_bad", "dart_cash_derivation", [s(f"{r}/inputs/0/original_period_sha256", "abc")]),
        ("cfd_input_scope_unknown", "dart_cash_derivation", [s(f"{r}/inputs/0/statement_scope", "GROUP")]),
        ("cfd_input_cash_basis", "dart_cash_derivation", [s(f"{r}/inputs/0/cash_flow_basis", "ANNUAL")]),
        ("cfd_input_income_basis", "dart_cash_derivation", [s(f"{r}/inputs/0/income_basis", "MONTHLY")]),
        ("cfd_input_year_float", "dart_cash_derivation", [s(f"{r}/inputs/0/fiscal_year", 2025.0)]),
        ("cfd_input_quarter_5", "dart_cash_derivation", [s(f"{r}/inputs/0/fiscal_quarter", 5)]),
        ("cfd_input_amount_text", "dart_cash_derivation", [s(f"{r}/inputs/0/operating_cash_flow", "3600")]),
        ("cfd_input_revision_missing", "dart_cash_derivation", [d(f"{r}/inputs/0/source_revision")]),
        ("cfd_rule", "dart_cash_derivation", [s(f"{r}/rule_version", "quarterly-cash-flow.v1")]),
        ("cfd_three_inputs", "dart_cash_derivation", [a(f"{r}/inputs", base("dart_cash_derivation")[
            "financial_periods"][0]["cash_flow_derivation"]["inputs"][1])]),
        ("cfd_q1_identity_wrong", "dart_cash_derivation", [
            s(f"{one}/cash_flow_derivation/inputs/0/fiscal_quarter", 2)]),
        ("cfd_not_consecutive", "dart_cash_derivation", [s(f"{r}/inputs/1/fiscal_quarter", 3)]),
        ("cfd_unit_differs", "dart_cash_derivation", [s(f"{r}/inputs/1/unit", 1000)]),
        ("cfd_scope_unknown_pair", "dart_cash_derivation", [s(f"{r}/inputs/0/statement_scope", "UNKNOWN"),
                                                            s(f"{r}/inputs/1/statement_scope", "UNKNOWN")]),
        ("cfd_method_wrong", "dart_cash_derivation", [s(f"{r}/method", "Q1_IDENTITY")]),
        ("cfd_extra_key", "dart_cash_derivation", [s(f"{r}/extra", 1)]),
        ("cfd_input_extra_key", "dart_cash_derivation", [s(f"{r}/inputs/0/extra", 1)]),
        ("cfd_input_missing_amount", "dart_cash_derivation", [d(f"{r}/inputs/0/free_cash_flow")]),
        ("cfd_clocks_wrong", "dart_cash_derivation", [s(f"{r}/input_publication_clocks", "RECONSTRUCTED")]),
        ("cfd_period_profit", "dart_cash_derivation", [s(f"{two}/operating_profit", 1300.0)]),
        ("cfd_period_cash_basis", "dart_cash_derivation", [s(f"{two}/cash_flow_basis", "YTD_CUMULATIVE")]),
        ("cfd_revision_moved", "dart_cash_derivation", [s(f"{r}/inputs/0/operating_cash_flow", 3700.0)]),
        ("cfd_amount_mismatch", "dart_cash_derivation", [s(f"{two}/operating_cash_flow", 2200.0)]),
        ("cfd_amount_int_equal", "dart_cash_derivation", [s(f"{two}/operating_cash_flow", 2100)]),
    ]


def flow_receipt_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    doc = base("us_flow_matching")
    p = "/financial_periods/0"
    r = f"{p}/flow_receipt"
    rev = f"{r}/fields/revenue"
    src = f"{rev}/inputs/0"
    revenue = doc["financial_periods"][0]["flow_receipt"]["fields"]["revenue"]
    end = date.fromisoformat(revenue["end"])
    quarter = doc["financial_periods"][3]["flow_receipt"]["fields"]["revenue"]
    q_end = date.fromisoformat(quarter["end"])
    q_start = (q_end - timedelta(days=180)).isoformat()
    q = "/financial_periods/3/flow_receipt/fields/revenue"
    ytd = "/financial_periods/3/flow_receipt/fields/capital_expenditure"
    missing = "/financial_periods/1/flow_receipt/fields/capital_expenditure"
    diff = "/financial_periods/2/flow_receipt/fields/operating_cash_flow"
    dr = f"{r}/derived_fields"
    return [
        ("fr_not_object", "us_flow_matching", [s(r, "receipt")]),
        ("fr_schema", "us_flow_matching", [s(f"{r}/schema", "financial_flow_receipt.v0")]),
        ("fr_extra_key", "us_flow_matching", [s(f"{r}/extra", 1)]),
        ("fr_rule_unknown", "us_flow_matching", [s(f"{r}/rule_version", "sec-financial-flow.v1")]),
        ("fr_clock", "us_flow_matching", [s(f"{r}/publication_clock", "SYSTEM")]),
        ("fr_cik_bool", "us_flow_matching", [s(f"{r}/cik", True)]),
        ("fr_cik_zero", "us_flow_matching", [s(f"{r}/cik", 0)]),
        ("fr_year_low", "us_flow_matching", [s(f"{r}/fiscal_year", 1899)]),
        ("fr_quarter_float", "us_flow_matching", [s(f"{r}/fiscal_quarter", 1.0)]),
        ("fr_quarter_five", "us_flow_matching", [s(f"{r}/fiscal_quarter", 5)]),
        ("fr_currency_lower", "us_flow_matching", [s(f"{r}/currency", "usd")]),
        ("fr_currency_xxx", "us_flow_matching", [s(f"{r}/currency", "XXX")]),
        ("fr_unit_thousand", "us_flow_matching", [s(f"{r}/unit", 1000)]),
        ("fr_fields_missing", "us_flow_matching", [d(f"{r}/fields/eps")]),
        ("fr_prior_extra", "us_flow_matching", [c(f"{r}/prior_year_fields/eps", f"{r}/fields/eps")]),
        ("fr_row_shape", "us_flow_matching", [d(f"{rev}/reason")]),
        ("fr_row_value_text", "us_flow_matching", [s(f"{rev}/value", "1")]),
        ("fr_inputs_three", "us_flow_matching", [a(f"{rev}/inputs", revenue["inputs"][0]),
                                                 a(f"{rev}/inputs", revenue["inputs"][0])]),
        ("fr_inputs_text", "us_flow_matching", [s(f"{rev}/inputs", "sources")]),
        ("fr_source_shape", "us_flow_matching", [d(f"{src}/frame")]),
        ("fr_source_not_object", "us_flow_matching", [s(src, "fact")]),
        ("fr_source_taxonomy", "us_flow_matching", [s(f"{src}/taxonomy", "dei")]),
        ("fr_source_unit", "us_flow_matching", [s(f"{src}/unit", "EUR")]),
        ("fr_source_concept_blank", "us_flow_matching", [s(f"{src}/concept", " ")]),
        ("fr_source_val_text", "us_flow_matching", [s(f"{src}/val", "1")]),
        ("fr_source_val_null", "us_flow_matching", [s(f"{src}/val", None)]),
        ("fr_source_start_month", "us_flow_matching", [s(f"{src}/start", "2025-13-01")]),
        ("fr_source_start_day", "us_flow_matching", [s(f"{src}/start", "2025-02-30")]),
        ("fr_source_start_number", "us_flow_matching", [s(f"{src}/start", 5)]),
        ("fr_source_start_text", "us_flow_matching", [s(f"{src}/start", "January")]),
        ("fr_source_duration", "us_flow_matching", [c(f"{src}/start", f"{src}/end")]),
        ("fr_source_filed_bad", "us_flow_matching", [s(f"{src}/filed", "garbage")]),
        ("fr_source_filed_empty", "us_flow_matching", [s(f"{src}/filed", "")]),
        ("fr_source_amended_null", "us_flow_matching", [s(f"{src}/amended", None)]),
        ("fr_excluded_on_direct", "us_flow_matching", [c(f"{rev}/excluded_predecessor", src)]),
        ("fr_ytd_no_inputs", "us_flow_capex_ytd", [s(f"{ytd}/inputs", [])]),
        ("fr_ytd_reason_wrong", "us_flow_capex_ytd", [s(f"{ytd}/reason", "YTD_START_MISMATCH")]),
        ("fr_ytd_excluded_start", "us_flow_different_ytd_start", [
            c("/financial_periods/3/flow_receipt/fields/operating_cash_flow/excluded_predecessor/start",
              "/financial_periods/3/flow_receipt/fields/operating_cash_flow/inputs/0/start")]),
        ("fr_input_missing_value", "us_flow_matching", [s(f"{missing}/value", 1.0)]),
        ("fr_input_missing_basis", "us_flow_matching", [s(f"{missing}/basis", "ANNUAL")]),
        ("fr_basis_null", "us_flow_matching", [s(f"{rev}/basis", None)]),
        ("fr_basis_list", "us_flow_matching", [s(f"{rev}/basis", ["ANNUAL"])]),
        ("fr_ytd_difference_basis", "us_flow_matching", [s(f"{diff}/basis", "YTD_CUMULATIVE")]),
        ("fr_ytd_difference_order", "us_flow_matching", [c(f"{diff}/inputs/0", f"{diff}/inputs/1")]),
        ("fr_method_unknown", "us_flow_matching", [s(f"{rev}/method", "GUESS")]),
        ("fr_method_list", "us_flow_matching", [s(f"{rev}/method", ["DIRECT_ANNUAL"])]),
        ("fr_method_annual_two_inputs", "us_flow_matching", [a(f"{rev}/inputs", revenue["inputs"][0])]),
        ("fr_duration_differs", "us_flow_matching", [s(f"{rev}/start", (date.fromisoformat(revenue["start"])
                                                                           + timedelta(days=1)).isoformat())]),
        ("fr_basis_differs", "us_flow_matching", [s(f"{rev}/basis", "QUARTER_3M")]),
        ("fr_basis_contradicts", "us_flow_matching", [
            s(f"{src}/start", (end - timedelta(days=200)).isoformat()),
            s(f"{rev}/start", (end - timedelta(days=200)).isoformat())]),
        ("fr_value_differs", "us_flow_matching", [s(f"{rev}/value", 1.0)]),
        ("fr_reason_on_direct", "us_flow_matching", [s(f"{rev}/reason", "NOTE")]),
        ("fr_eps_exclusion_on_revenue", "us_flow_matching", [
            s(f"{q}/method", "NON_ADDITIVE_EPS"), s(f"{q}/basis", "YTD_CUMULATIVE"),
            s(f"{q}/inputs/0/start", q_start), s(f"{q}/start", q_start)]),
        ("fr_derived_shape", "us_flow_matching", [d(f"{dr}/free_cash_flow/method")]),
        ("fr_derived_missing", "us_flow_matching", [d(f"{dr}/free_cash_flow")]),
        ("fr_derived_not_object", "us_flow_matching", [s(dr, ["free_cash_flow"])]),
        ("fr_derived_reason_missing", "us_flow_matching", [s(f"{dr}/free_cash_flow/value", None)]),
        ("fr_derived_reason_list", "us_flow_matching", [s(f"{dr}/free_cash_flow/value", None),
                                                        s(f"{dr}/free_cash_flow/reason", ["INPUT_MISSING"])]),
        ("fr_derived_contradicts", "us_flow_matching", [s(f"{dr}/free_cash_flow/reason", "INPUT_MISSING")]),
        ("fr_derived_value_text", "us_flow_matching", [s(f"{dr}/free_cash_flow/value", "1")]),
        ("fr_derived_value_differs", "us_flow_matching", [s(f"{dr}/free_cash_flow/value", 1.0)]),
        ("fr_derived_method", "us_flow_matching", [s(f"{dr}/gross_margin_pct/method", "GROSS")]),
        ("fr_derived_inputs", "us_flow_matching", [s(f"{dr}/gross_margin_pct/input_fields", ["revenue"])]),
        ("fr_derived_yoy_differs", "us_flow_matching", [s(f"{dr}/revenue_yoy_pct/value", 30.0)]),
        ("fr_period_scope", "us_flow_matching", [s(f"{p}/statement_scope", "SEPARATE")]),
        ("fr_period_revision", "us_flow_matching", [s(f"{p}/source_revision", "sec-source-matching")]),
        ("fr_period_currency", "us_flow_matching", [s(f"{p}/currency", "EUR")]),
        ("fr_period_value", "us_flow_matching", [s(f"{p}/revenue", 1.0)]),
        ("fr_period_value_int", "us_flow_matching", [s(f"{p}/revenue", 600000000000)]),
        ("fr_period_derived_value", "us_flow_matching", [s(f"{p}/gross_margin_pct", 1.0)]),
    ]


def disclosure_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    x = "/disclosures/0"
    f = f"{x}/findings/0"
    g = f"{x}/llm_digest"
    digest = "filing_charter_current_digest"
    return [
        ("disc_not_object", "kr_rich", [s(x, "disclosure")]),
        ("disc_receipt_blank", "kr_rich", [s(f"{x}/receipt_no", " ")]),
        ("disc_title_missing", "kr_rich", [d(f"{x}/title")]),
        ("disc_filed_naive", "kr_rich", [s(f"{x}/filed_at", "2026-07-30T00:00:00")]),
        ("disc_filed_bad", "kr_rich", [s(f"{x}/filed_at", "2026-07-30T25:00:00+00:00")]),
        ("disc_risk_unknown", "kr_rich", [s(f"{x}/risk_level", "SEVERE")]),
        ("disc_risk_list", "kr_rich", [s(f"{x}/risk_level", ["INFO"])]),
        ("disc_revision_missing", "kr_rich", [d(f"{x}/source_revision")]),
        ("disc_form_blank", "kr_rich", [s(f"{x}/form_type", "")]),
        ("disc_items_text", "kr_rich", [s(f"{x}/filing_items", "5.02")]),
        ("disc_items_blank", "kr_rich", [s(f"{x}/filing_items", [" "])]),
        ("disc_items_repeat", "kr_rich", [s(f"{x}/filing_items", ["5.02", "5.02"])]),
        ("disc_items_null", "kr_rich", [s(f"{x}/filing_items", None)]),
        ("disc_url_ftp", "kr_rich", [s(f"{x}/source_url", "ftp://dart.fss.or.kr")]),
        ("disc_url_ok", "kr_rich", [s(f"{x}/source_url", "https://dart.fss.or.kr/x")]),
        ("disc_summary_blank", "kr_rich", [s(f"{x}/summary_line", " ")]),
        ("disc_status_unknown", "kr_rich", [s(f"{x}/document_status", "DONE")]),
        ("disc_lenses_number", "kr_rich", [s(f"{x}/analysis_lenses", 3)]),
        ("disc_lenses_repeat", "kr_rich", [s(f"{x}/analysis_lenses", ["a", "a"])]),
        ("disc_findings_dict", "kr_rich", [s(f"{x}/findings", {"a": 1})]),
        ("disc_findings_null", "kr_rich", [s(f"{x}/findings", None)]),
        ("disc_reasons_number", "kr_rich", [s(f"{x}/deterministic_block_reasons", 1)]),
        ("disc_reasons_repeat", "kr_rich", [s(f"{x}/deterministic_block_reasons", ["r", "r"])]),
        ("disc_finding_ids_repeat", digest, [a(f"{x}/findings", base(digest)["disclosures"][0]["findings"][0])]),
        ("finding_not_object", digest, [s(f, "finding")]),
        ("finding_id_prefix", digest, [s(f"{f}/finding_id", "X-charter")]),
        ("finding_id_blank", digest, [s(f"{f}/finding_id", "")]),
        ("finding_category_blank", digest, [s(f"{f}/category", " ")]),
        ("finding_importance", digest, [s(f"{f}/importance", "LOW")]),
        ("finding_importance_list", digest, [s(f"{f}/importance", ["HIGH"])]),
        ("finding_text_missing", digest, [d(f"{f}/text")]),
        ("finding_item_blank", digest, [s(f"{f}/filing_item", "")]),
        ("finding_locator_blank", digest, [s(f"{f}/source_locator", " ")]),
        ("finding_risk_unknown", digest, [s(f"{f}/risk_level", "SEVERE")]),
        ("finding_confirmation_unknown", digest, [s(f"{f}/confirmation_status", "MAYBE")]),
        ("finding_impact_unknown", digest, [s(f"{f}/impact_direction", "UP")]),
        ("finding_adverse_unconfirmed", digest, [s(f"{f}/risk_level", "RISK"),
                                                 s(f"{f}/confirmation_status", "REFERENCE"),
                                                 s(f"{f}/impact_direction", "ADVERSE")]),
        ("finding_adverse_favorable", digest, [s(f"{f}/risk_level", "CAUTION"),
                                               s(f"{f}/confirmation_status", "CONFIRMED"),
                                               s(f"{f}/impact_direction", "FAVORABLE")]),
        ("finding_adverse_ok", digest, [s(f"{f}/risk_level", "RISK"), s(f"{f}/confirmation_status", "CONFIRMED"),
                                        s(f"{f}/impact_direction", "ADVERSE")]),
        ("finding_extraction_blank", digest, [s(f"{f}/extraction_revision", "")]),
        ("finding_fingerprint_number", digest, [s(f"{f}/source_fingerprint", 7)]),
        ("finding_basis_unknown", digest, [s(f"{f}/evidence_basis", "GUESS")]),
        ("digest_not_object", digest, [s(g, "digest")]),
        ("digest_summary_long", digest, [s(f"{g}/summary", "가" * 601)]),
        ("digest_summary_blank", digest, [s(f"{g}/summary", " ")]),
        ("digest_keywords_text", digest, [s(f"{g}/keywords", "요약")]),
        ("digest_keywords_missing", digest, [d(f"{g}/keywords")]),
        ("digest_keywords_nine", digest, [s(f"{g}/keywords", [f"k{i}" for i in range(9)])]),
        ("digest_keyword_long", digest, [s(f"{g}/keywords", ["k" * 41])]),
        ("digest_keywords_repeat", digest, [s(f"{g}/keywords", ["k", "k"])]),
        ("digest_cited_number", digest, [s(f"{g}/cited_finding_ids", 1)]),
        ("digest_cited_repeat", digest, [s(f"{g}/cited_finding_ids", ["F-charter", "F-charter"])]),
        ("digest_model_blank", digest, [s(f"{g}/model", "")]),
        ("digest_prompt_missing", digest, [d(f"{g}/prompt_revision")]),
        ("digest_fingerprint_missing", digest, [d(f"{g}/source_doc_fingerprint")]),
        ("digest_created_naive", digest, [s(f"{g}/created_at", "2026-07-30T00:00:00")]),
    ]


def news_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    n = "/news/0"
    return [
        ("news_not_object", "kr_rich", [s(n, "news")]),
        ("news_title_blank", "kr_rich", [s(f"{n}/title", " ")]),
        ("news_published_naive", "kr_rich", [s(f"{n}/published_at", "2026-07-29T23:00:00")]),
        ("news_source_missing", "kr_rich", [d(f"{n}/source")]),
        ("news_url_blank", "kr_rich", [s(f"{n}/url", "")]),
        ("news_url_ftp", "kr_rich", [s(f"{n}/url", "ftp://example.com/news/1")]),
        ("news_revision_number", "kr_rich", [s(f"{n}/source_revision", 1)]),
    ]


def market_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    m = "/market_snapshot"
    return [
        ("ms_price_text", "kr_rich", [s(f"{m}/price", "70100")]),
        ("ms_price_zero", "kr_rich", [s(f"{m}/price", 0)]),
        ("ms_price_null", "kr_rich", [s(f"{m}/price", None)]),
        ("ms_price_as_of_missing", "kr_rich", [d(f"{m}/price_as_of")]),
        ("ms_bar_revision_blank", "kr_rich", [s(f"{m}/bar_revision", " ")]),
        ("ms_foreign_text", "kr_rich", [s(f"{m}/foreign_net_buy_krw", "1")]),
        ("ms_institution_bool", "kr_rich", [s(f"{m}/institution_net_buy_krw", False)]),
        ("ms_intraday_half", "kr_rich", [s(f"{m}/intraday_bar_revision", "krx:005930:2026-07-29")]),
        ("ms_intraday_blank", "kr_rich", [s(f"{m}/intraday_bar_revision", " "), s(f"{m}/intraday_interval", "15m")]),
        ("ms_intraday_interval_blank", "kr_rich", [s(f"{m}/intraday_bar_revision", "krx:005930:2026-07-29"),
                                                   s(f"{m}/intraday_interval", "")]),
        ("ms_pins_list", "kr_rich", [s(f"{m}/intraday_bar_revisions", [])]),
        ("ms_pins_null", "kr_rich", [s(f"{m}/intraday_bar_revisions", None)]),
        ("ms_pins_missing", "kr_rich", [d(f"{m}/intraday_bar_revisions")]),
        ("ms_pin_revision_blank", "kr_rich", [s(f"{m}/intraday_bar_revisions", {"1m": " "})]),
        ("ms_pin_revision_number", "kr_rich", [s(f"{m}/intraday_bar_revisions", {"5m": 5})]),
        ("ms_pin_interval_unknown", "kr_rich", [s(f"{m}/intraday_bar_revisions",
                                                  {"2m": "krx:005930:2026-07-29"})]),
        ("ms_pin_interval_blank", "kr_rich", [s(f"{m}/intraday_bar_revisions", {" ": "krx:005930:2026-07-29"})]),
        ("ms_pin_unpinned", "kr_rich", [s(f"{m}/intraday_bar_revisions", {"1m": "unpinned"})]),
        ("ms_pin_ok", "kr_rich", [s(f"{m}/intraday_bar_revisions", {"1m": "krx:005930:2026-07-29"})]),
        ("ms_legacy_pin_differs", "kr_rich", [s(f"{m}/intraday_bar_revision", "krx:005930:2026-07-29"),
                                              s(f"{m}/intraday_interval", "1m"),
                                              s(f"{m}/intraday_bar_revisions", {"1m": "other"})]),
        ("ms_listed_shares_zero", "kr_rich", [s(f"{m}/listed_shares", 0)]),
        ("ms_paid_in_text", "kr_rich", [s(f"{m}/paid_in_capital_raw", "7780")]),
        ("ms_face_value_negative", "kr_rich", [s(f"{m}/face_value", -100)]),
        ("ms_reference_pbr_text", "kr_rich", [s(f"{m}/reference_pbr", "1.2")]),
        ("ms_shares_basis_unknown", "kr_rich", [s(f"{m}/listed_shares", 100), s(f"{m}/shares_basis", "ALL")]),
        ("ms_shares_basis_list", "kr_rich", [s(f"{m}/listed_shares", 100),
                                             s(f"{m}/shares_basis", ["COMMON_LISTED"])]),
        ("ms_currency_unknown", "kr_rich", [s(f"{m}/price_currency", "EUR")]),
        ("ms_session_blank", "kr_rich", [s(f"{m}/price_session", " ")]),
        ("ms_expected_session_number", "kr_rich", [s(f"{m}/expected_session", 1)]),
        ("ms_status_unknown", "kr_rich", [s(f"{m}/price_status", "STALE")]),
        ("ms_price_source_blank", "kr_rich", [s(f"{m}/price_source", "")]),
        ("ms_provider_asof_naive", "kr_rich", [s(f"{m}/provider_asof", "2026-07-30T00:00:00")]),
        ("ms_regular_close_zero", "kr_rich", [s(f"{m}/regular_close", 0.0)]),
        ("ms_completed_close_no_basis", "kr_rich", [s(f"{m}/completed_close", 70100.0)]),
        ("ms_completed_close_zero", "kr_rich", [s(f"{m}/completed_close", -1)]),
        ("ms_completed_close_with_basis", "real_us_aapl", [s(f"{m}/completed_close", 336.64)]),
        ("ms_shares_half", "kr_rich", [s(f"{m}/listed_shares", 100)]),
        ("ms_shares_pair_ok", "kr_rich", [s(f"{m}/listed_shares", 100), s(f"{m}/shares_basis", "COMMON_LISTED")]),
        ("ms_basis_after_price", "real_us_aapl", [s(f"{m}/price_as_of", "2026-10-11T12:00:00+00:00")]),
    ]


def candidate_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    aapl = base("real_us_aapl")
    price = section_index(aapl, "price_bars")
    v1 = {"candidate_id": "cand-1", "scan_run_id": "scan-1", "candidate_pit_cutoff": "2026-10-11T00:00:00+00:00",
          "input_revision": "cand-input-1", "interpretation": "LATER_RESEARCH_FROM_CANDIDATE_INPUTS",
          "schema_version": "candidate_analysis_source.v1"}
    pins = [a(f"/evidence/sections/{price}/member_revisions", pin) for pin in ("cand-input-1", "cand-1", "scan-1")]
    m = "/market_snapshot/candidate_source"

    def v1_with(**changes: Any) -> list[dict[str, Any]]:
        row = {**v1, **changes}
        return [*pins, s(m, {key: value for key, value in row.items() if value is not ...})]

    kr = base("daily_basis_reprocessing")
    basis = kr["market_snapshot"]["daily_basis"]
    supply = section_index(kr, "price_supply")

    def v2_doc(**changes: Any) -> dict[str, Any]:
        doc = {"candidate_id": "cand-2", "scan_run_id": "scan-2", "candidate_pit_cutoff": "2026-07-30T00:00:00+00:00",
               "bar_revision": basis["source_bar_revision"], "current_price": 70100.0,
               "current_price_asof": "2026-07-30T00:00:00+00:00", "market_cap_krw": None, "supply_snapshot": None}
        doc.update(changes)
        return doc

    def v2(document: Any = None, text: str | None = None, revision: str | None = None,
           **source: Any) -> list[dict[str, Any]]:
        canonical = text if text is not None else _canonical(document if document is not None else v2_doc())
        pin = revision or "candidate_pin_" + _sha(canonical)[:24]
        row = {"candidate_id": "cand-2", "scan_run_id": "scan-2", "candidate_pit_cutoff": "2026-07-30T00:00:00+00:00",
               "input_revision": pin, "interpretation": "LATER_RESEARCH_FROM_CANDIDATE_INPUTS",
               "schema_version": "candidate_analysis_source.v2", "input_document": canonical, **source}
        return [*(a(f"/evidence/sections/{supply}/member_revisions", value) for value in (pin, "cand-2", "scan-2")),
                s(m, row)]

    v2_on_us = [*pins, s(m, {**v1, "schema_version": "candidate_analysis_source.v2",
                             "input_document": _canonical(v2_doc(candidate_id="cand-1", scan_run_id="scan-1",
                                                                 candidate_pit_cutoff=v1["candidate_pit_cutoff"])),
                             "input_revision": "candidate_pin_" + _sha(_canonical(v2_doc(
                                 candidate_id="cand-1", scan_run_id="scan-1",
                                 candidate_pit_cutoff=v1["candidate_pit_cutoff"])))[:24]})]
    v2_on_us += [a(f"/evidence/sections/{price}/member_revisions", "candidate_pin_" + _sha(_canonical(v2_doc(
        candidate_id="cand-1", scan_run_id="scan-1", candidate_pit_cutoff=v1["candidate_pit_cutoff"])))[:24])]
    return [
        ("cand_v1_ok", "real_us_aapl", v1_with()),
        ("cand_not_object", "real_us_aapl", [s(m, "candidate")]),
        ("cand_incomplete", "real_us_aapl", v1_with(interpretation=...)),
        ("cand_id_blank", "real_us_aapl", v1_with(candidate_id=" ")),
        ("cand_scan_missing_value", "real_us_aapl", v1_with(scan_run_id=None)),
        ("cand_revision_number", "real_us_aapl", v1_with(input_revision=7)),
        ("cand_cutoff_naive", "real_us_aapl", v1_with(candidate_pit_cutoff="2026-10-11T00:00:00")),
        ("cand_schema_unknown", "real_us_aapl", v1_with(schema_version="candidate_analysis_source.v3")),
        ("cand_schema_list", "real_us_aapl", v1_with(schema_version=["candidate_analysis_source.v1"])),
        ("cand_interpretation", "real_us_aapl", v1_with(interpretation="LIVE_DECISION")),
        ("cand_v1_document", "real_us_aapl", v1_with(input_document="{}")),
        ("cand_no_basis", "kr_rich", [s(m, v1)]),
        ("cand_after_price", "real_us_aapl", v1_with(candidate_pit_cutoff="2026-10-12T00:00:00+00:00")),
        ("cand_unpinned", "real_us_aapl", [s(m, v1)]),
        ("cand_v2_ok", "daily_basis_reprocessing", v2()),
        ("cand_v2_document_blank", "daily_basis_reprocessing", v2(text=" ", revision="candidate_pin_x")),
        ("cand_v2_document_missing", "daily_basis_reprocessing", [
            *v2(text="{}", revision="candidate_pin_x")[:-1],
            s(m, {key: value for key, value in v2()[-1]["value"].items() if key != "input_document"})]),
        ("cand_v2_not_json", "daily_basis_reprocessing", v2(text="{", revision="candidate_pin_x")),
        ("cand_v2_noncanonical", "daily_basis_reprocessing", v2(text=json.dumps(v2_doc(), sort_keys=True))),
        ("cand_v2_not_object", "daily_basis_reprocessing", v2(text="[1]")),
        ("cand_v2_fingerprint", "daily_basis_reprocessing", v2(revision="candidate_pin_000000000000000000000000")),
        ("cand_v2_identity", "daily_basis_reprocessing", v2(document=v2_doc(candidate_id="cand-other"))),
        ("cand_v2_keys", "daily_basis_reprocessing", v2(document={**v2_doc(), "extra": 1})),
        ("cand_v2_bar_blank", "daily_basis_reprocessing", v2(document=v2_doc(bar_revision=" "))),
        ("cand_v2_clock_naive", "daily_basis_reprocessing", v2(document=v2_doc(
            current_price_asof="2026-07-30T00:00:00"))),
        ("cand_v2_price_zero", "daily_basis_reprocessing", v2(document=v2_doc(current_price=0))),
        ("cand_v2_price_null", "daily_basis_reprocessing", v2(document=v2_doc(current_price=None))),
        ("cand_v2_cap_negative", "daily_basis_reprocessing", v2(document=v2_doc(market_cap_krw=-1.0))),
        ("cand_v2_cap_ok", "daily_basis_reprocessing", v2(document=v2_doc(market_cap_krw=4.0e14))),
        ("cand_v2_supply_text", "daily_basis_reprocessing", v2(document=v2_doc(supply_snapshot="supply"))),
        ("cand_v2_supply_bad", "daily_basis_reprocessing", v2(document=v2_doc(supply_snapshot={
            "data_date": "2026-07-29", "observed_at": "2026-07-30T00:00:00+00:00", "source_unit": "KRW",
            "source_revision": "own:1"}))),
        ("cand_v2_on_us", "real_us_aapl", v2_on_us),
        ("cand_v2_price_differs", "daily_basis_reprocessing", v2(document=v2_doc(current_price=70000.0))),
        ("cand_v2_bar_differs", "daily_basis_reprocessing", v2(document=v2_doc(bar_revision="krx:other"))),
        ("cand_v2_chart_after", "daily_basis_reprocessing", v2(
            document=v2_doc(candidate_pit_cutoff="2026-07-29T23:00:00+00:00"),
            candidate_pit_cutoff="2026-07-29T23:00:00+00:00")),
    ]


def supply_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    rich = base("kr_rich")
    own = section_index(rich, "ownership")
    pin = [s(f"/evidence/sections/{own}/health", "LIVE"), s(f"/evidence/sections/{own}/revision", "own:1"),
           s(f"/evidence/sections/{own}/as_of", "2026-07-30T00:00:00+00:00")]
    ok = {"data_date": "2026-07-29", "observed_at": "2026-07-30T00:00:00+00:00", "source_unit": "KRW",
          "source_revision": "own:1", "foreign_net_buy": 1.0, "institution_net_buy": None}

    def with_(**changes: Any) -> list[dict[str, Any]]:
        return [*pin, s("/supply_snapshot", {**ok, **changes})]
    return [
        ("supply_ok", "kr_rich", with_()),
        ("supply_not_object", "kr_rich", [*pin, s("/supply_snapshot", ["supply"])]),
        ("supply_date_blank", "kr_rich", with_(data_date="")),
        ("supply_date_number", "kr_rich", with_(data_date=20260729)),
        ("supply_date_noncanonical", "kr_rich", with_(data_date="2026-7-29")),
        ("supply_date_invalid", "kr_rich", with_(data_date="2026-02-30")),
        ("supply_observed_naive", "kr_rich", with_(observed_at="2026-07-30T00:00:00")),
        ("supply_unit_unknown", "kr_rich", with_(source_unit="USD")),
        ("supply_unit_list", "kr_rich", with_(source_unit=["KRW"])),
        ("supply_revision_blank", "kr_rich", with_(source_revision=" ")),
        ("supply_net_text", "kr_rich", with_(foreign_net_buy="1")),
        ("supply_no_net", "kr_rich", with_(foreign_net_buy=None)),
        ("supply_unpinned", "kr_rich", with_(source_revision="own:other")),
        ("supply_ownership_unsupported", "kr_rich", [s("/supply_snapshot", ok)]),
    ]


def short_interest_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    pin = [a("/evidence/sections", _live("short", "short:1", "2026-07-30T00:00:00+00:00"))]
    ok = {"data_date": "2026-07-23", "observed_at": "2026-07-30T00:00:00+00:00", "source_revision": "short:1",
          "short_ratio_pct": 0.5}

    def with_(**changes: Any) -> list[dict[str, Any]]:
        row = {**ok, **changes}
        return [*pin, s("/short_interest", {key: value for key, value in row.items() if value is not ...})]
    return [
        ("short_ok", "kr_rich", with_()),
        ("short_not_object", "kr_rich", [*pin, s("/short_interest", "short")]),
        ("short_date_invalid", "kr_rich", with_(data_date="2026-02-30")),
        ("short_date_noncanonical", "kr_rich", with_(data_date="2026-7-23")),
        ("short_observed_bad", "kr_rich", with_(observed_at="week 30")),
        ("short_revision_blank", "kr_rich", with_(source_revision="")),
        ("short_ratio_missing", "kr_rich", with_(short_ratio_pct=...)),
        ("short_ratio_negative", "kr_rich", with_(short_ratio_pct=-0.1)),
        ("short_ratio_text", "kr_rich", with_(short_ratio_pct="0.5")),
        ("short_balance_negative", "kr_rich", with_(balance_qty=-1)),
        ("short_rel_text", "kr_rich", with_(rel_change_pct="1")),
        ("short_denominator_zero", "kr_rich", with_(ratio_denominator_qty=0, ratio_denominator_date="2026-07-23",
                                                    ratio_denominator_basis="SEC")),
        ("short_denominator_date", "kr_rich", with_(ratio_denominator_qty=10, ratio_denominator_date="2026-7-23",
                                                    ratio_denominator_basis="SEC")),
        ("short_denominator_basis_blank", "kr_rich", with_(ratio_denominator_qty=10,
                                                           ratio_denominator_date="2026-07-23",
                                                           ratio_denominator_basis=" ")),
        ("short_change_basis_number", "kr_rich", with_(change_basis=5)),
        ("short_denominator_partial", "kr_rich", with_(ratio_denominator_qty=10)),
        ("short_denominator_ok", "kr_rich", with_(ratio_denominator_qty=10, ratio_denominator_date="2026-07-23",
                                                  ratio_denominator_basis="SEC")),
        ("short_cover_text", "kr_rich", with_(cover_signal="yes")),
        ("short_unpinned", "kr_rich", with_(source_revision="short:other")),
    ]


def valuation_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    v = "/valuation"
    receipt = {"schema": "valuation_input_receipt.v1", "rule_version": "valuation-inputs.v1.native_periods",
               "market": "KR", "instrument_id": "005930",
               "quote": {"price": 100.0, "bar_revision": "krx:005930:2026-07-29", "currency": "KRW"},
               "metrics": {"per": {"value": 10.0, "state": "OBSERVED", "method": "price_over_eps", "inputs": ["eps"],
                                   "reason": None},
                           "pbr": {"value": 1.2, "state": "OBSERVED", "method": "price_over_bps", "inputs": [],
                                   "reason": None},
                           "bps": {"value": None, "state": "NOT_READY", "method": "equity_over_shares",
                                   "inputs": [], "reason": "shares missing"},
                           "eps": {"value": 10.0, "state": "OBSERVED", "method": "ttm", "inputs": [],
                                   "reason": None}}}

    def with_receipt(stored: Any = None, view: Any = None, text: str | None = None, sha: str | None = None,
                     extra: dict[str, Any] | None = None, **valuation: Any) -> list[dict[str, Any]]:
        body = receipt if stored is None else stored
        source = text if text is not None else json.dumps(body, ensure_ascii=False)
        digest = sha or _sha(source)
        shown = view if view is not None else body
        edits = [s(f"{v}/input_receipt", {"source_utf8": source, "sha256": digest, "receipt": shown, **(extra or {})}),
                 s(f"{v}/fundamentals_revision", "valuation_inputs:" + digest)]
        return edits + [s(f"{v}/{key}", value) for key, value in valuation.items()]

    def metric(name: str, **row: Any) -> dict[str, Any]:
        out = copy.deepcopy(receipt)
        out["metrics"][name].update(row)
        return out
    return [
        ("val_not_object", "kr_rich", [s(v, "valuation")]),
        ("val_as_of_naive", "kr_rich", [s(f"{v}/as_of", "2026-07-30T00:00:00")]),
        ("val_price_zero", "kr_rich", [s(f"{v}/price", 0)]),
        ("val_price_null", "kr_rich", [s(f"{v}/price", None)]),
        ("val_price_revision_blank", "kr_rich", [s(f"{v}/price_revision", " ")]),
        ("val_fundamentals_missing", "kr_rich", [d(f"{v}/fundamentals_revision")]),
        ("val_eps_text", "kr_rich", [s(f"{v}/eps", "10")]),
        ("val_pbr_bool", "kr_rich", [s(f"{v}/pbr", True)]),
        ("val_shares_zero", "kr_rich", [s(f"{v}/shares_outstanding", 0), s(f"{v}/shares_basis", "COMMON_LISTED")]),
        ("val_kis_reference_text", "kr_rich", [s(f"{v}/kis_reference_pbr", "1.1")]),
        ("val_net_debt_text", "kr_rich", [s(f"{v}/net_debt", "1")]),
        ("val_shares_basis_unknown", "kr_rich", [s(f"{v}/shares_outstanding", 100), s(f"{v}/shares_basis", "ALL")]),
        ("val_shares_basis_list", "kr_rich", [s(f"{v}/shares_outstanding", 100),
                                              s(f"{v}/shares_basis", ["COMMON_LISTED"])]),
        ("val_shares_basis_blank_with_receipt", "kr_rich", with_receipt(shares_outstanding=100, shares_basis=" ")),
        ("val_shares_half", "kr_rich", [s(f"{v}/shares_outstanding", 100)]),
        ("val_bps_without_shares", "kr_rich", [s(f"{v}/bps", 80.0)]),
        ("val_bps_kis", "kr_rich", [s(f"{v}/bps", 80.0), s(f"{v}/bps_source", "kis")]),
        ("val_bps_with_shares", "kr_rich", [s(f"{v}/bps", 80.0), s(f"{v}/shares_outstanding", 100),
                                            s(f"{v}/shares_basis", "COMMON_LISTED")]),
        ("val_deviation_half", "kr_rich", [s(f"{v}/pbr_reference_deviation_pct", 1.0)]),
        ("val_deviation_no_reference", "kr_rich", [s(f"{v}/pbr_reference_deviation_pct", 1.0),
                                                   s(f"{v}/pbr_reference_mismatch", False)]),
        ("val_deviation_ok", "kr_rich", [s(f"{v}/pbr_reference_deviation_pct", 1.0),
                                         s(f"{v}/pbr_reference_mismatch", 0), s(f"{v}/kis_reference_pbr", 1.1)]),
        ("val_gap_unknown_metric", "kr_rich", [s(f"{v}/basis_gaps", {"roe": {"code": "C", "detail": "d"}})]),
        ("val_gap_code_blank", "kr_rich", [s(f"{v}/basis_gaps", {"bps": {"code": "", "detail": "d"}})]),
        ("val_gap_detail_missing", "kr_rich", [s(f"{v}/basis_gaps", {"bps": {"code": "C"}})]),
        ("val_gap_with_value", "kr_rich", [s(f"{v}/basis_gaps", {"per": {"code": "C", "detail": "d"}})]),
        ("val_gap_ok", "kr_rich", [s(f"{v}/basis_gaps", {"bps": {"code": "SHARES_MISSING", "detail": "d"}})]),
        ("val_gap_not_object", "kr_rich", [s(f"{v}/basis_gaps", {"bps": "missing"})]),
        ("val_gaps_list", "kr_rich", [s(f"{v}/basis_gaps", ["bps"])]),
        ("val_gaps_empty_list", "kr_rich", [s(f"{v}/basis_gaps", [])]),
        ("val_source_unknown", "kr_rich", [s(f"{v}/pbr_source", "manual")]),
        ("val_source_list", "kr_rich", [s(f"{v}/pbr_source", ["self"])]),
        ("val_bps_source_without_bps", "kr_rich", [s(f"{v}/bps_source", "self")]),
        ("val_pbr_source_without_pbr", "kr_rich", [s(f"{v}/pbr", None)]),
        ("val_fundamentals_unpinned_kis", "kr_rich", [s(f"{v}/fundamentals_revision", "kis:other")]),
        ("val_receipt_ok", "kr_rich", with_receipt()),
        ("val_receipt_not_object", "kr_rich", [s(f"{v}/input_receipt", "receipt")]),
        ("val_receipt_hash", "kr_rich", with_receipt(sha="0" * 64)),
        ("val_receipt_source_number", "kr_rich", [s(f"{v}/input_receipt", {"source_utf8": 1, "sha256": "x",
                                                                           "receipt": {}})]),
        ("val_receipt_not_json", "kr_rich", with_receipt(text="{receipt")),
        ("val_receipt_unsupported", "kr_rich", with_receipt(stored={**receipt, "schema": "valuation_input_receipt.v0"})),
        ("val_receipt_market_list", "kr_rich", with_receipt(stored={**receipt, "market": ["KR"]})),
        ("val_receipt_instrument_blank", "kr_rich", with_receipt(stored={**receipt, "instrument_id": ""})),
        ("val_receipt_metrics_keys", "kr_rich", with_receipt(stored={**receipt, "metrics": {
            key: value for key, value in receipt["metrics"].items() if key != "bps"}})),
        ("val_receipt_metric_missing", "kr_rich", with_receipt(stored={**receipt, "metrics": {
            **receipt["metrics"], "per": "10"}})),
        ("val_receipt_metric_value_text", "kr_rich", with_receipt(stored=metric("per", value="10"))),
        ("val_receipt_metric_state", "kr_rich", with_receipt(stored=metric("per", state="NOT_READY"))),
        ("val_receipt_metric_method_blank", "kr_rich", with_receipt(stored=metric("pbr", method=""))),
        ("val_receipt_metric_reason_number", "kr_rich", with_receipt(stored=metric("bps", reason=5))),
        ("val_receipt_view", "kr_rich", with_receipt(view={**receipt, "market": "US"})),
        ("val_receipt_view_float", "kr_rich", with_receipt(view=metric("per", value=10))),
        ("val_receipt_extra_key", "kr_rich", with_receipt(extra={"note": "x"})),
        ("val_receipt_outcome", "kr_rich", with_receipt(per=11.0)),
        ("val_receipt_quote_price", "kr_rich", with_receipt(price=101.0)),
        ("val_receipt_other_instrument", "kr_rich", with_receipt(stored={**receipt, "instrument_id": "000660"})),
        ("val_receipt_shares_without_bps", "kr_rich", with_receipt(shares_outstanding=100,
                                                                    shares_basis="COMMON_LISTED")),
    ]


def technical_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    t = "/technicals"
    return [
        ("tech_not_object", "kr_rich", [s(t, "technicals")]),
        ("tech_as_of_naive", "kr_rich", [s(f"{t}/as_of", "2026-07-30T00:00:00")]),
        ("tech_price_zero", "kr_rich", [s(f"{t}/price", 0)]),
        ("tech_bar_blank", "kr_rich", [s(f"{t}/bar_revision", " ")]),
        ("tech_bar_count_zero", "kr_rich", [s(f"{t}/bar_count", 0)]),
        ("tech_bar_count_bool", "kr_rich", [s(f"{t}/bar_count", True)]),
        ("tech_atr_negative", "kr_rich", [s(f"{t}/atr14", -1.0)]),
        ("tech_rsi_high", "kr_rich", [s(f"{t}/rsi14", 100.5)]),
        ("tech_rsi_text", "kr_rich", [s(f"{t}/rsi14", "40")]),
        ("tech_sma_text", "kr_rich", [s(f"{t}/sma5", "1")]),
        ("tech_sma_zero", "kr_rich", [s(f"{t}/sma240", 0)]),
        ("tech_bb_lower_text", "kr_rich", [s(f"{t}/bb_lower", "1")]),
        ("tech_bb_partial", "kr_rich", [s(f"{t}/bb_mid", 10.0)]),
        ("tech_bb_unordered", "kr_rich", [s(f"{t}/bb_lower", 11.0), s(f"{t}/bb_mid", 10.0), s(f"{t}/bb_upper", 12.0)]),
        ("tech_bb_negative_lower", "kr_rich", [s(f"{t}/bb_lower", -1.0), s(f"{t}/bb_mid", 10.0),
                                               s(f"{t}/bb_upper", 21.0)]),
        ("tech_range_inverted", "kr_rich", [s(f"{t}/high_252", 10.0), s(f"{t}/low_252", 20.0)]),
        ("tech_prior_text", "kr_rich", [s(f"{t}/prior_high", "1")]),
        ("tech_prior_partial", "kr_rich", [s(f"{t}/prior_high", 101.0)]),
        ("tech_prior_inverted", "kr_rich", [s(f"{t}/prior_high", 99.0), s(f"{t}/prior_low", 101.0)]),
        ("tech_bucket_unknown", "kr_rich", [s(f"{t}/supply_bucket", "MEDIUM")]),
        ("tech_strength_high", "kr_rich", [s(f"{t}/supply_zone_strength", 1.5)]),
        ("tech_strength_zero", "kr_rich", [s(f"{t}/supply_zone_strength", 0)]),
        ("tech_zone_partial", "kr_rich", [s(f"{t}/supply_bucket", "HEAVY"), s(f"{t}/supply_zone_lo", 110.0)]),
        ("tech_zone_inverted", "kr_rich", [s(f"{t}/supply_bucket", "HEAVY"), s(f"{t}/supply_zone_lo", 120.0),
                                           s(f"{t}/supply_zone_hi", 110.0), s(f"{t}/supply_zone_strength", 0.2)]),
        ("tech_zone_clear", "kr_rich", [s(f"{t}/supply_bucket", "CLEAR"), s(f"{t}/supply_zone_lo", 110.0),
                                        s(f"{t}/supply_zone_hi", 120.0), s(f"{t}/supply_zone_strength", 0.2)]),
        ("tech_heavy_no_zone", "kr_rich", [s(f"{t}/supply_bucket", "LIGHT")]),
        ("tech_zone_ok", "kr_rich", [s(f"{t}/supply_bucket", "HEAVY"), s(f"{t}/supply_zone_lo", 110.0),
                                     s(f"{t}/supply_zone_hi", 120.0), s(f"{t}/supply_zone_strength", 0.2)]),
        ("tech_vp_partial", "kr_rich", [s(f"{t}/vp_poc", 100.0)]),
        ("tech_vp_unordered", "kr_rich", [s(f"{t}/vp_poc", 100.0), s(f"{t}/vp_vah", 90.0), s(f"{t}/vp_val", 80.0)]),
        ("tech_swing_inverted", "kr_rich", [s(f"{t}/swing_support", 120.0), s(f"{t}/swing_resistance", 110.0)]),
        ("tech_beta_text", "kr_rich", [s(f"{t}/beta", "1")]),
        ("tech_vol_negative", "kr_rich", [s(f"{t}/realized_vol_annual_pct", -0.1)]),
        ("tech_window_zero", "kr_rich", [s(f"{t}/beta_window_days", 0)]),
        ("tech_sample_float", "kr_rich", [s(f"{t}/beta_sample", 60.0)]),
        ("tech_benchmark_blank", "kr_rich", [s(f"{t}/beta_benchmark", " ")]),
        ("tech_beta_partial", "kr_rich", [s(f"{t}/beta", 1.0)]),
        ("tech_residual_no_beta", "kr_rich", [s(f"{t}/residual_vol_annual_pct", 20.0)]),
        ("tech_sample_exceeds", "kr_rich", [s(f"{t}/beta", 1.0), s(f"{t}/beta_window_days", 60),
                                            s(f"{t}/beta_sample", 61), s(f"{t}/beta_benchmark", "KOSPI")]),
        ("tech_beta_ok", "kr_rich", [s(f"{t}/beta", 1.0), s(f"{t}/beta_window_days", 60), s(f"{t}/beta_sample", 60),
                                     s(f"{t}/beta_benchmark", "KOSPI"), s(f"{t}/residual_vol_annual_pct", 20.0)]),
        ("tech_basis_after_cutoff", "real_us_aapl", [s(f"{t}/as_of", "2026-10-11T12:00:00+00:00")]),
        ("tech_basis_not_ready", "real_us_aapl", [s(f"{t}/daily_basis/status", "NOT_READY")]),
        ("tech_basis_bar_differs", "real_us_aapl", [s(f"{t}/bar_revision", "bars_d6692d94cc8ebbc144f0cd4b")]),
    ]


def consensus_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    c0 = "/consensus"
    o = f"{c0}/opinions/0"
    doc = base("dart_cash_derivation")
    rec = {"period": "2026-07-01", "strong_buy": 1, "buy": 2, "hold": 0, "sell": 0, "strong_sell": 0}
    return [
        ("cons_not_object", "dart_cash_derivation", [s(c0, "consensus")]),
        ("cons_opinions_missing", "dart_cash_derivation", [d(f"{c0}/opinions")]),
        ("cons_recs_dict", "dart_cash_derivation", [s(f"{c0}/recommendations", {"a": 1})]),
        ("opinion_not_object", "dart_cash_derivation", [s(o, "opinion")]),
        ("opinion_date_bad", "dart_cash_derivation", [s(f"{o}/date", "2026/07/29")]),
        ("opinion_firm_blank", "dart_cash_derivation", [s(f"{o}/firm", " ")]),
        ("opinion_text_missing", "dart_cash_derivation", [d(f"{o}/opinion")]),
        ("opinion_change_unknown", "dart_cash_derivation", [s(f"{o}/change", "UPGRADED")]),
        ("opinion_change_list", "dart_cash_derivation", [s(f"{o}/change", ["CHANGED"])]),
        ("opinion_code_blank", "dart_cash_derivation", [s(f"{o}/opinion_code", "")]),
        ("opinion_new_with_prior", "dart_cash_derivation", [s(f"{o}/change", "NEW")]),
        ("opinion_changed_without_prior", "dart_cash_derivation", [s(f"{o}/prior_opinion", None)]),
        ("opinion_maintained_different", "dart_cash_derivation", [s(f"{o}/change", "MAINTAINED")]),
        ("opinion_changed_same", "dart_cash_derivation", [c(f"{o}/prior_opinion", f"{o}/opinion")]),
        ("opinion_target_zero", "dart_cash_derivation", [s(f"{o}/target_price", 0)]),
        ("opinion_divergence_text", "dart_cash_derivation", [s(f"{o}/divergence_pct", "-26.2")]),
        ("cons_as_of_naive", "dart_cash_derivation", [s(f"{c0}/as_of", "2026-07-30T00:00:00")]),
        ("cons_revision_blank", "dart_cash_derivation", [s(f"{c0}/source_revision", "")]),
        ("cons_window_bad", "dart_cash_derivation", [s(f"{c0}/window_start", "2025-7-30")]),
        ("cons_window_inverted", "dart_cash_derivation", [s(f"{c0}/window_start", "2026-08-01")]),
        ("cons_empty", "dart_cash_derivation", [s(f"{c0}/opinions", []), s(f"{c0}/target_price_avg", None)]),
        ("cons_aggregate_only", "dart_cash_derivation", [s(f"{c0}/opinions", []), s(f"{c0}/target_price_avg", None),
                                                         s(f"{c0}/aggregate_opinion_score", 4.2)]),
        ("cons_order", "dart_cash_derivation", [s(f"{c0}/opinions", list(reversed(doc["consensus"]["opinions"])))]),
        ("cons_sources_blank", "dart_cash_derivation", [s(f"{c0}/sources", [" "])]),
        ("cons_sources_repeat", "dart_cash_derivation", [s(f"{c0}/sources", ["kis", "kis"])]),
        ("cons_sources_null", "dart_cash_derivation", [s(f"{c0}/sources", None)]),
        ("cons_latest_bad", "dart_cash_derivation", [s(f"{c0}/latest_date", "2026-07-32")]),
        ("cons_changed_negative", "dart_cash_derivation", [s(f"{c0}/changed_count", -1)]),
        ("cons_changed_null", "dart_cash_derivation", [s(f"{c0}/changed_count", None)]),
        ("cons_firm_count_bool", "dart_cash_derivation", [s(f"{c0}/firm_count", True)]),
        ("cons_summary_revision_blank", "dart_cash_derivation", [s(f"{c0}/target_summary_revision", " ")]),
        ("cons_adopted_exceeds", "dart_cash_derivation", [s(f"{c0}/adopted_target_firm_count", 3)]),
        ("cons_adopted_without_sample", "dart_cash_derivation", [s(f"{c0}/target_price_sample", None)]),
        ("cons_avg_zero", "dart_cash_derivation", [s(f"{c0}/target_price_avg", 0)]),
        ("cons_aggregate_text", "dart_cash_derivation", [s(f"{c0}/aggregate_opinion_score", "4")]),
        ("cons_low_above_high", "dart_cash_derivation", [s(f"{c0}/target_price_low", 110000.0)]),
        ("cons_stale_with_stats", "dart_cash_derivation", [s(f"{c0}/targets_stale", True)]),
        ("cons_row_cap_text", "dart_cash_derivation", [s(f"{c0}/row_cap_reached", "yes")]),
        ("rec_ok", "dart_cash_derivation", [s(f"{c0}/recommendations", [rec])]),
        ("rec_not_object", "dart_cash_derivation", [s(f"{c0}/recommendations", ["rec"])]),
        ("rec_period_bad", "dart_cash_derivation", [s(f"{c0}/recommendations", [{**rec, "period": "2026-07"}])]),
        ("rec_count_negative", "dart_cash_derivation", [s(f"{c0}/recommendations", [{**rec, "buy": -1}])]),
        ("rec_count_bool", "dart_cash_derivation", [s(f"{c0}/recommendations", [{**rec, "hold": False}])]),
        ("rec_order", "dart_cash_derivation", [s(f"{c0}/recommendations", [rec, {**rec, "period": "2026-07-02"}])]),
        ("rec_null_with_reason", "dart_cash_derivation",
         [s(f"{c0}/recommendations", [{**rec, "sell": None, "blank_reason": "원문에 sell 카운트가 없음"}])]),
        ("rec_absent_with_reason", "dart_cash_derivation",
         [s(f"{c0}/recommendations", [{k: v for k, v in {**rec, "blank_reason": "원문에 hold 없음"}.items() if k != "hold"}])]),
        ("rec_null_without_reason", "dart_cash_derivation", [s(f"{c0}/recommendations", [{**rec, "sell": None}])]),
        ("rec_reason_without_null", "dart_cash_derivation", [s(f"{c0}/recommendations", [{**rec, "blank_reason": "x"}])]),
        ("rec_reason_blank", "dart_cash_derivation",
         [s(f"{c0}/recommendations", [{**rec, "sell": None, "blank_reason": " "}])]),
        ("rec_reason_number", "dart_cash_derivation",
         [s(f"{c0}/recommendations", [{**rec, "sell": None, "blank_reason": 3}])]),
        ("cons_unpinned", "dart_cash_derivation", [s(f"{c0}/source_revision", "rev:other")]),
    ]


def investor_flow_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    f = "/investor_flow"
    r = f"{f}/rows/0"
    return [
        ("inv_not_object", "dart_cash_derivation", [s(f, ["flow"])]),
        ("inv_rows_missing", "dart_cash_derivation", [d(f"{f}/rows")]),
        ("inv_row_not_object", "dart_cash_derivation", [s(r, "row")]),
        ("inv_row_date_bad", "dart_cash_derivation", [s(f"{r}/date", "2026-07-29T00:00:00")]),
        ("inv_row_close_zero", "dart_cash_derivation", [s(f"{r}/close", 0)]),
        ("inv_row_volume_text", "dart_cash_derivation", [s(f"{r}/volume", "1")]),
        ("inv_row_metric_text", "dart_cash_derivation", [s(f"{r}/foreign_net_qty", "1")]),
        ("inv_as_of_naive", "dart_cash_derivation", [s(f"{f}/as_of", "2026-07-30T00:00:00")]),
        ("inv_revision_blank", "dart_cash_derivation", [s(f"{f}/source_revision", " ")]),
        ("inv_source_blank", "dart_cash_derivation", [s(f"{f}/source", "")]),
        ("inv_rows_empty", "dart_cash_derivation", [s(f"{f}/rows", [])]),
        ("inv_rows_repeat", "dart_cash_derivation", [c(f"{f}/rows/1/date", f"{r}/date")]),
        ("inv_value_unit", "dart_cash_derivation", [s(f"{f}/value_unit", "USD")]),
        ("inv_value_unit_null", "dart_cash_derivation", [s(f"{f}/value_unit", None)]),
        ("inv_qty_unit", "dart_cash_derivation", [s(f"{f}/qty_unit", "LOTS")]),
        ("inv_decomposed_text", "dart_cash_derivation", [s(f"{f}/decomposed", "yes")]),
        ("inv_unpinned", "dart_cash_derivation", [s(f"{f}/source_revision", "rev:other")]),
    ]


def short_flow_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    f = "/short_flow"
    sale = f"{f}/sale_rows/0"
    loan = f"{f}/loan_rows/0"
    doc = base("dart_cash_derivation")
    return [
        ("sf_not_object", "dart_cash_derivation", [s(f, "flow")]),
        ("sf_rows_not_list", "dart_cash_derivation", [s(f"{f}/sale_rows", {"a": 1})]),
        ("sf_rows_null", "dart_cash_derivation", [s(f"{f}/loan_rows", None)]),
        ("sale_not_object", "dart_cash_derivation", [s(sale, "row")]),
        ("sale_date_bad", "dart_cash_derivation", [s(f"{sale}/date", "2026-07-30 ")]),
        ("sale_close_zero", "dart_cash_derivation", [s(f"{sale}/close", 0)]),
        ("sale_avg_price_zero", "dart_cash_derivation", [s(f"{sale}/short_avg_price", 0)]),
        ("sale_qty_negative", "dart_cash_derivation", [s(f"{sale}/short_qty", -1)]),
        ("sale_ratio_text", "dart_cash_derivation", [s(f"{sale}/short_volume_ratio_pct", "2")]),
        ("loan_not_object", "dart_cash_derivation", [s(loan, "row")]),
        ("loan_date_bad", "dart_cash_derivation", [s(f"{loan}/date", "")]),
        ("loan_close_zero", "dart_cash_derivation", [s(f"{loan}/close", 0)]),
        ("loan_change_text", "dart_cash_derivation", [s(f"{loan}/balance_change_qty", "1")]),
        ("loan_qty_negative", "dart_cash_derivation", [s(f"{loan}/new_qty", -1)]),
        ("sf_as_of_naive", "dart_cash_derivation", [s(f"{f}/as_of", "2026-07-30T00:00:00")]),
        ("sf_revision_blank", "dart_cash_derivation", [s(f"{f}/source_revision", " ")]),
        ("sf_empty", "dart_cash_derivation", [s(f"{f}/sale_rows", []), s(f"{f}/loan_rows", [])]),
        ("sf_loan_only", "dart_cash_derivation", [s(f"{f}/sale_rows", [])]),
        ("sf_sale_repeat", "dart_cash_derivation", [a(f"{f}/sale_rows", doc["short_flow"]["sale_rows"][0])]),
        ("sf_sources_repeat", "dart_cash_derivation", [s(f"{f}/sources", ["a", "a"])]),
        ("sf_sources_text", "dart_cash_derivation", [s(f"{f}/sources", "ab")]),
        ("sf_unpinned", "dart_cash_derivation", [s(f"{f}/source_revision", "rev:other")]),
    ]


def credit_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    pin = [a("/evidence/sections", _live("credit_balance", "credit:1", "2026-07-30T00:00:00+00:00"))]
    ok = {"as_of": "2026-07-30T00:00:00+00:00", "source_revision": "credit:1", "source": "KIS",
          "rows": [{"date": "2026-07-28"}, {"date": "2026-07-29", "loan_balance_qty": 10.0,
                                            "settlement_date": "2026-07-31", "close": 70100.0}]}

    def with_(**changes: Any) -> list[dict[str, Any]]:
        return [*pin, s("/credit_balance", {**ok, **changes})]

    def row(**changes: Any) -> list[dict[str, Any]]:
        return with_(rows=[{"date": "2026-07-28"}, {"date": "2026-07-29", **changes}])
    return [
        ("credit_ok", "kr_rich", with_()),
        ("credit_not_object", "kr_rich", [*pin, s("/credit_balance", "credit")]),
        ("credit_rows_missing", "kr_rich", [*pin, s("/credit_balance", {key: value for key, value in ok.items()
                                                                        if key != "rows"})]),
        ("credit_row_not_object", "kr_rich", with_(rows=["row"])),
        ("credit_row_date_bad", "kr_rich", row(date="20260729")),
        ("credit_settlement_bad", "kr_rich", row(settlement_date="2026-07-32")),
        ("credit_close_zero", "kr_rich", row(close=0)),
        ("credit_qty_negative", "kr_rich", row(loan_new_qty=-1.0)),
        ("credit_ratio_text", "kr_rich", row(loan_balance_ratio_pct="0.36")),
        ("credit_as_of_naive", "kr_rich", with_(as_of="2026-07-30T00:00:00")),
        ("credit_revision_blank", "kr_rich", with_(source_revision="")),
        ("credit_source_blank", "kr_rich", with_(source=" ")),
        ("credit_rows_empty", "kr_rich", with_(rows=[])),
        ("credit_rows_order", "kr_rich", with_(rows=[{"date": "2026-07-29"}, {"date": "2026-07-28"}])),
        ("credit_amount_unit", "kr_rich", with_(amount_unit="KRW")),
        ("credit_unpinned", "kr_rich", with_(source_revision="credit:other")),
    ]


def derived_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    m = "/derived_metrics"
    dd = f"{m}/drawdown"
    spread = {"common_symbol": "005930", "common_price": 100.0, "preferred_symbol": "005935",
              "preferred_name": "삼성전자우", "preferred_price": 80.0,
              "preferred_price_as_of": "2026-07-30T00:00:00+00:00", "discount_pct": 20.0, "candidate_count": 1,
              "source": "kis"}
    cap = {"market_cap_krw": 4.0e14, "market_cap_revision": "cap:1", "sector": "전기전자", "sector_rank": 1,
           "sector_peer_count": 10, "rank_blank_reason": None, "rank_asof": "20260729"}

    def with_spread(**changes: Any) -> list[dict[str, Any]]:
        return [s(f"{m}/preferred_spread", {**spread, **changes}),
                s(f"{m}/blank_reasons", [["market_cap", "not_available"]])]

    def with_cap(**changes: Any) -> list[dict[str, Any]]:
        return [s(f"{m}/market_cap", {**cap, **changes}),
                s(f"{m}/blank_reasons", [["preferred_spread", "not_available"]])]
    return [
        ("dm_not_object", "kr_rich", [s(m, "derived")]),
        ("dm_blank_reasons_dict", "kr_rich", [s(f"{m}/blank_reasons", {"market_cap": "x"})]),
        ("dm_as_of_naive", "kr_rich", [s(f"{m}/as_of", "2026-07-30T00:00:00")]),
        ("dm_revision_blank", "kr_rich", [s(f"{m}/source_revision", " ")]),
        ("dm_bar_blank", "kr_rich", [s(f"{m}/bar_revision", "")]),
        ("dm_blank_pair_short", "kr_rich", [s(f"{m}/blank_reasons", [["preferred_spread"], ["market_cap", "x"]])]),
        ("dm_blank_pair_text", "kr_rich", [s(f"{m}/blank_reasons", ["preferred_spread", ["market_cap", "x"]])]),
        ("dm_blank_repeat", "kr_rich", [a(f"{m}/blank_reasons", ["market_cap", "again"])]),
        ("dm_absent_without_reason", "kr_rich", [s(f"{m}/blank_reasons", [["preferred_spread", "x"]])]),
        ("dm_present_with_reason", "kr_rich", [a(f"{m}/blank_reasons", ["drawdown", "x"])]),
        ("dd_not_object", "kr_rich", [s(dd, "drawdown")]),
        ("dd_lookback_zero", "kr_rich", [s(f"{dd}/lookback_bars", 0)]),
        ("dd_lookback_float", "kr_rich", [s(f"{dd}/lookback_bars", 750.0)]),
        ("dd_window_start_bad", "kr_rich", [s(f"{dd}/window_start_date", "2023-07-1")]),
        ("dd_window_inverted", "kr_rich", [s(f"{dd}/window_start_date", "2026-07-30")]),
        ("dd_peak_outside", "kr_rich", [s(f"{dd}/peak_close_date", "2023-06-30")]),
        ("dd_price_zero", "kr_rich", [s(f"{dd}/price", 0)]),
        ("dd_peak_high_below", "kr_rich", [s(f"{dd}/peak_high", 130.0)]),
        ("dd_peak_high_null", "kr_rich", [s(f"{dd}/peak_high", None)]),
        ("dd_pct_text", "kr_rich", [s(f"{dd}/drawdown_from_close_pct", "1")]),
        ("dd_scope_unknown", "kr_rich", [s(f"{dd}/peak_scope", "ALL_TIME")]),
        ("dd_scope_null", "kr_rich", [s(f"{dd}/peak_scope", None)]),
        ("dd_scope_absent", "kr_rich", [d(f"{dd}/peak_scope")]),
        ("spread_ok", "kr_rich", with_spread()),
        ("spread_not_object", "kr_rich", [s(f"{m}/preferred_spread", "spread"),
                                          s(f"{m}/blank_reasons", [["market_cap", "x"]])]),
        ("spread_symbol_blank", "kr_rich", with_spread(common_symbol=" ")),
        ("spread_same_symbol", "kr_rich", with_spread(preferred_symbol="005930")),
        ("spread_price_zero", "kr_rich", with_spread(common_price=0)),
        ("spread_as_of_naive", "kr_rich", with_spread(preferred_price_as_of="2026-07-30T00:00:00")),
        ("spread_discount_text", "kr_rich", with_spread(discount_pct="20")),
        ("spread_count_zero", "kr_rich", with_spread(candidate_count=0)),
        ("cap_ok", "kr_rich", with_cap()),
        ("cap_not_object", "kr_rich", [s(f"{m}/market_cap", ["cap"]),
                                       s(f"{m}/blank_reasons", [["preferred_spread", "x"]])]),
        ("cap_value_zero", "kr_rich", with_cap(market_cap_krw=0)),
        ("cap_revision_blank", "kr_rich", with_cap(market_cap_revision="")),
        ("cap_sector_blank", "kr_rich", with_cap(sector=" ")),
        ("cap_rank_zero", "kr_rich", with_cap(sector_rank=0)),
        ("cap_rank_partial", "kr_rich", with_cap(sector_peer_count=None)),
        ("cap_rank_exceeds", "kr_rich", with_cap(sector_rank=11)),
        ("cap_rank_no_asof", "kr_rich", with_cap(rank_asof=None)),
        ("cap_no_rank_no_reason", "kr_rich", with_cap(sector_rank=None, sector_peer_count=None)),
        ("cap_no_rank_with_reason", "kr_rich", with_cap(sector_rank=None, sector_peer_count=None,
                                                        rank_blank_reason="섹터 없음")),
    ]


def piotroski_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    p = "/piotroski"
    aapl = base("real_us_aapl")
    components = aapl["piotroski"]["components"]
    return [
        ("pio_not_object", "kr_rich", [s(p, "piotroski")]),
        ("pio_components_dict", "kr_rich", [s(f"{p}/components", {"ni_positive": True})]),
        ("pio_missing_text", "kr_rich", [s(f"{p}/missing_components", "roa_increase")]),
        ("pio_reasons_dict", "kr_rich", [s(f"{p}/component_reasons", {})]),
        ("pio_f_score_high", "kr_rich", [s(f"{p}/f_score", 10)]),
        ("pio_coverage_bool", "kr_rich", [s(f"{p}/coverage", True)]),
        ("pio_f_exceeds", "kr_rich", [s(f"{p}/f_score", 9), s(f"{p}/coverage", 8)]),
        ("pio_source_blank", "kr_rich", [s(f"{p}/source", " ")]),
        ("pio_prior_period_missing", "kr_rich", [d(f"{p}/prior_period")]),
        ("pio_periods_same", "kr_rich", [s(f"{p}/prior_period", "2025FY")]),
        ("pio_cfo_text", "kr_rich", [s(f"{p}/cfo_proxy_used", "no")]),
        ("pio_cfo_absent", "kr_rich", [d(f"{p}/cfo_proxy_used")]),
        ("pio_component_short", "kr_rich", [s(f"{p}/components", [["ni_positive"]])]),
        ("pio_component_text_flag", "kr_rich", [s(f"{p}/components", [["ni_positive", "true"]])]),
        ("pio_component_repeat", "kr_rich", [s(f"{p}/components", [["ni_positive", True], ["ni_positive", False]])]),
        ("pio_missing_blank", "kr_rich", [s(f"{p}/missing_components", [" "])]),
        ("pio_missing_repeat", "kr_rich", [s(f"{p}/missing_components", ["a", "a"])]),
        ("pio_sum_mismatch", "kr_rich", [s(f"{p}/components", [["ni_positive", True]])]),
        ("pio_prior_blank", "kr_rich", [s(f"{p}/prior_fundamentals_revision", " ")]),
        ("pio_metadata_without_rule", "kr_rich", [s(f"{p}/period_basis", "REPORTED_ACCOUNT_DURATIONS")]),
        ("pio_reasons_without_rule", "kr_rich", [s(f"{p}/component_reasons", [["roa_increase", "x"]])]),
        ("pio_rule_unknown", "real_us_aapl", [s(f"{p}/rule_version", "piotroski.v1")]),
        ("pio_rule_without_prior", "real_us_aapl", [s(f"{p}/prior_fundamentals_revision", None)]),
        ("pio_basis_unknown", "real_us_aapl", [s(f"{p}/period_basis", "GUESSED")]),
        ("pio_availability_coverage", "real_us_aapl", [s(f"{p}/coverage", 6)]),
        ("pio_availability_names", "real_us_aapl", [s(f"{p}/components", components[:-1])]),
        ("pio_availability_missing_met", "real_us_aapl", [s(f"{p}/components/0", ["ni_positive", True]),
                                                          s(f"{p}/missing_components",
                                                            ["ni_positive", "no_new_issuance",
                                                             "gross_margin_increase", "asset_turnover_increase"])]),
        ("pio_reasons_blank", "real_us_aapl", [s(f"{p}/component_reasons/0/1", " ")]),
        ("pio_reasons_dropped", "real_us_aapl", [d(f"{p}/component_reasons/0")]),
        ("pio_reasons_repeat", "real_us_aapl", [s(f"{p}/component_reasons/1/0", "roa_increase")]),
    ]


def governance_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    g = "/governance"
    ins = f"{g}/insider_trades/0"
    maj = f"{g}/major_holders/0"
    rep = f"{g}/repurchase_periods/0"
    prox = f"{g}/dilution_proxies/0"
    tr = f"{g}/treasury_events/0"
    dil = f"{g}/dilution_events/0"
    kr = "real_kr_005930"
    refix = "gov_material_refix"
    aapl = base("real_us_aapl")
    trades = aapl["governance"]["insider_trades"]
    return [
        ("gov_not_object", "real_us_aapl", [s(g, "governance")]),
        ("gov_blank_dict", "real_us_aapl", [s(f"{g}/blank_reasons", {"a": "b"})]),
        ("gov_axis_text", "real_us_aapl", [s(f"{g}/insider_trades", "trades")]),
        ("gov_axis_falsy", "real_us_aapl", [s(f"{g}/insider_trades", {})]),
        ("insider_not_object", "real_us_aapl", [s(ins, "trade")]),
        ("insider_filed_bad", "real_us_aapl", [s(f"{ins}/filed_date", "2026-10-8")]),
        ("insider_receipt_blank", "real_us_aapl", [s(f"{ins}/receipt_no", " ")]),
        ("insider_reporter_missing", "real_us_aapl", [d(f"{ins}/reporter")]),
        ("insider_role_blank", "real_us_aapl", [s(f"{ins}/officer_role", "")]),
        ("insider_shares_text", "real_us_aapl", [s(f"{ins}/shares_after", "1")]),
        ("insider_transaction_date_bad", "real_us_aapl", [s(f"{ins}/transaction_date", "2026-10-32")]),
        ("insider_code_blank", "real_us_aapl", [s(f"{ins}/transaction_code", " ")]),
        ("insider_nature_unknown", "real_us_aapl", [s(f"{ins}/ownership_nature", "BENEFICIAL")]),
        ("insider_nature_list", "real_us_aapl", [s(f"{ins}/ownership_nature", ["DIRECT"])]),
        ("insider_derivative_text", "real_us_aapl", [s(f"{ins}/derivative", "no")]),
        ("major_not_object", "real_us_aapl", [s(maj, "holder")]),
        ("major_filed_bad", "real_us_aapl", [s(f"{maj}/filed_date", "2026/04/29")]),
        ("major_receipt_blank", "real_us_aapl", [s(f"{maj}/receipt_no", "")]),
        ("major_reporter_blank", "real_us_aapl", [s(f"{maj}/reporter", " ")]),
        ("major_report_type_blank", "real_us_aapl", [s(f"{maj}/report_type", "")]),
        ("major_shares_text", "real_us_aapl", [s(f"{maj}/shares", "1")]),
        ("major_event_date_bad", "real_us_aapl", [s(f"{maj}/event_date", "2026-03-31T00:00:00")]),
        ("major_cik_zero", "real_us_aapl", [s(f"{maj}/issuer_cik", 0)]),
        ("major_cik_text", "real_us_aapl", [s(f"{maj}/issuer_cik", "320193")]),
        ("major_cik_bool", "real_us_aapl", [s(f"{maj}/issuer_cik", True)]),
        ("treasury_kind_unknown", kr, [s(f"{tr}/kind", "CANCELLATION")]),
        ("treasury_filed_bad", kr, [s(f"{tr}/filed_date", "")]),
        ("treasury_receipt_blank", kr, [s(f"{tr}/receipt_no", " ")]),
        ("treasury_shares_negative", kr, [s(f"{tr}/common_shares", -1.0)]),
        ("treasury_decided_bad", kr, [s(f"{tr}/decided_date", "2026-08-21 ")]),
        ("treasury_purpose_blank", kr, [s(f"{tr}/purpose", "")]),
        ("treasury_order", kr, [s(f"{tr}/filed_date", "2026-01-01")]),
        ("dilution_kind_unknown", refix, [s(f"{dil}/kind", "STOCK_OPTION")]),
        ("dilution_filed_bad", refix, [s(f"{dil}/filed_date", "2026-3-2")]),
        ("dilution_receipt_blank", refix, [s(f"{dil}/receipt_no", "")]),
        ("dilution_shares_negative", refix, [s(f"{dil}/new_shares", -1.0)]),
        ("dilution_floor_without_refix", refix, [s(f"{dil}/refix", False)]),
        ("dilution_refix_absent", refix, [d(f"{dil}/refix")]),
        ("dilution_decided_bad", refix, [s(f"{dil}/decided_date", "2026-02-30")]),
        ("dilution_method_blank", refix, [s(f"{dil}/issue_method", " ")]),
        ("repurchase_not_object", "real_us_aapl", [s(rep, "period")]),
        ("repurchase_start_bad", "real_us_aapl", [s(f"{rep}/period_start", "2025-9-28")]),
        ("repurchase_inverted", "real_us_aapl", [s(f"{rep}/period_start", "2026-06-28")]),
        ("repurchase_accession_blank", "real_us_aapl", [s(f"{rep}/accession_number", "")]),
        ("repurchase_currency_missing", "real_us_aapl", [d(f"{rep}/currency")]),
        ("repurchase_amount_negative", "real_us_aapl", [s(f"{rep}/amount", -1.0)]),
        ("repurchase_none", "real_us_aapl", [s(f"{rep}/amount", None), s(f"{rep}/shares", None)]),
        ("repurchase_tag_blank", "real_us_aapl", [s(f"{rep}/amount_tag", " ")]),
        ("proxy_not_object", "real_us_aapl", [s(prox, "proxy")]),
        ("proxy_end_bad", "real_us_aapl", [s(f"{prox}/period_end", "2026-06-31")]),
        ("proxy_inverted", "real_us_aapl", [s(f"{prox}/period_start", "2026-06-28")]),
        ("proxy_accession_missing", "real_us_aapl", [d(f"{prox}/accession_number")]),
        ("proxy_basic_negative", "real_us_aapl", [s(f"{prox}/basic_weighted_average_shares", -1.0)]),
        ("proxy_diluted_below", "real_us_aapl", [s(f"{prox}/diluted_weighted_average_shares", 1.0)]),
        ("proxy_diluted_null", "real_us_aapl", [s(f"{prox}/diluted_weighted_average_shares", None)]),
        ("gov_as_of_naive", "real_us_aapl", [s(f"{g}/as_of", "2026-10-11T12:46:46")]),
        ("gov_revision_blank", "real_us_aapl", [s(f"{g}/source_revision", "")]),
        ("gov_newest_first", "real_us_aapl", [s(f"{g}/insider_trades", list(reversed(trades)))]),
        ("gov_window_bad", "real_us_aapl", [s(f"{g}/window_start", "2025-10-1")]),
        ("gov_window_inverted", "real_us_aapl", [s(f"{g}/window_start", "2026-10-12")]),
        ("gov_sources_blank", "real_us_aapl", [s(f"{g}/sources", [""])]),
        ("gov_sources_null", "real_us_aapl", [s(f"{g}/sources", None)]),
        ("gov_blank_pair_bad", "real_us_aapl", [a(f"{g}/blank_reasons", ["major_holders"])]),
        ("gov_blank_repeat", "real_us_aapl", [a(f"{g}/blank_reasons", ["treasury_events", "again"])]),
        ("gov_blank_axis_unknown", "real_us_aapl", [a(f"{g}/blank_reasons", ["repurchase_periods", "x"])]),
        ("gov_rows_and_reason", "real_us_aapl", [a(f"{g}/blank_reasons", ["insider_trades", "x"])]),
        ("gov_empty_without_reason", "real_us_aapl", [d(f"{g}/blank_reasons/0")]),
        ("gov_unpinned", "real_us_aapl", [s(f"{g}/source_revision", "sec_governance_other")]),
    ]


def institutional_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    path = "/institutional_ownership"
    holding_a = {"manager_cik": 1, "manager_name": "Alpha", "reported_shares": 60.0, "reported_value_usd": 600.0}
    holding_b = {"manager_cik": 2, "manager_name": "Beta", "reported_shares": 40.0, "reported_value_usd": None}
    up = {"manager_cik": 1, "manager_name": "Alpha", "current_shares": 60.0, "previous_shares": 40.0,
          "shares_change": 20.0, "shares_change_pct": 50.0, "status": "INCREASED"}
    down = {"manager_cik": 2, "manager_name": "Beta", "current_shares": 40.0, "previous_shares": 50.0,
            "shares_change": -10.0, "shares_change_pct": -20.0, "status": "REDUCED"}
    ok = {"report_period": "2026-06-30", "published_through": "2026-10-11T00:00:00+00:00", "cusip": "037833100",
          "source_revision": "sec13f_166f13acc3710ead0f01ba8f", "manager_count": 2, "reported_shares": 100.0,
          "reported_value_usd": 1000.0, "top_managers": [holding_a, holding_b], "quality_note": None,
          "cadence": "QUARTERLY", "previous_report_period": "2026-03-31",
          "previous_published_through": "2026-07-01T00:00:00+00:00", "previous_manager_count": 2,
          "comparison_manager_count": 2, "comparison_coverage_pct": 100.0, "comparable_current_shares": 100.0,
          "comparable_previous_shares": 80.0, "comparable_shares_change": 20.0, "comparable_shares_change_pct": 25.0,
          "top_increases": [up], "top_decreases": [down], "withheld_periods": []}

    def with_(**changes: Any) -> list[dict[str, Any]]:
        row = {**ok, **changes}
        return [s(path, {key: value for key, value in row.items() if value is not ...})]
    return [
        ("inst_ok", "real_us_aapl", with_()),
        ("inst_not_object", "real_us_aapl", [s(path, "13f")]),
        ("inst_rows_not_list", "real_us_aapl", with_(top_managers={"a": 1})),
        ("inst_holding_not_object", "real_us_aapl", with_(top_managers=["manager"])),
        ("inst_holding_cik_zero", "real_us_aapl", with_(top_managers=[{**holding_a, "manager_cik": 0}, holding_b])),
        ("inst_holding_cik_bool", "real_us_aapl", with_(top_managers=[{**holding_a, "manager_cik": True},
                                                                      holding_b])),
        ("inst_holding_name_blank", "real_us_aapl", with_(top_managers=[{**holding_a, "manager_name": ""},
                                                                        holding_b])),
        ("inst_holding_shares_negative", "real_us_aapl", with_(top_managers=[
            {**holding_a, "reported_shares": -1.0}, holding_b])),
        ("inst_holding_value_text", "real_us_aapl", with_(top_managers=[{**holding_a, "reported_value_usd": "1"},
                                                                        holding_b])),
        ("inst_holding_shares_null_pair", "real_us_aapl", with_(top_managers=[
            {**holding_a, "reported_shares": None}, holding_b])),
        ("inst_holding_shares_null_single", "real_us_aapl", with_(top_managers=[
            {**holding_a, "reported_shares": None}])),
        ("inst_change_not_object", "real_us_aapl", with_(top_increases=["change"])),
        ("inst_change_cik", "real_us_aapl", with_(top_increases=[{**up, "manager_cik": -1}])),
        ("inst_change_name_blank", "real_us_aapl", with_(top_increases=[{**up, "manager_name": " "}])),
        ("inst_change_shares_missing", "real_us_aapl", with_(top_increases=[{**up, "previous_shares": None}])),
        ("inst_change_negative", "real_us_aapl", with_(top_decreases=[{**down, "current_shares": -1.0,
                                                                       "shares_change": -51.0}])),
        ("inst_change_not_difference", "real_us_aapl", with_(top_increases=[{**up, "shares_change": 21.0}])),
        ("inst_change_status_unknown", "real_us_aapl", with_(top_increases=[{**up, "status": "GREW"}])),
        ("inst_change_status_wrong", "real_us_aapl", with_(top_increases=[{**up, "status": "NEW"}])),
        ("inst_change_new_pct", "real_us_aapl", with_(top_increases=[{**up, "previous_shares": 0.0,
                                                                      "shares_change": 60.0, "status": "NEW"}])),
        ("inst_change_new_ok", "real_us_aapl", with_(top_increases=[{**up, "previous_shares": 0.0,
                                                                     "shares_change": 60.0, "status": "NEW",
                                                                     "shares_change_pct": None}])),
        ("inst_change_pct_wrong", "real_us_aapl", with_(top_increases=[{**up, "shares_change_pct": 49.0}])),
        ("inst_report_period_bad", "real_us_aapl", with_(report_period="2026-06-31")),
        ("inst_withheld_bad", "real_us_aapl", with_(withheld_periods=["2026-13-31"])),
        ("inst_withheld_number", "real_us_aapl", with_(withheld_periods=[5])),
        ("inst_withheld_text", "real_us_aapl", with_(withheld_periods="2026-03-31")),
        ("inst_withheld_ok", "real_us_aapl", with_(withheld_periods=["2025-12-31"])),
        ("inst_published_naive", "real_us_aapl", with_(published_through="2026-10-11T00:00:00")),
        ("inst_cusip_blank", "real_us_aapl", with_(cusip="")),
        ("inst_revision_blank", "real_us_aapl", with_(source_revision=" ")),
        ("inst_manager_count_negative", "real_us_aapl", with_(manager_count=-1)),
        ("inst_manager_count_bool", "real_us_aapl", with_(manager_count=True)),
        ("inst_totals_negative", "real_us_aapl", with_(reported_value_usd=-1.0)),
        ("inst_totals_missing", "real_us_aapl", with_(reported_shares=None)),
        ("inst_managers_unsorted", "real_us_aapl", with_(top_managers=[holding_b, holding_a])),
        ("inst_quality_blank", "real_us_aapl", with_(quality_note=" ")),
        ("inst_cadence", "real_us_aapl", with_(cadence="MONTHLY")),
        ("inst_previous_after", "real_us_aapl", with_(previous_report_period="2026-06-30")),
        ("inst_previous_published_naive", "real_us_aapl", with_(previous_published_through="2026-07-01T00:00:00")),
        ("inst_previous_count_negative", "real_us_aapl", with_(previous_manager_count=-1)),
        ("inst_coverage_high", "real_us_aapl", with_(comparison_coverage_pct=100.5)),
        ("inst_comparable_partial", "real_us_aapl", with_(comparable_shares_change=None)),
        ("inst_comparable_negative", "real_us_aapl", with_(comparable_current_shares=-1.0,
                                                           comparable_shares_change=-81.0)),
        ("inst_comparable_change_wrong", "real_us_aapl", with_(comparable_shares_change=21.0)),
        ("inst_comparable_zero_prior", "real_us_aapl", with_(comparable_previous_shares=0.0,
                                                             comparable_shares_change=100.0)),
        ("inst_comparable_pct_wrong", "real_us_aapl", with_(comparable_shares_change_pct=26.0)),
        ("inst_increases_not_positive", "real_us_aapl", with_(top_increases=[down])),
        ("inst_decreases_not_negative", "real_us_aapl", with_(top_decreases=[up])),
        ("inst_increases_order", "real_us_aapl", with_(top_increases=[up, {**up, "current_shares": 80.0,
                                                                           "shares_change": 40.0,
                                                                           "shares_change_pct": 100.0}])),
        ("inst_decreases_order", "real_us_aapl", with_(top_decreases=[down, {**down, "current_shares": 20.0,
                                                                             "shares_change": -30.0,
                                                                             "shares_change_pct": -60.0}])),
        ("inst_unpinned", "real_us_aapl", with_(source_revision="sec13f_other")),
    ]


def earnings_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    ok = {"event_date": "2026-10-30", "observed_at": "2026-10-11T00:00:00+00:00",
          "source_revision": "finnhub_earnings_2fb93d5484554cea3018fa3e", "hour": "amc", "eps_estimate": 1.5,
          "revenue_estimate": 1.0e11}

    def with_(**changes: Any) -> list[dict[str, Any]]:
        return [s("/upcoming_earnings", {**ok, **changes})]
    return [
        ("earn_ok", "real_us_aapl", with_()),
        ("earn_not_object", "real_us_aapl", [s("/upcoming_earnings", "earnings")]),
        ("earn_date_bad", "real_us_aapl", with_(event_date="2026-10-30T00:00:00")),
        ("earn_observed_naive", "real_us_aapl", with_(observed_at="2026-10-11T00:00:00")),
        ("earn_revision_blank", "real_us_aapl", with_(source_revision="")),
        ("earn_hour_unknown", "real_us_aapl", with_(hour="noon")),
        ("earn_hour_null", "real_us_aapl", with_(hour=None)),
        ("earn_eps_text", "real_us_aapl", with_(eps_estimate="1.5")),
        ("earn_revenue_negative", "real_us_aapl", with_(revenue_estimate=-1.0)),
        ("earn_unpinned", "real_us_aapl", with_(source_revision="finnhub_earnings_other")),
    ]


def us_research_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    doc = base("us_flow_matching")
    u = "/us_research"
    comp = f"{u}/components/0"
    rec = f"{comp}/records/0"
    met = f"{rec}/metrics/0"
    x = f"{rec}/xbrl_evidence"
    component = doc["us_research"]["components"][0]
    record = component["records"][0]
    bindings = {"us-gaap": "http://fasb.org/us-gaap/2024", "test": "http://example.com/test",
                "country": "http://xbrl.sec.gov/country/2024"}

    def expand(name: str, table: dict[str, str]) -> str:
        prefix, local = name.split(":", 1)
        return f"{{{table[prefix]}}}{local}"

    proof = record["xbrl_evidence"]
    resolution = {"schema": "xbrl_source_qnames.v1", "basis": "ELEMENT_NAMESPACE_DECLARATIONS",
                  "bindings": bindings, "concept": expand(proof["concept"], bindings),
                  "dimensions": [{"axis": expand(row["axis"], bindings), "member": expand(row["member"], bindings)}
                                 for row in proof["dimensions"]]}
    unresolved = {**resolution, "bindings": {k: v for k, v in bindings.items() if k != "country"}}
    stop = {"source": "usaspending", "code": "USASPENDING_TERMS_STOPPED", "text": "읽지 않음"}
    stated = "앞 사유; USASPENDING_TERMS_STOPPED: 읽지 않음"
    other = {"key": "capital_quality", "label": "자본 품질", "source": "SEC", "cadence": "quarterly",
             "health": "UNSUPPORTED", "as_of": None, "revision": None, "records": [], "blank_reason": "not loaded",
             "coverage": None}
    return [
        ("us_not_object", "us_flow_matching", [s(u, ["us"])]),
        ("us_components_dict", "us_flow_matching", [s(f"{u}/components", {"a": 1})]),
        ("us_observed_naive", "us_flow_matching", [s(f"{u}/observed_at", "2026-05-02T00:00:00")]),
        ("us_revision_blank", "us_flow_matching", [s(f"{u}/source_revision", " ")]),
        ("us_component_not_object", "us_flow_matching", [s(comp, "component")]),
        ("us_records_dict", "us_flow_matching", [s(f"{comp}/records", {"a": 1})]),
        ("us_component_key_unknown", "us_flow_matching", [s(f"{comp}/key", "other")]),
        ("us_component_key_number", "us_flow_matching", [s(f"{comp}/key", 1)]),
        ("us_component_label_blank", "us_flow_matching", [s(f"{comp}/label", "")]),
        ("us_component_source_missing", "us_flow_matching", [d(f"{comp}/source")]),
        ("us_component_cadence_blank", "us_flow_matching", [s(f"{comp}/cadence", " ")]),
        ("us_component_health_unknown", "us_flow_matching", [s(f"{comp}/health", "EMPTY")]),
        ("us_component_health_list", "us_flow_matching", [s(f"{comp}/health", ["LIVE"])]),
        ("us_component_as_of_bad", "us_flow_matching", [s(f"{comp}/as_of", "today")]),
        ("us_component_revision_blank", "us_flow_matching", [s(f"{comp}/revision", "")]),
        ("us_component_blank_reason_blank", "us_flow_matching", [s(f"{comp}/blank_reason", " ")]),
        ("us_component_ids_repeat", "us_flow_matching", [a(f"{comp}/records", record)]),
        ("us_component_usable_no_revision", "us_flow_matching", [s(f"{comp}/revision", None)]),
        ("us_component_unusable_records", "us_flow_matching", [s(f"{comp}/health", "BROKEN"),
                                                               s(f"{comp}/blank_reason", "down")]),
        ("us_component_unusable_no_reason", "us_flow_matching", [s(f"{comp}/health", "OFFLINE"),
                                                                 s(f"{comp}/records", [])]),
        ("us_component_coverage_high", "us_flow_matching", [s(f"{comp}/coverage", 1.5)]),
        ("us_component_coverage_bool", "us_flow_matching", [s(f"{comp}/coverage", True)]),
        ("us_components_repeat", "us_flow_matching", [a(f"{u}/components", component)]),
        ("us_components_order", "us_flow_matching", [a(f"{u}/components", other)]),
        ("us_components_canonical_ok", "us_flow_matching", [s(f"{u}/components", [other, component])]),
        ("us_component_unpinned", "us_flow_matching", [s(f"{comp}/revision", "component-other")]),
        # stopped_sources (T4.1-B 2026-10-18): optional, each one a "; " part of blank_reason.
        ("us_stopped_ok", "us_flow_matching", [s(f"{comp}/blank_reason", stated),
                                               s(f"{comp}/stopped_sources", [stop])]),
        ("us_stopped_dict", "us_flow_matching", [s(f"{comp}/stopped_sources", {"a": 1})]),
        ("us_stopped_null", "us_flow_matching", [s(f"{comp}/stopped_sources", None)]),
        ("us_stopped_not_object", "us_flow_matching", [s(f"{comp}/blank_reason", stated),
                                                       s(f"{comp}/stopped_sources", ["stop"])]),
        ("us_stopped_source_missing", "us_flow_matching", [
            s(f"{comp}/blank_reason", stated),
            s(f"{comp}/stopped_sources", [{"code": stop["code"], "text": stop["text"]}])]),
        ("us_stopped_code_blank", "us_flow_matching", [s(f"{comp}/blank_reason", stated),
                                                       s(f"{comp}/stopped_sources", [{**stop, "code": " "}])]),
        ("us_stopped_text_number", "us_flow_matching", [s(f"{comp}/blank_reason", stated),
                                                        s(f"{comp}/stopped_sources", [{**stop, "text": 1}])]),
        ("us_stopped_codes_repeat", "us_flow_matching", [s(f"{comp}/blank_reason", stated),
                                                         s(f"{comp}/stopped_sources", [stop, stop])]),
        ("us_stopped_not_stated", "us_flow_matching", [s(f"{comp}/stopped_sources", [stop])]),
        ("us_stopped_part_longer", "us_flow_matching", [
            s(f"{comp}/blank_reason", "앞 사유; USASPENDING_TERMS_STOPPED: 읽지 않음 — 더"),
            s(f"{comp}/stopped_sources", [stop])]),
        ("us_record_not_object", "us_flow_matching", [s(rec, "record")]),
        ("us_record_metrics_dict", "us_flow_matching", [s(f"{rec}/metrics", {"a": 1})]),
        ("us_record_id_blank", "us_flow_matching", [s(f"{rec}/record_id", "")]),
        ("us_record_kind_blank", "us_flow_matching", [s(f"{rec}/kind", " ")]),
        ("us_record_title_missing", "us_flow_matching", [d(f"{rec}/title")]),
        ("us_record_period_bad", "us_flow_matching", [s(f"{rec}/period", "Q1 2026")]),
        ("us_record_url_http", "us_flow_matching", [s(f"{rec}/source_url", "http://www.sec.gov/x.htm")]),
        ("us_record_metric_keys_repeat", "us_flow_matching", [s(f"{rec}/metrics/1/key", "concept")]),
        ("us_record_note_blank", "us_flow_matching", [s(f"{rec}/note", "")]),
        ("us_metric_not_object", "us_flow_matching", [s(met, "metric")]),
        ("us_metric_key_blank", "us_flow_matching", [s(f"{met}/key", " ")]),
        ("us_metric_label_missing", "us_flow_matching", [d(f"{met}/label")]),
        ("us_metric_value_bool", "us_flow_matching", [s(f"{met}/value", True)]),
        ("us_metric_value_blank", "us_flow_matching", [s(f"{met}/value", " ")]),
        ("us_metric_value_list", "us_flow_matching", [s(f"{met}/value", ["a"])]),
        ("us_metric_unit_blank", "us_flow_matching", [s(f"{met}/unit", "")]),
        ("xbrl_period_mismatch", "us_flow_matching", [s(f"{rec}/period", "2026-03-30")]),
        ("xbrl_start_mismatch", "us_flow_matching", [s(f"{rec}/metrics/2/value", "2026-01-02")]),
        ("xbrl_value_mismatch", "us_flow_matching", [s(f"{rec}/metrics/3/value", 1.0)]),
        ("xbrl_unit_mismatch", "us_flow_matching", [s(f"{rec}/metrics/3/unit", "EUR")]),
        ("xbrl_value_int_equal", "us_flow_matching", [s(f"{x}/decoded_value", 123.45),
                                                      s(f"{rec}/metrics/3/value", 123.45)]),
        ("xbrl_not_ready_with_value", "us_flow_matching", [s(f"{x}/value_status", "NOT_READY"),
                                                           s(f"{x}/exclusion_reason", "SCALE_UNKNOWN")]),
        ("xbrl_schema", "us_flow_matching", [s(f"{x}/schema", "xbrl_dimension_evidence.v0")]),
        ("xbrl_not_object", "us_flow_matching", [s(x, "evidence")]),
        ("xbrl_policy", "us_flow_matching", [s(f"{x}/extractor_revision", "sec-dimension.v1")]),
        ("xbrl_dimensions_dict", "us_flow_matching", [s(f"{x}/dimensions", {"a": 1})]),
        ("xbrl_dimensions_text_item", "us_flow_matching", [s(f"{x}/dimensions", ["axis"])]),
        ("xbrl_measures_number", "us_flow_matching", [s(f"{x}/unit_measures", [1])]),
        ("xbrl_resolution_bad", "us_flow_matching", [s(f"{x}/qname_resolution", {})]),
        ("xbrl_resolution_null", "us_flow_matching", [s(f"{x}/qname_resolution", None)]),
        ("xbrl_sha_bad", "us_flow_matching", [s(f"{x}/document_sha256", "A" * 64)]),
        ("xbrl_accession_empty", "us_flow_matching", [s(f"{x}/accession_number", "")]),
        ("xbrl_raw_text_number", "us_flow_matching", [s(f"{x}/raw_text", 123.45)]),
        ("xbrl_fact_id_number", "us_flow_matching", [s(f"{x}/fact_id", 1)]),
        ("xbrl_accepted_garbage", "us_flow_matching", [s(f"{x}/accepted_at", "garbage")]),
        ("xbrl_accepted_bad_month", "us_flow_matching", [s(f"{x}/accepted_at", "2026-13-01T12:00:00+00:00")]),
        ("xbrl_accepted_naive", "us_flow_matching", [s(f"{x}/accepted_at", "2026-05-01T12:00:00")]),
        ("xbrl_period_end_number", "us_flow_matching", [s(f"{x}/period_end", 20260331)]),
        ("xbrl_period_end_bad", "us_flow_matching", [s(f"{x}/period_end", "2026-02-30")]),
        ("xbrl_period_start_bad", "us_flow_matching", [s(f"{x}/period_start", "2026-01-1")]),
        ("xbrl_instant_with_start", "us_flow_matching", [s(f"{x}/period_kind", "INSTANT")]),
        ("xbrl_end_after_acceptance", "us_flow_matching", [s(f"{x}/accepted_at", "2026-03-30T12:00:00+00:00")]),
        ("xbrl_kind_list", "us_flow_matching", [s(f"{x}/period_kind", ["DURATION"])]),
        ("xbrl_dimensions_empty", "us_flow_matching", [s(f"{x}/dimensions", [])]),
        ("xbrl_dimension_member_blank", "us_flow_matching", [s(f"{x}/dimensions/0/member", "")]),
        ("xbrl_status_unknown", "us_flow_matching", [s(f"{x}/value_status", "ESTIMATED")]),
        ("xbrl_excluded_without_reason", "us_flow_matching", [s(f"{x}/value_status", "NOT_READY")]),
        ("xbrl_decoded_text", "us_flow_matching", [s(f"{x}/decoded_value", "123.45")]),
        ("xbrl_observed_no_value", "us_flow_matching", [s(f"{x}/decoded_value", None)]),
        ("xbrl_measure_empty", "us_flow_matching", [s(f"{x}/unit_measures", [""])]),
        ("xbrl_unit_unsupported", "us_flow_matching", [s(f"{x}/unit_measures",
                                                         ["{http://www.xbrl.org/2003/iso4217}usd"])]),
        ("xbrl_entity_scheme", "us_flow_matching", [s(f"{x}/entity_scheme", "http://example.com")]),
        ("xbrl_qname_ok", "us_flow_matching", [s(f"{x}/qname_resolution", resolution)]),
        ("xbrl_qname_unresolved", "us_flow_matching", [s(f"{x}/qname_resolution", unresolved)]),
        ("xbrl_qname_differs", "us_flow_matching", [s(f"{x}/qname_resolution", {**resolution,
                                                                                 "concept": "{x}Revenue"})]),
        ("us_reprocessing_v2_ok", "us_flow_matching", [s("/reprocessing", {
            "parent_analysis_id": "parent-1", "reprocessed_at": "2026-05-03T00:00:00Z",
            "policy_revision": "sec_dimension_context_restoration.v1", "basis_revision": "snapshot-v2",
            "benchmark_status": "NOT_REPROCESSED_NO_PIT_RECEIPT", "interpretation": "RETROSPECTIVE_CORRECTION",
            "schema_version": "analysis_reprocessing.v2", "parent_document_sha256": "a" * 64,
            "corrected_section": "us_research"})]),
        ("us_reprocessing_v2_basis", "us_flow_matching", [s("/reprocessing", {
            "parent_analysis_id": "parent-1", "reprocessed_at": "2026-05-03T00:00:00Z",
            "policy_revision": "sec_dimension_context_restoration.v1", "basis_revision": "snapshot-v1",
            "benchmark_status": "NOT_REPROCESSED_NO_PIT_RECEIPT", "interpretation": "RETROSPECTIVE_CORRECTION",
            "schema_version": "analysis_reprocessing.v2", "parent_document_sha256": "a" * 64,
            "corrected_section": "us_research"})]),
    ]


def section_cases() -> list[tuple[str, str, list[dict[str, Any]]]]:
    return [
        *evidence_cases(), *identity_cases(), *fact_cases(), *period_cases(), *derivation_cases(),
        *flow_receipt_cases(), *disclosure_cases(), *news_cases(), *market_cases(), *candidate_cases(),
        *supply_cases(), *short_interest_cases(), *valuation_cases(), *technical_cases(), *consensus_cases(),
        *investor_flow_cases(), *short_flow_cases(), *credit_cases(), *derived_cases(), *piotroski_cases(),
        *governance_cases(), *institutional_cases(), *earnings_cases(), *us_research_cases(),
    ]



def main() -> int:
    rows = []
    names: set[str] = set()
    for name, source, edits in [*cases(), *section_cases()]:
        assert name not in names, name
        names.add(name)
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
