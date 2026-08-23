from __future__ import annotations

from trade.observe.providers.tokenized_markets import (
    BYBIT_INSTRUMENTS_URL,
    BYBIT_TICKERS_URL,
    SOURCE_TRADFI_PERP,
    SOURCE_XSTOCK,
    TokenizedMarketsProvider,
    parse_bybit_market,
)


def _payload(rows):
    return {"retCode": 0, "result": {"list": rows}}


def test_xstock_multiplier_normalizes_underlying_without_claiming_rights() -> None:
    rows = parse_bybit_market(
        _payload(
            [
                {
                    "symbol": "AAPLXUSDT",
                    "baseCoin": "AAPLX",
                    "quoteCoin": "USDT",
                    "status": "Trading",
                    "xstockMultiplier": "0.1",
                }
            ]
        ),
        _payload([{"symbol": "AAPLXUSDT", "lastPrice": "25", "price24hPcnt": "0.0312",
                   "turnover24h": "123456.7"}]),
        source_type=SOURCE_XSTOCK,
        fetched_at_utc="2026-08-20T00:00:00+00:00",
    )

    assert rows[0].product_kind == "BACKED_EQUITY_TOKEN_SPOT"
    assert rows[0].shareholder_rights is False
    assert rows[0].underlying_equivalent_price == 250.0
    assert rows[0].change_24h_pct == 3.12
    assert rows[0].turnover_24h == 123456.7


def test_tradfi_perp_is_kept_separate_and_korean_labeled() -> None:
    rows = parse_bybit_market(
        _payload(
            [
                {
                    "symbol": "SAMSUNGUSDT",
                    "baseCoin": "SAMSUNG",
                    "quoteCoin": "USDT",
                    "status": "Trading",
                }
            ]
        ),
        _payload(
            [
                {
                    "symbol": "SAMSUNGUSDT",
                    "lastPrice": "50",
                    "markPrice": "50.1",
                    "indexPrice": "49.9",
                    "price24hPcnt": "-0.0125",
                }
            ]
        ),
        source_type=SOURCE_TRADFI_PERP,
        fetched_at_utc="2026-08-20T00:00:00+00:00",
    )

    assert rows[0].display_name == "삼성전자"
    assert rows[0].underlying_market == "KR"
    assert rows[0].product_kind == "EQUITY_PERPETUAL"
    assert rows[0].underlying_equivalent_price is None
    assert rows[0].change_24h_pct == -1.25


def test_provider_keeps_one_product_family_when_other_fails() -> None:
    def fetch(url, params):
        if params.get("category") == "spot":
            if url == BYBIT_INSTRUMENTS_URL:
                return _payload(
                    [
                        {
                            "symbol": "AAPLXUSDT",
                            "baseCoin": "AAPLX",
                            "quoteCoin": "USDT",
                            "status": "Trading",
                            "xstockMultiplier": "1",
                        }
                    ]
                )
            assert url == BYBIT_TICKERS_URL
            return _payload([{"symbol": "AAPLXUSDT", "lastPrice": "250"}])
        raise RuntimeError("linear unavailable")

    snapshot = TokenizedMarketsProvider(fetch).snapshot()

    assert snapshot["status"] == "PARTIAL"  # 한 패밀리가 사라진 스냅숏은 완전 관측이 아니다
    assert snapshot["counts"][SOURCE_XSTOCK] == 1
    assert snapshot["counts"][SOURCE_TRADFI_PERP] == 0
    assert snapshot["errors"] == ["BYBIT_TRADFI_PERP:RuntimeError"]


def test_body_level_error_is_recorded_instead_of_silently_empty_family() -> None:
    def fetch(url, params):
        if params.get("category") == "spot":
            return {"retCode": 10001, "retMsg": "params error", "result": {}}
        if url == BYBIT_INSTRUMENTS_URL:
            return _payload([
                {"symbol": "SAMSUNGUSDT", "baseCoin": "SAMSUNG", "quoteCoin": "USDT",
                 "status": "Trading"},
            ])
        return _payload([{"symbol": "SAMSUNGUSDT", "lastPrice": "50"}])

    snapshot = TokenizedMarketsProvider(fetch).snapshot()

    assert snapshot["status"] == "PARTIAL"
    assert snapshot["errors"] == ["BYBIT_XSTOCK_SPOT:RET_CODE_10001"]
    assert snapshot["blank_reason"] is None
    assert snapshot["counts"][SOURCE_XSTOCK] == 0
    assert snapshot["counts"][SOURCE_TRADFI_PERP] == 1


def test_page_truncation_is_visible_in_the_receipt() -> None:
    def fetch(url, params):
        if url == BYBIT_INSTRUMENTS_URL:
            payload = _payload([
                {"symbol": "AAPLXUSDT", "baseCoin": "AAPLX", "quoteCoin": "USDT",
                 "status": "Trading", "xstockMultiplier": "1"},
            ])
            if params.get("category") == "spot":
                payload["result"]["nextPageCursor"] = "page-2"
            return payload
        return _payload([{"symbol": "AAPLXUSDT", "lastPrice": "250"}])

    snapshot = TokenizedMarketsProvider(fetch).snapshot()

    assert snapshot["truncated_pages"] == ["BYBIT_XSTOCK_SPOT:instruments"]
    assert snapshot["status"] == "PARTIAL"  # 첫 페이지만 본 목록을 전량으로 표기하지 않는다
    assert snapshot["errors"] == []
