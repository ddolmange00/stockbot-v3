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

from stockbot.markets.kr.sources.kis_quote_feed import (
    build_quote_client,
    fetch_intraday_minute_bars,
)
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.kis.config import KisConfigError, KisQuoteOnlyConfig
from stockbot.shared.utils.env_loader import Settings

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


# -- S7-W3: KIS_QUOTE_* split-first resolution (scan runs in the account-bearing trade env) --

def test_build_quote_client_prefers_quote_split_over_main_key():
    # trade.env shape: main key WITH account + KIS_QUOTE_* split — the split must win,
    # so the scan works inside the trade runner without touching the account-bearing key.
    settings = _quote_settings(
        KIS_ACCOUNT_NO="12345678-01",
        KIS_QUOTE_APP_KEY="q" * 36,
        KIS_QUOTE_APP_SECRET="t" * 180,
        KIS_QUOTE_ENV="prod",
        KIS_QUOTE_BASE_URL="https://openapi.koreainvestment.com:9443",
    )
    client = build_quote_client(settings, http=_mock_http())
    assert isinstance(client.config, KisQuoteOnlyConfig)
    assert client.config.app_key == "q" * 36          # split credential, not the main key
    assert not hasattr(client.config, "account_no")   # structurally account-less


def test_build_quote_client_account_env_without_split_fails_closed():
    # account-bearing env WITHOUT the KIS_QUOTE_* split: fail-loud (never silently build a
    # quote client from an account-bearing credential — from_quote_settings firewall).
    with pytest.raises(KisConfigError):
        build_quote_client(_quote_settings(KIS_ACCOUNT_NO="12345678-01"), http=_mock_http())


# -- build_quote_client auth probe (SCAN-6 honesty gate) ---------------------------


class _RecordingTokenHttp:
    """MockTransport that serves the token endpoint and counts issuance attempts.

    Lets us assert the lazy default makes NO token call, and that probe_auth issues
    exactly one (and propagates KisAuthError loudly when issuance fails).
    """

    def __init__(self, *, token_status: int = 200) -> None:
        self.token_calls = 0
        self._token_status = token_status

    def _handler(self, req: httpx.Request) -> httpx.Response:
        if req.url.path.endswith("/oauth2/tokenP"):
            self.token_calls += 1
            if self._token_status != 200:
                return httpx.Response(self._token_status, json={"msg_cd": "EGW00133"})
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86400})
        return httpx.Response(200, json={"rt_cd": "0"})

    def client(self) -> httpx.Client:
        return httpx.Client(transport=httpx.MockTransport(self._handler))


def test_build_quote_client_default_is_lazy_no_token_call():
    """기본(probe_auth=False)은 조립 시 네트워크 0 — 토큰 발급은 첫 query까지 지연."""
    rec = _RecordingTokenHttp()
    build_quote_client(_quote_settings(), http=rec.client())
    assert rec.token_calls == 0


def test_build_quote_client_probe_auth_issues_token_once(tmp_path):
    """probe_auth=True → 조립 시 토큰 1회 강제 발급(성공 시 정상 클라이언트 반환).

    DATA_STATE_DIR=tmp_path: P2-3 디스크 토큰캐시를 실 shared/state 밖으로 격리(테스트 오염 방지).
    """
    rec = _RecordingTokenHttp()
    client = build_quote_client(
        _quote_settings(DATA_STATE_DIR=str(tmp_path)), http=rec.client(), probe_auth=True
    )
    assert isinstance(client, KisReadOnlyClient)
    assert rec.token_calls == 1


def test_build_quote_client_probe_auth_total_failure_fails_loud(tmp_path):
    """전면 인증 실패(토큰 발급 비-200) → KisAuthError 전파(시끄러운 실패, 캡처 금지).

    이것이 정직성 게이트의 핵심: 키는 있으나 토큰 발급이 전면 실패하면 조립이 시끄럽게
    실패해, "intraday 스캔했으나 신호 없음" 오인 파일이 쓰이는 것을 막는다. (캐시 비어있는 tmp로
    격리해 디스크 캐시 hit가 발급 실패를 가리지 않게 한다.)
    """
    rec = _RecordingTokenHttp(token_status=500)
    with pytest.raises(KisAuthError):
        build_quote_client(
            _quote_settings(DATA_STATE_DIR=str(tmp_path)), http=rec.client(), probe_auth=True
        )


def test_build_quote_client_probe_then_query_reuses_token(tmp_path):
    """probe로 발급된 토큰은 in-memory 캐시 → 이후 query가 재발급 없이 재사용(slice4 불변식의
    토대: per-symbol 실패는 토큰 재발급이 아니라 transport/rt_cd 실패만)."""
    rec = _RecordingTokenHttp()
    client = build_quote_client(
        _quote_settings(DATA_STATE_DIR=str(tmp_path)), http=rec.client(), probe_auth=True
    )
    assert rec.token_calls == 1
    client.query(tr_id="X", path="/uapi/domestic-stock/v1/quotations/foo", params={})
    assert rec.token_calls == 1  # cached token reused, NOT re-issued
