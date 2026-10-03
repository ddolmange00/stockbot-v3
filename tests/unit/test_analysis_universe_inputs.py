"""OpenDART 다중회사 주요계정 → 심층 분석과 같은 정규화(`stockbot/analysis/universe_inputs.py`).

행 모양은 2026-09-27 실측 응답(000020 2026 반기)을 줄인 것이다: 분기 손익의 전년 동기 값은 주요계정에서
``frmtrm_amount`` 에 오고, 정규화기는 그것을 전년 동기 3개월(``prior_quarter_amount``)로 읽어야 YoY 가 나온다.
"""
from __future__ import annotations

import hashlib
import json
import sqlite3

import pytest

from stockbot.analysis import universe_inputs as ui


def _row(fs_div, sj_div, name, current, prior, *, code="11012", year="2026", stock="000020"):
    return {
        "rcept_no": "20260814002645", "corp_code": "00100258", "stock_code": stock, "bsns_year": year,
        "reprt_code": code, "fs_div": fs_div, "sj_div": sj_div, "sj_nm": sj_div, "account_nm": name,
        "thstrm_amount": current, "frmtrm_amount": prior, "currency": "KRW", "ord": "1",
    }


ROWS = [
    _row("CFS", "BS", "자산총계", "653,674,878,926", "642,168,098,413"),
    _row("CFS", "BS", "부채총계", "238,208,331,459", "240,728,435,023"),
    _row("CFS", "BS", "자본총계", "415,466,547,467", "401,439,663,390"),
    _row("CFS", "IS", "매출액", "136,932,529,614", "125,024,623,356"),
    _row("CFS", "IS", "영업이익", "10,289,858,450", "614,122,813"),
    _row("CFS", "IS", "당기순이익(손실)", "6,460,857,057", "6,133,884,669"),
    _row("CFS", "IS", "당기순이익(손실)", "6,460,857,057", "6,133,884,669"),  # ord 61 repeat
    _row("OFS", "IS", "매출액", "110,757,140,940", "97,045,167,216"),
    _row("CFS", "IS", "매출액", "1", "1", year="2025"),  # another report: not this slot
]


def test_main_accounts_normalize_like_the_full_statement_path() -> None:
    slot = ui.multi_account_reports(ROWS, business_year=2026, report_code="11012")
    assert slot.skipped == {}
    report = slot.reports["000020"]
    assert report.statement_scope.value == "CONSOLIDATED"  # CFS preferred over OFS
    (period, source, available), = ui.kr_periods([[(report, ui.SRC_DART_MULTI)]])
    assert source == ui.SRC_DART_MULTI and available == "2026-08-14"
    assert period.period == "2026 반기" and period.period_type == "QUARTERLY"
    assert period.source_revision.startswith("dartmulti:")
    assert period.revenue == 136_932_529_614
    assert period.total_equity == 415_466_547_467
    # YoY against the prior-year quarter (frmtrm_amount of the main accounts).
    assert abs(period.revenue_yoy_pct - (136_932_529_614 / 125_024_623_356 - 1) * 100) < 1e-9
    assert abs(period.debt_ratio_pct - 238_208_331_459 / 415_466_547_467 * 100) < 1e-9
    # Absent accounts stay absent, never 0.
    assert period.operating_cash_flow is None and period.eps is None and period.gross_margin_pct is None


def test_a_rejected_candidate_falls_back_to_the_next() -> None:
    good = ui.multi_account_reports(ROWS, business_year=2026, report_code="11012").reports["000020"]
    broken = ui.multi_account_reports(
        [*ROWS[:5], {**ROWS[5], "thstrm_amount": "1"}, ROWS[6]], business_year=2026, report_code="11012"
    ).reports["000020"]  # two different net incomes under one account → ambiguous
    failures: dict[str, int] = {}
    periods = ui.kr_periods([[(broken, ui.SRC_DART_FULL), (good, ui.SRC_DART_MULTI)]], failures=failures)
    assert [source for _p, source, _d in periods] == [ui.SRC_DART_MULTI]
    assert sum(failures.values()) == 1


@pytest.mark.parametrize("case", ["matching", "capex-ytd", "interest-ytd", "income-ytd", "gross-ytd",
                                 "different-ytd-start", "eps-ytd", "genuine-zero", "nonfinite-difference", "annual-duration-mismatch"])
def test_sec_selected_inputs_survive_staging_and_cached_reconstruction(tmp_path, case):
    from tests.unit.test_sec_financial_flow import flow_case

    original = flow_case(case).financial_periods
    rows = [ui.period_row(symbol="FIX", market="US", period=p, source_id=ui.SRC_SEC_FACTS,
                         available_date="2026-03-01", ingested_at_ns=1) for p in original]
    conn = ui.open_staging(tmp_path / "US.sqlite")
    try:
        ui.replace_period_rows(conn, "US", rows)
        conn.row_factory = sqlite3.Row
        saved = {row["period"]: dict(row) for row in conn.execute("SELECT * FROM period_rows")}
        for period in original:
            row = saved[period.period]
            assert ui.period_from_row(row).to_dict() == period.to_dict()
            assert row["flow_receipt"] == period.flow_receipt.canonical_json
            assert row["flow_receipt_sha256"] == period.flow_receipt.sha256
    finally:
        conn.close()


def test_kr_cumulative_inputs_survive_staging_and_original_difference_is_replayed(tmp_path):
    from stockbot.markets.kr.sources.dart_company_fundamentals import (
        normalize_dart_quarterly_report,
        resolve_quarterly_cash_flow_basis,
    )
    from tests.unit.test_dart_company_fundamentals import _quarterly_report

    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    periods = resolve_quarterly_cash_flow_basis((half, first))
    rows = [ui.period_row(symbol="005930", market="KR", period=p, source_id=ui.SRC_DART_FULL,
                         available_date="2026-08-14", ingested_at_ns=1) for p in periods]
    conn = ui.open_staging(tmp_path / "KR.sqlite")
    try:
        ui.replace_period_rows(conn, "KR", rows)
        conn.row_factory = sqlite3.Row
        for row in conn.execute("SELECT * FROM period_rows"):
            restored = ui.period_from_row(dict(row))
            assert restored == next(p for p in periods if p.period == row["period"])
            assert restored.operating_cash_flow == (2100 if restored.fiscal_quarter == 2 else 1500)
    finally:
        conn.close()


def test_staging_additive_migration_preserves_legacy_rows_without_inventing_receipts(tmp_path):
    path = tmp_path / "old.sqlite"
    conn = ui.open_staging(path)
    period, source, available = ui.kr_periods([[(ui.multi_account_reports(ROWS, business_year=2026,
        report_code="11012").reports["000020"], ui.SRC_DART_MULTI)]])[0]
    row = ui.period_row(symbol="000020", market="KR", period=period, source_id=source,
                        available_date=available, ingested_at_ns=4)
    ui.replace_period_rows(conn, "KR", [row])
    for name in ("flow_receipt", "flow_receipt_sha256", "cash_flow_derivation", "cash_flow_derivation_sha256"):
        conn.execute(f"ALTER TABLE period_rows DROP COLUMN {name}")
    conn.commit()
    conn.close()
    conn = ui.open_staging(path)
    try:
        conn.row_factory = sqlite3.Row
        (saved,) = [dict(row) for row in conn.execute("SELECT * FROM period_rows")]
        assert saved == row
        assert ui.period_from_row(saved).to_dict() == period.to_dict()
    finally:
        conn.close()


@pytest.mark.parametrize("change", ["payload", "hash", "missing_hash", "value_with_new_hash"])
def test_cached_receipt_corruption_or_numeric_conflict_is_not_silently_dropped(change):
    from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError
    from tests.unit.test_sec_financial_flow import flow_case, q2

    p = q2(flow_case("matching"))
    row = ui.period_row(symbol="FIX", market="US", period=p, source_id=ui.SRC_SEC_FACTS,
                        available_date="2025-07-30", ingested_at_ns=1)
    if change == "payload":
        row["flow_receipt"] += " "
    elif change == "hash":
        row["flow_receipt_sha256"] = "0" * 64
    elif change == "missing_hash":
        row["flow_receipt_sha256"] = None
    else:
        value = json.loads(row["flow_receipt"])
        value["fields"]["revenue"]["value"] = 1
        row["flow_receipt"] = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        row["flow_receipt_sha256"] = hashlib.sha256(row["flow_receipt"].encode()).hexdigest()
    with pytest.raises((ui.UniverseInputError, CompanyAnalysisContractError)):
        ui.period_from_row(row)


def annual_mixed_duration_period():
    """Actual SEC normalization of two valid annual durations with different starts."""
    from stockbot.markets.us.sources.sec_edgar_client import (
        normalize_sec_financials,
        parse_company_facts,
    )
    from tests.unit.test_sec_edgar_client import _facts_payload

    payload = _facts_payload()
    for fact in payload["facts"]["us-gaap"]["OperatingIncomeLoss"]["units"]["USD"]:
        if fact["end"] == "2025-12-31":
            fact["start"] = "2024-12-30"
    return next(p for p in normalize_sec_financials(parse_company_facts(payload))
                if p.period_type == "ANNUAL" and p.fiscal_year == 2025)


def test_annual_duration_conflict_is_preserved_before_native_margin_computation():
    period = annual_mixed_duration_period()
    assert period.revenue == 600e9
    assert period.operating_profit is not None
    assert period.flow_receipt.field("revenue")["start"] == "2025-01-01"
    assert period.flow_receipt.field("operating_profit")["start"] == "2024-12-30"
    row = ui.period_row(symbol="MIX", market="US", period=period, source_id=ui.SRC_SEC_FACTS,
                        available_date="2026-02-15", ingested_at_ns=1)
    assert ui.period_from_row(row) == period
