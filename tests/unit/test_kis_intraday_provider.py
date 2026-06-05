"""KisIntradayBarsProvider (SCAN-6 슬라이스4) — 라이브 분봉 provider 결정론 테스트.

네트워크 0: fake KIS 클라이언트(query) 주입. anchor=주입 now(KST HHMMSS)·fail-soft(KisApiError
→ None, 스캔 보호)·빈 페이지 → None·capabilities advertise를 검증.
"""
from __future__ import annotations

from datetime import UTC, datetime
from types import SimpleNamespace

import pytest

from common.kis.auth import KisAuthError
from common.kis.client import KisApiError
from v3_discord.scanner.kis_intraday_provider import KisIntradayBarsProvider


def _payload(rows):
    return {"output2": rows}


def _row(hhmmss, close):
    return {
        "stck_bsop_date": "20260604",
        "stck_cntg_hour": hhmmss,
        "stck_oprc": str(close),
        "stck_hgpr": str(close + 1),
        "stck_lwpr": str(close - 1),
        "stck_prpr": str(close),
        "cntg_vol": "1000",
    }


class _FakeClient:
    """common.kis KisReadOnlyClient 표면 중 provider가 쓰는 부분만(config.tr_ids + query)."""

    def __init__(self, payload=None, *, raise_exc=None):
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart="FAKE_TR"))
        self._payload = payload
        self._raise = raise_exc
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append(params)
        if self._raise is not None:
            raise self._raise
        return self._payload


def _now_kst_1030():
    # 2026-06-04 10:30 KST == 01:30 UTC
    return datetime(2026, 6, 4, 1, 30, tzinfo=UTC)


def test_provider_capabilities_advertise_minute_bars():
    prov = KisIntradayBarsProvider(_FakeClient(_payload([])))
    assert "minute_bars" in prov.capabilities
    assert prov.name == "kis_quote_un"


def test_provider_anchors_at_injected_now_kst():
    # newest-first page whose oldest bar (09:00) is <= stop "090000" → terminates in one page.
    rows = [_row("090200", 102.0), _row("090100", 101.0), _row("090000", 100.0)]
    client = _FakeClient(_payload(rows))
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    bars = prov.get_intraday_bars("005930")
    assert bars is not None and len(bars) == 3
    # anchor = 10:30 KST → "103000"; symbol routed via FID_INPUT_ISCD
    assert client.calls[0]["FID_INPUT_HOUR_1"] == "103000"
    assert client.calls[0]["FID_INPUT_ISCD"] == "005930"
    assert client.calls[0]["FID_COND_MRKT_DIV_CODE"] == "UN"  # 통합시세 기본


def test_provider_fail_soft_on_kis_error_returns_none():
    """KisApiError → None(스캔 보호, soft 태그라 한 종목 실패가 전체 중단 안 함)."""
    client = _FakeClient(raise_exc=KisApiError("rate limit"))
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    assert prov.get_intraday_bars("005930") is None


def test_provider_fail_soft_on_auth_error_returns_none():
    """KisAuthError(토큰 발급 실패) → None — 첫 종목 토큰실패가 전체 스캔 크래시 안 함(Codex MAJOR-4)."""
    client = _FakeClient(raise_exc=KisAuthError("token http 500"))
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    assert prov.get_intraday_bars("005930") is None


def test_provider_empty_page_returns_none():
    prov = KisIntradayBarsProvider(_FakeClient(_payload([])), now_fn=_now_kst_1030)
    assert prov.get_intraday_bars("005930") is None


def test_provider_non_kis_exception_propagates():
    """배선 버그(비-KIS 예외)는 전파 — fail-soft는 KisApiError에만."""
    client = _FakeClient(raise_exc=ValueError("wiring bug"))
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    with pytest.raises(ValueError):
        prov.get_intraday_bars("005930")


def test_provider_market_div_override():
    rows = [_row("090000", 100.0)]
    client = _FakeClient(_payload(rows))
    prov = KisIntradayBarsProvider(client, market_div="J", now_fn=_now_kst_1030)
    prov.get_intraday_bars("005930")
    assert client.calls[0]["FID_COND_MRKT_DIV_CODE"] == "J"
