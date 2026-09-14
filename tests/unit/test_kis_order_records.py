"""Tests for KIS raw-response parsers against LIVE-CAPTURED paper fixtures.

The fixtures in tests/fixtures/kis/ were captured from a controlled 1-share probe
on the KIS paper account (2026-05-29), so these tests pin the parsers to the
real response shapes, not assumed field names (principle A).
"""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from stockbot.shared.kis.order_records import (
    BalanceParseError,
    CcldSummary,
    Holding,
    OrderExecution,
    OrderExecutionParseError,
    parse_account_cash,
    parse_account_equity,
    parse_balance_holdings,
    parse_ccld_summary,
    parse_order_execution,
)

FIX = Path(__file__).resolve().parents[1] / "fixtures" / "kis"


def _load(name: str) -> dict:
    return json.loads((FIX / f"{name}.json").read_text(encoding="utf-8"))


# -- balance holdings (real 빙그레 fill) -------------------------------------

def test_parse_balance_real_holding():
    holdings = parse_balance_holdings(_load("inquire_balance_with_holding"))
    assert holdings == [Holding(symbol="005180", qty=1, avg_price=72600.0, current_price=72600.0)]


def test_parse_balance_empty_output1():
    # daily-ccld-after-cancel fixture has output1 == [] -> no holdings
    assert parse_balance_holdings(_load("inquire_daily_ccld_after_cancel")) == []


def test_parse_balance_skips_zero_and_blank():
    payload = {"output1": [
        {"pdno": "005930", "hldg_qty": "0", "pchs_avg_pric": "1", "prpr": "1"},   # zero qty
        {"pdno": "", "hldg_qty": "5", "pchs_avg_pric": "1", "prpr": "1"},          # blank symbol
        {"pdno": "000660", "hldg_qty": "3", "pchs_avg_pric": "100000", "prpr": "101000"},
    ]}
    assert parse_balance_holdings(payload) == [Holding("000660", 3, 100000.0, 101000.0)]


def test_parse_balance_missing_output1():
    assert parse_balance_holdings({"rt_cd": "0"}) == []


@pytest.mark.parametrize("bad_avg", ["", "-nan", "nan", "-100"])
def test_parse_balance_unusable_avg_price_raises(bad_avg):
    # Root-fix: a held position with no usable purchase price must fail LOUD,
    # never silently default cost basis to 0.0.
    payload = {"output1": [
        {"pdno": "005180", "hldg_qty": "1", "pchs_avg_pric": bad_avg, "prpr": "72600"},
    ]}
    with pytest.raises(BalanceParseError):
        parse_balance_holdings(payload)


@pytest.mark.parametrize("bad_qty", [None, "", "abc", "nan", "-1", "1.5"])
def test_parse_balance_unusable_qty_on_a_symbol_row_raises(bad_qty):
    """SB-4 티켓: 심볼 있는 보유행의 hldg_qty 판독 불가를 0 으로 날조하면 실보유가 목록에서
    조용히 사라진다(reconcile 이 미보유로 오판) — avg_pric 과 같은 정책으로 fail-closed."""
    payload = {"output1": [
        {"pdno": "005180", "hldg_qty": bad_qty, "pchs_avg_pric": "72000", "prpr": "72600"},
    ]}
    with pytest.raises(BalanceParseError, match="unusable hldg_qty"):
        parse_balance_holdings(payload)


def test_parse_balance_zero_cost_basis_allowed():
    # A legitimate 0-cost holding (e.g. free shares) parses as 0.0, not an error.
    payload = {"output1": [
        {"pdno": "005180", "hldg_qty": "1", "pchs_avg_pric": "0", "prpr": "72600"},
    ]}
    assert parse_balance_holdings(payload) == [Holding("005180", 1, 0.0, 72600.0)]


# -- daily-ccld aggregate (output2) ------------------------------------------

def test_parse_ccld_summary_filled():
    s = parse_ccld_summary(_load("inquire_daily_ccld_filled"))
    assert s == CcldSummary(total_ordered=1, total_filled=1,
                            total_filled_amount=72600.0, avg_fill_price=72600.0)


def test_parse_ccld_summary_unfilled_nan_avg():
    # An accepted-but-unfilled order: tot_ccld_qty=0 and pchs_avg_pric="-nan".
    payload = {"output2": {"tot_ord_qty": "1", "tot_ccld_qty": "0",
                           "tot_ccld_amt": "0", "pchs_avg_pric": "-nan"}}
    s = parse_ccld_summary(payload)
    assert s is not None
    assert s.total_ordered == 1
    assert s.total_filled == 0
    assert s.avg_fill_price is None  # "-nan" must not leak a nan


def test_parse_ccld_summary_absent():
    assert parse_ccld_summary({"rt_cd": "0"}) is None
    assert parse_ccld_summary({"output2": []}) is None


def test_parse_ccld_summary_output2_as_list():
    # balance-style output2 (a list) without ccld keys -> None
    assert parse_ccld_summary(_load("inquire_balance_with_holding")) is None


def test_parse_order_execution_requires_exact_odno_row():
    payload = {"output1": [
        {"odno": "wrong", "ord_qty": "50", "tot_ccld_qty": "50", "rmn_qty": "0"},
        {"odno": "0000117057", "ord_qty": "50", "tot_ccld_qty": "20",
         "rmn_qty": "30", "avg_prvs": "71,500", "cncl_yn": "N"},
    ]}
    assert parse_order_execution(payload, "0000117057") == OrderExecution(
        order_no="0000117057", order_qty=50, filled_qty=20, remaining_qty=30,
        avg_fill_price=71500.0, cancelled=False,
    )
    assert parse_order_execution(payload, "missing") is None


@pytest.mark.parametrize(
    "bad_row",
    [
        {"odno": "0000117057", "avg_prvs": "71500"},
        {"odno": "0000117057", "ord_qty": "bad", "tot_ccld_qty": "0", "rmn_qty": "0"},
        {"odno": "0000117057", "ord_qty": "50", "tot_ccld_qty": "51", "rmn_qty": "0"},
        {"odno": "0000117057", "ord_qty": "50", "tot_ccld_qty": "20", "rmn_qty": "30", "avg_prvs": ""},
    ],
)
def test_parse_order_execution_rejects_unknown_or_inconsistent_order_fate(bad_row):
    with pytest.raises(OrderExecutionParseError):
        parse_order_execution({"output1": [bad_row]}, "0000117057")


# --------------------------- parse_account_equity (output2 tot_evlu_amt) ---------------------------


def test_parse_account_equity_from_output2():
    payload = {"rt_cd": "0", "output2": [{"tot_evlu_amt": "10000000", "dnca_tot_amt": "9000000"}]}
    assert parse_account_equity(payload) == 10000000.0


def test_parse_account_equity_handles_commas():
    payload = {"output2": [{"tot_evlu_amt": "12,345,678"}]}
    assert parse_account_equity(payload) == 12345678.0


def test_parse_account_equity_absent_output2_is_none():
    # absent / empty output2 -> None (caller falls back to its injected equity, gate inert)
    assert parse_account_equity({"rt_cd": "0", "output2": []}) is None
    assert parse_account_equity({"rt_cd": "0"}) is None


def test_parse_account_equity_unparseable_or_nonpositive_is_none():
    assert parse_account_equity({"output2": [{"tot_evlu_amt": ""}]}) is None
    assert parse_account_equity({"output2": [{"tot_evlu_amt": "-nan"}]}) is None
    assert parse_account_equity({"output2": [{"tot_evlu_amt": "0"}]}) is None  # degenerate account
    assert parse_account_equity({"output2": [{}]}) is None


# --------------------------- A4: parse_account_cash (output2 dnca_tot_amt + settlement) ---------------------------


def test_parse_account_cash_from_real_fixture_values():
    # inquire_balance_with_holding.json output2 실제 값(원칙 A — 1차출처)
    payload = {"rt_cd": "0", "output2": [{
        "dnca_tot_amt": "100403738", "nxdy_excc_amt": "100403738",
        "prvs_rcdl_excc_amt": "100331128", "tot_evlu_amt": "100403728",
    }]}
    cash = parse_account_cash(payload)
    assert cash is not None
    assert cash.deposit_cash_krw == 100403738.0
    assert cash.settle_next_day_krw == 100403738.0
    assert cash.settle_prvs_krw == 100331128.0  # 가수도정산 ≠ 예수금(미정산 T+2 차이)


def test_parse_account_cash_handles_commas_and_absent_settlement():
    cash = parse_account_cash({"output2": [{"dnca_tot_amt": "1,234,567"}]})
    assert cash is not None
    assert cash.deposit_cash_krw == 1234567.0
    assert cash.settle_next_day_krw is None  # 부재 → None(보조 필드는 전체 파싱 실패 안 시킴)
    assert cash.settle_prvs_krw is None


def test_parse_account_cash_zero_deposit_is_valid():
    # 현금 0은 합법(equity와 달리 reject 안 함) — 빈/소진 계좌도 정직 표현(0 ≠ None)
    cash = parse_account_cash({"output2": [{"dnca_tot_amt": "0"}]})
    assert cash is not None
    assert cash.deposit_cash_krw == 0.0


def test_parse_account_cash_absent_or_bad_deposit_is_none():
    assert parse_account_cash({"output2": []}) is None
    assert parse_account_cash({"rt_cd": "0"}) is None
    assert parse_account_cash({"output2": [{}]}) is None                  # dnca 부재
    assert parse_account_cash({"output2": [{"dnca_tot_amt": ""}]}) is None      # unparseable
    assert parse_account_cash({"output2": [{"dnca_tot_amt": "-nan"}]}) is None  # NaN
    assert parse_account_cash({"output2": [{"dnca_tot_amt": "-100"}]}) is None  # 음수 현금=손상
