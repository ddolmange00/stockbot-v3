"""KIS 시장 전체 투자자 순매수 파서 + fetch (SH-8.16 board_context 수급 KIS 1차).

무네트워크: fake client(query) 주입. probe 실측 필드(frgn_ntby_qty·orgn_ntby_qty·stck_bsop_date).
"""
import math

import pytest

from stockbot.markets.kr.sources.kis_market_investor_flow import (
    INVESTOR_BY_MARKET_TR_ID,
    KisMarketInvestorFlowParseError,
    fetch_kis_market_investor_flow,
    parse_kis_market_investor_flow,
)


def _payload(rows):
    return {"rt_cd": "0", "output": rows}


def test_parse_ascending_and_signed():
    # KIS 응답 정렬 무관 → 오름차순 재정렬. 부호는 이미 실려온다(실측 하락일 음수).
    rows = [
        {"stck_bsop_date": "20260721", "frgn_ntby_qty": "-7214", "orgn_ntby_qty": "1200"},
        {"stck_bsop_date": "20260718", "frgn_ntby_qty": "3000", "orgn_ntby_qty": "-500"},
    ]
    out = parse_kis_market_investor_flow(_payload(rows))
    assert [d.date for d in out] == ["20260718", "20260721"]
    assert out[1].foreign_net == -7214.0
    assert out[1].inst_net == 1200.0


def test_parse_empty_output_is_ok():
    assert parse_kis_market_investor_flow(_payload([])) == []


def test_parse_missing_output_container_fail_loud():
    with pytest.raises(KisMarketInvestorFlowParseError):
        parse_kis_market_investor_flow({"rt_cd": "0"})


def test_parse_schema_drift_fail_loud():
    # 필수 필드가 전 행에서 사라짐(TR/필드명 변경) → 조용한 0 금지, fail-loud.
    with pytest.raises(KisMarketInvestorFlowParseError):
        parse_kis_market_investor_flow(_payload([{"stck_bsop_date": "20260721", "foo": "1"}]))


def test_parse_drops_dateless_and_all_nan_rows():
    rows = [
        {"stck_bsop_date": "", "frgn_ntby_qty": "1", "orgn_ntby_qty": "1"},   # no date
        {"stck_bsop_date": "20260721", "frgn_ntby_qty": "", "orgn_ntby_qty": ""},  # both NaN
        {"stck_bsop_date": "20260720", "frgn_ntby_qty": "5", "orgn_ntby_qty": ""},  # kept (foreign)
    ]
    out = parse_kis_market_investor_flow(_payload(rows))
    assert [d.date for d in out] == ["20260720"]
    assert out[0].foreign_net == 5.0
    assert math.isnan(out[0].inst_net)


class _FakeClient:
    def __init__(self, payload):
        self._payload = payload
        self.last = None

    def query(self, *, tr_id, path, params):
        self.last = (tr_id, path, params)
        return self._payload


def test_fetch_maps_board_params_and_windows():
    rows = [
        {"stck_bsop_date": "20260721", "frgn_ntby_qty": "1", "orgn_ntby_qty": "1"},
        {"stck_bsop_date": "20260715", "frgn_ntby_qty": "1", "orgn_ntby_qty": "1"},
        {"stck_bsop_date": "20260701", "frgn_ntby_qty": "1", "orgn_ntby_qty": "1"},  # < start → dropped
    ]
    client = _FakeClient(_payload(rows))
    out = fetch_kis_market_investor_flow(client, "KOSDAQ", "20260710", "20260721")
    tr_id, _path, params = client.last
    assert tr_id == INVESTOR_BY_MARKET_TR_ID
    assert params["FID_INPUT_ISCD"] == "1001"      # KOSDAQ
    assert params["FID_INPUT_ISCD_1"] == "KSQ"
    assert params["FID_INPUT_ISCD_2"] == "1001"
    # 공식 명세(DK-1 근본수리): FHPTJ04040000 은 구간 조회가 아니라 앵커(과거방향) TR —
    # DATE_1/DATE_2 모두 end(최신)로 보내야 최신부터의 시계열이 온다. 구간처럼 보내면
    # 앵커가 start 에 잡혀 window 필터 후 1행만 남는 실사고가 재현된다.
    assert params["FID_INPUT_DATE_1"] == "20260721"
    assert params["FID_INPUT_DATE_2"] == "20260721"
    assert [d.date for d in out] == ["20260715", "20260721"]  # window-clipped, ascending


def test_fetch_unknown_board_raises():
    with pytest.raises(ValueError):
        fetch_kis_market_investor_flow(_FakeClient(_payload([])), "KONEX", "20260710", "20260721")
