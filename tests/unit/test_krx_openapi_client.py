"""KRX Open API client — 순수 파서 + fetch 주입(무네트워크). 실 응답 구조(I2 probe) 미러."""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.krx_openapi_client import (
    KrxOpenApiError,
    fetch_index_daily,
    fetch_stock_daily,
    parse_index_daily,
    parse_stock_daily,
)

# 실 KRX Open API 응답 구조(I2 probe·2026-07-14) 미러.
_STOCK_PAYLOAD = {"OutBlock_1": [
    {"BAS_DD": "20260710", "ISU_CD": "005930", "ISU_NM": "삼성전자", "MKT_NM": "KOSPI",
     "SECT_TP_NM": "", "TDD_CLSPRC": "285000", "CMPPREVDD_PRC": "7000", "FLUC_RT": "2.52",
     "TDD_OPNPRC": "291000", "TDD_HGPRC": "298000", "TDD_LWPRC": "282000",
     "ACC_TRDVOL": "20088811", "ACC_TRDVAL": "5825000000000", "MKTCAP": "1665000000000000"},
    {"BAS_DD": "20260710", "ISU_CD": "000660", "ISU_NM": "SK하이닉스", "MKT_NM": "KOSPI",
     "TDD_CLSPRC": "", "TDD_OPNPRC": "", "TDD_HGPRC": "", "TDD_LWPRC": "",  # 결측 → to_daily_bar None
     "ACC_TRDVOL": "1000", "FLUC_RT": ""},
]}
_INDEX_PAYLOAD = {"OutBlock_1": [
    {"BAS_DD": "20260710", "IDX_NM": "코스피 (외국주포함)", "CLSPRC_IDX": "",  # 빈값 보존
     "OPNPRC_IDX": "", "FLUC_RT": "", "ACC_TRDVAL": "31576970770029"},
    {"BAS_DD": "20260710", "IDX_NM": "코스피", "CLSPRC_IDX": "7475.94",
     "OPNPRC_IDX": "7400.00", "HGPRC_IDX": "7500.00", "LWPRC_IDX": "7380.00", "FLUC_RT": "1.29"},
]}


def test_parse_stock_daily():
    rows = parse_stock_daily(_STOCK_PAYLOAD)
    assert len(rows) == 2
    s = rows[0]
    assert s.symbol == "005930" and s.close == 285000.0 and s.open == 291000.0
    assert s.volume == 20088811.0 and s.market_cap == 1665000000000000.0 and s.change_pct == 2.52
    bar = s.to_daily_bar()
    assert bar is not None and bar.date == "20260710" and bar.high == 298000.0


def test_stock_daily_missing_price_no_bar():
    rows = parse_stock_daily(_STOCK_PAYLOAD)
    assert rows[1].close is None            # 빈 문자열 → None
    assert rows[1].to_daily_bar() is None   # 결측 OHLC → bar 미생성(honest-skip)


def test_parse_index_daily_preserves_empty_close():
    bars = parse_index_daily(_INDEX_PAYLOAD)
    assert len(bars) == 2
    assert bars[0].idx_name == "코스피 (외국주포함)" and bars[0].close is None  # 빈값 보존
    main = next(b for b in bars if b.idx_name == "코스피")
    assert main.close == 7475.94 and main.open == 7400.0 and main.change_pct == 1.29


def test_error_response_raises():
    # 오류 응답(401)은 OutBlock_1 부재 → KrxOpenApiError(빈리스트 중화 금지).
    with pytest.raises(KrxOpenApiError, match="Unauthorized"):
        parse_stock_daily({"respCode": "401", "respMsg": "Unauthorized API Call"})


def test_fetch_injects_auth_header_and_params():
    captured = {}

    def _gj(url, params, headers):
        captured["url"] = url
        captured["params"] = params
        captured["headers"] = headers
        return _INDEX_PAYLOAD

    bars = fetch_index_daily(_gj, "SECRETKEY", "20260710", market="KOSPI")
    assert captured["url"].endswith("idx/kospi_dd_trd")
    assert captured["params"] == {"basDd": "20260710"}
    assert captured["headers"] == {"AUTH_KEY": "SECRETKEY"}   # 헤더 인증(query 아님)
    assert len(bars) == 2


def test_fetch_stock_unknown_market_raises():
    with pytest.raises(KrxOpenApiError, match="unknown"):
        fetch_stock_daily(lambda *a: {}, "K", "20260710", market="NASDAQ")
