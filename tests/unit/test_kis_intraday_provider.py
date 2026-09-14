"""KisIntradayBarsProvider (SCAN-6 슬라이스4) — 라이브 분봉 provider 결정론 테스트.

네트워크 0: fake KIS 클라이언트(query) 주입. anchor=주입 now(KST HHMMSS)·fail-soft(KisApiError
→ None, 스캔 보호)·빈 페이지 → None·capabilities advertise를 검증.
"""
from __future__ import annotations

from datetime import UTC, datetime
from types import SimpleNamespace

import pytest

from stockbot.markets.kr.sources.kis_intraday_provider import KisIntradayBarsProvider
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError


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
    """stockbot.shared.kis KisReadOnlyClient 표면 중 provider가 쓰는 부분만(config.tr_ids + query)."""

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


def test_provider_drops_forming_current_minute():
    rows = [_row("103000", 999.0), _row("102900", 101.0), _row("090000", 100.0)]
    prov = KisIntradayBarsProvider(_FakeClient(_payload(rows)), now_fn=_now_kst_1030)

    bars = prov.get_intraday_bars("005930")

    assert bars is not None
    assert [bar.timestamp.strftime("%H%M%S") for bar in bars] == ["090000", "102900"]
    assert all(bar.close != 999.0 for bar in bars)


def test_provider_returns_none_when_only_forming_bar_exists():
    prov = KisIntradayBarsProvider(
        _FakeClient(_payload([_row("103000", 999.0)])), now_fn=_now_kst_1030
    )
    assert prov.get_intraday_bars("005930") is None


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


# -- systemic-failure detector (honesty back-stop) ---------------------------------


def test_had_systemic_failure_false_before_any_attempt():
    prov = KisIntradayBarsProvider(_FakeClient(_payload([])), now_fn=_now_kst_1030)
    assert prov.had_systemic_failure is False


def test_had_systemic_failure_true_when_every_fetch_errors():
    """전 종목 fetch가 KIS 에러 → systemic(능력 死). 토큰은 probe 통과했어도 endpoint 권한/
    전면 outage면 모든 심볼이 에러 → '신호 없음'이 아니라 시스템 실패로 표면화돼야 한다."""
    client = _FakeClient(raise_exc=KisApiError("endpoint denied"))
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    for sym in ("005930", "000660", "035720"):
        assert prov.get_intraday_bars(sym) is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "3/3"


def test_had_systemic_failure_false_when_all_empty_no_errors():
    """전 종목 빈 시계열(에러 0)은 systemic 아님 — 빈 봉은 성공(정직한 '신호 없음')."""
    prov = KisIntradayBarsProvider(_FakeClient(_payload([])), now_fn=_now_kst_1030)
    for sym in ("005930", "000660"):
        assert prov.get_intraday_bars(sym) is None  # empty -> None, but NOT an error
    assert prov.had_systemic_failure is False
    assert prov.failure_summary == "0/2"


def test_had_systemic_failure_false_when_mixed_success_and_error():
    """일부 성공 + 일부 에러 → systemic 아님(단일 종목 transient는 slice4 fail-soft)."""
    rows = [_row("090000", 100.0)]

    class _Flaky:
        def __init__(self):
            self.config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart="FAKE_TR"))
            self.n = 0

        def query(self, *, tr_id, path, params):
            self.n += 1
            if self.n == 1:
                return _payload(rows)
            raise KisApiError("rate limit")

    prov = KisIntradayBarsProvider(_Flaky(), now_fn=_now_kst_1030)
    assert prov.get_intraday_bars("005930") is not None  # success
    assert prov.get_intraday_bars("000660") is None  # error
    assert prov.had_systemic_failure is False


# ── W3-T5: 절단 시리즈는 태그를 만들지 않고 사유를 남긴다(조용한 None 금지) ──────────────
#
# ORB 는 개장 구간(09:00-09:15)에 앵커하고 VWAP/거래대금은 세션 전체를 합산한다. 커버리지가
# 09:00 에 못 닿은 시리즈로 태그를 만들면 "그 시리즈의 첫 봉"이 개장 구간으로 둔갑한다
# (intraday_signals 가 완결성을 provider 책임으로 명시적으로 이연한 지점).


class _FloorMissEndpoint:
    """09:40 아래로는 빈 페이지 — floor(090000) 미도달 = EMPTY_PAGE 절단."""

    def __init__(self):
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart="FAKE_TR"))
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append(params)
        anchor = params["FID_INPUT_HOUR_1"]
        times = [f"09{m:02d}00" for m in range(40, 60)]
        page = sorted((t for t in times if t <= anchor), reverse=True)[:30]
        return _payload([_row(t, 100.0) for t in page])


def test_provider_truncated_series_omits_tag_and_reports_reason(caplog):
    client = _FloorMissEndpoint()
    prov = KisIntradayBarsProvider(client, now_fn=_now_kst_1030)
    with caplog.at_level("WARNING"):
        assert prov.get_intraday_bars("005930") is None      # 태그 생성 금지
    rec = next(r for r in caplog.records if r.message == "INTRADAY_SERIES_TRUNCATED")
    assert rec.symbol == "005930"
    assert rec.reason == "EMPTY_PAGE"
    assert rec.truncated_at == "094000"                       # 이 아래가 결손
    assert rec.requested_stop_at == "090000"
    assert prov.had_truncated_series is True
    assert prov.truncation_summary == "1/1"
    # 절단은 능력 死가 아니다 — systemic 실패 판정을 오염시키지 않는다.
    assert prov.had_systemic_failure is False
    assert prov.failure_summary == "0/1"


def test_provider_complete_series_reports_no_truncation():
    rows = [_row("090200", 102.0), _row("090100", 101.0), _row("090000", 100.0)]
    prov = KisIntradayBarsProvider(_FakeClient(_payload(rows)), now_fn=_now_kst_1030)
    assert prov.get_intraday_bars("005930") is not None
    assert prov.had_truncated_series is False
    assert prov.truncation_summary == "0/1"


def test_provider_empty_series_is_not_reported_as_truncation(caplog):
    # 봉 0 = 무거래와 구분 불가 → 기존 '빈 시리즈' 경로 유지(거짓 절단 경보 금지).
    prov = KisIntradayBarsProvider(_FakeClient(_payload([])), now_fn=_now_kst_1030)
    with caplog.at_level("WARNING"):
        assert prov.get_intraday_bars("005930") is None
    assert not any(r.message == "INTRADAY_SERIES_TRUNCATED" for r in caplog.records)
    assert prov.had_truncated_series is False
