"""OpenDART 다중회사 주요계정 → 심층 분석과 같은 정규화(`stockbot/analysis/universe_inputs.py`).

행 모양은 2026-09-27 실측 응답(000020 2026 반기)을 줄인 것이다: 분기 손익의 전년 동기 값은 주요계정에서
``frmtrm_amount`` 에 오고, 정규화기는 그것을 전년 동기 3개월(``prior_quarter_amount``)로 읽어야 YoY 가 나온다.
"""
from __future__ import annotations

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
