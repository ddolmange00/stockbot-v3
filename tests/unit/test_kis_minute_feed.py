"""KIS live minute-bar binder tests (fetch_live_minute_bars, v3_trader — fake client).

분기 테이블(원칙 H): 올바른 tr_id/path/params 결선 · 파싱 결과 반환 · 미확정 market raise ·
KisApiError 전파(silent 절단 금지) · PAPER_TR_IDS.minute_chart 확정값.

네트워크 없음: client.query는 fake. 코어 페이지네이션은 test_kis_minute_fetch 가 커버.
"""
from __future__ import annotations

from types import SimpleNamespace

import pytest

from v3_trader.execution.kis_client import KisApiError
from v3_trader.execution.kis_config import PAPER_TR_IDS
from v3_trader.execution.kis_minute_feed import fetch_live_minute_bars


def _row(date: str, hhmmss: str):
    return {
        "stck_bsop_date": date, "stck_cntg_hour": hhmmss,
        "stck_oprc": "100", "stck_hgpr": "110", "stck_lwpr": "90",
        "stck_prpr": "105", "cntg_vol": "1000",
    }


class _FakeClient:
    """Duck-types the surface fetch_live_minute_bars touches: config.tr_ids + query()."""

    def __init__(self, endpoint, *, tr_id: str = "FHKST03010200"):
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart=tr_id))
        self._endpoint = endpoint
        self.queries: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.queries.append({"tr_id": tr_id, "path": path, "params": params})
        return self._endpoint(params["FID_INPUT_HOUR_1"])


def test_config_has_probe_confirmed_minute_tr_id():
    assert PAPER_TR_IDS.minute_chart == "FHKST03010200"


def test_binds_correct_tr_id_path_params_and_returns_parsed_bars():
    def endpoint(anchor: str) -> dict:
        # one page, oldest 095900 == floor -> single call
        return {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}

    client = _FakeClient(endpoint)
    bars = fetch_live_minute_bars(
        client, "005930", anchor_hhmmss="100000", stop_at_hhmmss="095900"
    )

    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert len(client.queries) == 1
    q = client.queries[0]
    assert q["tr_id"] == "FHKST03010200"
    assert q["path"].endswith("/inquire-time-itemchartprice")
    assert q["params"] == {
        "FID_ETC_CLS_CODE": "",
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
        "FID_INPUT_HOUR_1": "100000",
        "FID_PW_DATA_INCU_YN": "Y",
    }


def test_unknown_market_raises_rather_than_guessing_div_code():
    client = _FakeClient(lambda a: {"output2": []})
    with pytest.raises(ValueError, match="market"):
        fetch_live_minute_bars(client, "005930", anchor_hhmmss="100000", market="US")


def test_kis_error_propagates_no_silent_truncation():
    def boom(anchor: str) -> dict:
        raise KisApiError("rate limited", rt_cd="1", msg_cd="EGW00201")

    client = _FakeClient(boom)
    with pytest.raises(KisApiError):
        fetch_live_minute_bars(client, "005930", anchor_hhmmss="100000")
