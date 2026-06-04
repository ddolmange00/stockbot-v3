"""v3_discord live KIS quote feed tests (SCAN-6, no network).

분기 테이블(원칙 H):
- fetch_intraday_minute_bars: 기본 market_div=UN(통합) · J/NX override · tr_id/path/params 결선
  · 파싱 결과 반환 · KisApiError 전파(silent 절단 금지)
- build_quote_client: 계좌없는 quote 설정으로 KisReadOnlyClient 생성(config에 account 없음)
  · 자격증명 부재→KisConfigError fail-closed(half-built client 반환 금지)
코어 페이지네이션은 test_kis_minute_fetch 가 커버.
"""
from __future__ import annotations

from types import SimpleNamespace

import httpx
import pytest

from common.kis.client import KisApiError, KisReadOnlyClient
from common.kis.config import KisConfigError, KisQuoteOnlyConfig
from common.utils.env_loader import Settings
from v3_discord.scanner.kis_quote_feed import (
    build_quote_client,
    fetch_intraday_minute_bars,
)

PAPER_URL = "https://openapivts.koreainvestment.com:29443"


def _row(date: str, hhmmss: str):
    return {
        "stck_bsop_date": date, "stck_cntg_hour": hhmmss,
        "stck_oprc": "100", "stck_hgpr": "110", "stck_lwpr": "90",
        "stck_prpr": "105", "cntg_vol": "1000",
    }


class _FakeClient:
    """Duck-types what fetch_intraday_minute_bars touches: config.tr_ids + query()."""

    def __init__(self, endpoint, *, tr_id: str = "FHKST03010200"):
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart=tr_id))
        self._endpoint = endpoint
        self.queries: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.queries.append({"tr_id": tr_id, "path": path, "params": params})
        return self._endpoint(params["FID_INPUT_HOUR_1"])


# -- fetch_intraday_minute_bars ----------------------------------------------------

def test_default_market_div_is_unified_un():
    def endpoint(anchor: str) -> dict:
        return {"output2": [_row("20260604", "100000"), _row("20260604", "095900")]}

    client = _FakeClient(endpoint)
    bars = fetch_intraday_minute_bars(
        client, "005930", anchor_hhmmss="100000", stop_at_hhmmss="095900"
    )

    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert len(client.queries) == 1
    q = client.queries[0]
    assert q["tr_id"] == "FHKST03010200"
    assert q["path"].endswith("/inquire-time-itemchartprice")
    assert q["params"]["FID_COND_MRKT_DIV_CODE"] == "UN"  # unified KRX+NXT (SCAN-5)
    assert q["params"]["FID_INPUT_ISCD"] == "005930"


@pytest.mark.parametrize("div", ["J", "NX", "UN"])
def test_market_div_override_passthrough(div):
    client = _FakeClient(lambda a: {"output2": [_row("20260604", "100000")]})
    fetch_intraday_minute_bars(
        client, "005930", anchor_hhmmss="100000", stop_at_hhmmss="100000",
        market_div=div,
    )
    assert client.queries[0]["params"]["FID_COND_MRKT_DIV_CODE"] == div


def test_kis_error_propagates_no_silent_truncation():
    def boom(anchor: str) -> dict:
        raise KisApiError("rate limited", rt_cd="1", msg_cd="EGW00201")

    client = _FakeClient(boom)
    with pytest.raises(KisApiError):
        fetch_intraday_minute_bars(client, "005930", anchor_hhmmss="100000")


# -- build_quote_client ------------------------------------------------------------

def _quote_settings(**overrides):
    base = {
        "KIS_ENV": "paper",
        "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36,
        "KIS_APP_SECRET": "s" * 180,
    }
    base.update(overrides)
    base = {k: v for k, v in base.items() if v is not None}
    return Settings(base, "test")


def _mock_http():
    # build_quote_client makes NO call (token is lazy); transport never fires here.
    return httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(200)))


def test_build_quote_client_account_less_ok():
    client = build_quote_client(_quote_settings(), http=_mock_http())
    assert isinstance(client, KisReadOnlyClient)
    assert isinstance(client.config, KisQuoteOnlyConfig)
    assert client.config.tr_ids.minute_chart == "FHKST03010200"
    assert not hasattr(client.config, "account_no")  # structurally account-less


def test_build_quote_client_missing_credential_fails_closed():
    with pytest.raises(KisConfigError):
        build_quote_client(_quote_settings(KIS_APP_KEY=None), http=_mock_http())


def test_build_quote_client_refuses_prod():
    with pytest.raises(KisConfigError):
        build_quote_client(_quote_settings(KIS_ENV="prod"), http=_mock_http())
