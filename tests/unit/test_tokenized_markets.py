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

    assert snapshot["status"] == "OBSERVED"
    assert snapshot["counts"][SOURCE_XSTOCK] == 1
    assert snapshot["counts"][SOURCE_TRADFI_PERP] == 0
    assert snapshot["errors"] == ["BYBIT_TRADFI_PERP:RuntimeError"]
