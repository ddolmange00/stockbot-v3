"""KisBrokerFlowProvider — 거래원(회원사) 라이브 provider 결정론 테스트.

네트워크 0: fake KIS 클라이언트(query) 주입. probe-verified 필드(glob_ntby_qty·
glob_total_shnu_qty·glob_total_seln_qty·seln_mbcr_name1..5·seln_mbcr_glob_yn_1..5)로
파싱·외국계 플래그(glob_yn 우선, 키워드 fallback)·fail-soft·honest-None·list-or-dict output 검증.
"""
from __future__ import annotations

from stockbot.markets.kr.sources.kis_broker_provider import KisBrokerFlowProvider
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError
from stockbot.strategies.signals.flow_signals.broker_flow import compute_broker_flow_signal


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


def _book(**over):
    # probe-verified field names; strings (KIS returns strings).
    book = {
        "glob_ntby_qty": "5000",
        "glob_total_shnu_qty": "8000",
        "glob_total_seln_qty": "3000",
        "seln_mbcr_name1": "UBS",
        "seln_mbcr_glob_yn_1": "Y",
        "total_seln_qty1": "1000",
        "seln_mbcr_name2": "키움증권",
        "seln_mbcr_glob_yn_2": "N",
        "total_seln_qty2": "2000",
    }
    book.update(over)
    return book


def test_parse_glob_aggregates_and_dict_output():
    prov = KisBrokerFlowProvider(_FakeClient({"output": _book()}))
    snap = prov.get_broker_snapshot("005930")
    assert snap is not None
    assert snap.foreign_net_qty == 5000.0
    assert snap.foreign_buy_qty == 8000.0
    assert snap.foreign_sell_qty == 3000.0
    sig = compute_broker_flow_signal(snap)
    assert sig.net_buy_dominant is True


def test_list_output_uses_first_row():
    prov = KisBrokerFlowProvider(_FakeClient({"output": [_book()]}))
    snap = prov.get_broker_snapshot("005930")
    assert snap is not None
    assert snap.foreign_net_qty == 5000.0


def test_glob_yn_flag_authoritative_for_foreign():
    # seln_mbcr_glob_yn_1='Y' on UBS, 'N' on 키움 → only UBS foreign
    prov = KisBrokerFlowProvider(_FakeClient({"output": _book()}))
    snap = prov.get_broker_snapshot("005930")
    names_foreign = {m.name: m.is_foreign for m in snap.members}
    assert names_foreign["UBS"] is True
    assert names_foreign["키움증권"] is False


def test_glob_yn_absent_falls_back_to_keyword_detector():
    # no glob_yn flags → keyword detector on names (모간 = foreign, 삼성 = not)
    book = {
        "glob_ntby_qty": "100",
        "seln_mbcr_name1": "모간스탠리",
        "total_seln_qty1": "500",
        "seln_mbcr_name2": "삼성증권",
        "total_seln_qty2": "500",
    }
    prov = KisBrokerFlowProvider(_FakeClient({"output": book}))
    snap = prov.get_broker_snapshot("005930")
    names_foreign = {m.name: m.is_foreign for m in snap.members}
    assert names_foreign["모간스탠리"] is True
    assert names_foreign["삼성증권"] is False


def test_buy_side_uses_keyword_detector():
    # shnu_mbcr_name (buy side) — no verified buy glob_yn field, keyword detector applies
    book = {
        "glob_ntby_qty": "100",
        "shnu_mbcr_name1": "UBS",
        "total_shnu_qty1": "3000",
    }
    prov = KisBrokerFlowProvider(_FakeClient({"output": book}))
    snap = prov.get_broker_snapshot("005930")
    buy = next(m for m in snap.members if m.buy_qty > 0)
    assert buy.name == "UBS"
    assert buy.is_foreign is True
    assert buy.buy_qty == 3000.0


def test_empty_output_is_none():
    # no members, no glob aggregates → honest None
    prov = KisBrokerFlowProvider(_FakeClient({"output": {}}))
    assert prov.get_broker_snapshot("005930") is None


def test_missing_output_is_none():
    prov = KisBrokerFlowProvider(_FakeClient({}))
    assert prov.get_broker_snapshot("005930") is None


def test_non_dict_output_is_none():
    prov = KisBrokerFlowProvider(_FakeClient({"output": "oops"}))
    assert prov.get_broker_snapshot("005930") is None


def test_kis_api_error_fail_soft_none():
    prov = KisBrokerFlowProvider(_FakeClient(raise_exc=KisApiError("boom", rt_cd="1")))
    assert prov.get_broker_snapshot("005930") is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "1/1"


def test_kis_auth_error_fail_soft_none():
    prov = KisBrokerFlowProvider(_FakeClient(raise_exc=KisAuthError("token fail")))
    assert prov.get_broker_snapshot("005930") is None


def test_systemic_failure_not_tripped_on_success():
    prov = KisBrokerFlowProvider(_FakeClient({"output": _book()}))
    prov.get_broker_snapshot("005930")
    assert prov.had_systemic_failure is False


def test_schema_drift_all_unparseable_trips_systemic_failure():
    # rt_cd=0 but no members + no glob aggregates (all renamed/missing) → unparseable for every
    # symbol → systemic failure trips with no KIS exception raised (Codex MAJOR).
    prov = KisBrokerFlowProvider(_FakeClient({"output": {"unrelated": "x"}}))
    assert prov.get_broker_snapshot("005930") is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "1/1"


def test_buy_side_uses_glob_yn_flag_over_keyword():
    # audit-2 #3 upgrade: shnu_mbcr_glob_yn_N (full-probe verified) is authoritative for buy-side
    # foreign detection -- a DOMESTIC-named buy broker flagged 'Y' must be is_foreign True (flag wins
    # over the Korean-keyword fallback, which would say False for the domestic name).
    book = _book(shnu_mbcr_name1="미래에셋증권", shnu_mbcr_glob_yn_1="Y", total_shnu_qty1="500")
    prov = KisBrokerFlowProvider(_FakeClient({"output": book}))
    snap = prov.get_broker_snapshot("005930")
    assert snap is not None
    buy = [m for m in snap.members if m.name == "미래에셋증권"]
    assert buy and buy[0].is_foreign is True
