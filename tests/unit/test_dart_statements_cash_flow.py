"""Offline: the DART operating-cash-flow columns by report type (`providers/kr/dart_statements.py`).

Fixture = two real rows from the producer's DART cache (`tests/fixtures/dart_fs_operating_cash_flow_rows.json`):
a half-year report fills the prior-year cumulative only in ``frmtrm_q_amount``, an annual report its prior year in
``frmtrm_amount``. Before 2026-10-21 the interim prior was read from ``frmtrm_amount`` → the TTM was null for
2,610 of 2,617 KR names.
"""

from __future__ import annotations

import json
import sys
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.providers.kr.dart_statements import Report, financials_input

FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "dart_fs_operating_cash_flow_rows.json"


def report(key: str) -> Report:
    doc = json.loads(FIXTURE.read_text(encoding="utf-8"))[key]
    return Report(doc["rcept_no"], doc["reprt_code"], int(doc["bsns_year"]), doc["basis"], (doc["row"],))


def test_a_half_year_report_takes_the_prior_cumulative_from_frmtrm_q_amount():
    half = report("half_2026")
    assert half.cash_flow(prior=False) == 15_764_954_918
    assert half.cash_flow(prior=True) == 9_498_689_370


def test_an_annual_report_takes_its_prior_year_from_frmtrm_amount():
    annual = report("annual_2025")
    assert annual.cash_flow(prior=False) == -276_516_042
    assert annual.cash_flow(prior=True) == 6_093_209_135


def test_the_interim_ttm_is_annual_plus_this_cumulative_minus_last_years():
    fin = financials_input(
        report("half_2026"),
        report("annual_2025"),
        period_end=date(2026, 6, 30),
        available_date="2026-08-07",
        filings=["20260807000056", "20260313001171"],
    )
    assert fin["status"] == "PRESENT"
    assert fin["operating_cash_flow_ttm"] == -276_516_042 + 15_764_954_918 - 9_498_689_370


def test_an_interim_row_without_the_prior_cell_is_unknown_never_zero():
    doc = json.loads(FIXTURE.read_text(encoding="utf-8"))["half_2026"]
    row = {k: v for k, v in doc["row"].items() if k != "frmtrm_q_amount"}
    half = Report(doc["rcept_no"], doc["reprt_code"], 2026, doc["basis"], (row,))
    assert half.cash_flow(prior=True) is None
    fin = financials_input(
        half, report("annual_2025"), period_end=date(2026, 6, 30), available_date="2026-08-07", filings=[]
    )
    assert fin["operating_cash_flow_ttm"] is None
