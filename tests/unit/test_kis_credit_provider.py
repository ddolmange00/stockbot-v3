"""KisCreditBalanceProvider — 신용잔고 라이브 provider 결정론 테스트.

네트워크 0: fake KIS 클라이언트(query) 주입. probe-verified 필드(whol_loan_rmnd_stcn·deal_date,
most-recent-first list)로 파싱·정렬(오름차순)·fail-soft(KisApiError/KisAuthError → None)·
honest-None(빈/단일/비list output)·거래일 캐시를 검증.

2026-08-02 재probe: magnitude 가 ``whol_loan_gvrt``(공여율=유량)에서 ``whol_loan_rmnd_stcn``
(융자 잔고 주식수=저량)으로 교체됐다 — 근거는 provider 모듈 docstring 의 3일치 검산.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.kis_credit_provider import KisCreditBalanceProvider
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError
from stockbot.strategies.signals.flow_signals.credit_balance import compute_credit_balance_signal


def _row(deal_date: str, balance: str):
    # probe-verified key names (strings, most-recent-first ordering by caller).
    return {"deal_date": deal_date, "whol_loan_rmnd_stcn": balance, "stck_prpr": "10000"}


class _FakeClient:
    def __init__(self, payload=None, *, raise_exc=None):
        self._payload = payload
        self._raise = raise_exc
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append((tr_id, path, params))
        if self._raise is not None:
            raise self._raise
        return self._payload


def test_parse_most_recent_first_reversed_to_ascending():
    # KIS returns most-recent-first; provider must reverse to ascending (oldest→newest).
    payload = {"output": [_row("20260605", "1.0"), _row("20260604", "1.2")]}
    prov = KisCreditBalanceProvider(_FakeClient(payload))
    days = prov.get_credit_balances("005930", "2026-06-05")
    assert days is not None
    assert [d.date for d in days] == ["20260604", "20260605"]  # ascending
    assert [d.balance for d in days] == [1.2, 1.0]
    # latest (1.0) < prev (1.2) → drop_pct = (1.2-1.0)/1.2 ≈ 0.1667
    sig = compute_credit_balance_signal(days)
    assert sig.drop_pct == pytest.approx((1.2 - 1.0) / 1.2)


def test_string_fields_parsed_to_float():
    payload = {"output": [_row("20260605", "0.95"), _row("20260604", "1.05")]}
    prov = KisCreditBalanceProvider(_FakeClient(payload))
    days = prov.get_credit_balances("000660", "2026-06-05")
    assert days is not None
    assert all(isinstance(d.balance, float) for d in days)


def test_fewer_than_two_usable_rows_is_none():
    payload = {"output": [_row("20260605", "1.0")]}
    prov = KisCreditBalanceProvider(_FakeClient(payload))
    assert prov.get_credit_balances("005930", "2026-06-05") is None


def test_missing_output_is_none():
    prov = KisCreditBalanceProvider(_FakeClient({}))
    assert prov.get_credit_balances("005930", "2026-06-05") is None


def test_non_list_output_is_none():
    prov = KisCreditBalanceProvider(_FakeClient({"output": "oops"}))
    assert prov.get_credit_balances("005930", "2026-06-05") is None


def test_rows_with_non_numeric_balance_dropped():
    # one parseable + one junk balance → only 1 usable → None (drop% needs 2)
    payload = {"output": [_row("20260605", "1.0"), _row("20260604", "")]}
    prov = KisCreditBalanceProvider(_FakeClient(payload))
    assert prov.get_credit_balances("005930", "2026-06-05") is None


def test_kis_api_error_fail_soft_none():
    prov = KisCreditBalanceProvider(_FakeClient(raise_exc=KisApiError("boom", rt_cd="1")))
    assert prov.get_credit_balances("005930", "2026-06-05") is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "1/1"


def test_kis_auth_error_fail_soft_none():
    prov = KisCreditBalanceProvider(_FakeClient(raise_exc=KisAuthError("token fail")))
    assert prov.get_credit_balances("005930", "2026-06-05") is None


def test_cache_avoids_refetch():
    payload = {"output": [_row("20260605", "1.0"), _row("20260604", "1.2")]}
    client = _FakeClient(payload)
    prov = KisCreditBalanceProvider(client)
    prov.get_credit_balances("005930", "2026-06-05")
    prov.get_credit_balances("005930", "2026-06-05")
    assert len(client.calls) == 1  # daily cadence → cached


def test_systemic_failure_not_tripped_on_success():
    payload = {"output": [_row("20260605", "1.0"), _row("20260604", "1.2")]}
    prov = KisCreditBalanceProvider(_FakeClient(payload))
    prov.get_credit_balances("005930", "2026-06-05")
    assert prov.had_systemic_failure is False


def test_schema_drift_all_unparseable_trips_systemic_failure():
    # rt_cd=0 but the balance field is renamed/missing → every fetch unparseable (None) →
    # systemic failure trips even though no KIS exception was raised (Codex MAJOR).
    drifted = {"output": [{"deal_date": "20260605", "WRONG_KEY": "1.0"},
                          {"deal_date": "20260604", "WRONG_KEY": "1.2"}]}
    prov = KisCreditBalanceProvider(_FakeClient(drifted))
    assert prov.get_credit_balances("005930", "2026-06-05") is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "1/1"
