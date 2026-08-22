from trade.observe.providers.stock_whale_positions import (
    INFO_URL,
    LEADERBOARD_URL,
    StockWhalePositionProvider,
    aggregate_registered_positions,
    stock_asset_mapping,
)


def _address(char: str) -> str:
    return "0x" + char * 40


def test_registered_stock_mapping_separates_kr_and_us() -> None:
    assert stock_asset_mapping("005930")["asset"] == "xyz:SMSN"
    assert stock_asset_mapping("000660")["asset"] == "xyz:SKHX"
    assert stock_asset_mapping("NVDA")["asset"] == "xyz:NVDA"
    assert stock_asset_mapping("BAD.SYMBOL") is None


def test_aggregate_is_scoped_to_each_registered_symbol() -> None:
    rows = aggregate_registered_positions(
        [stock_asset_mapping("005930"), stock_asset_mapping("000660")],
        [
            {"address": _address("1"), "asset": "xyz:SMSN", "side": "LONG", "notional_usd": 900},
            {"address": _address("2"), "asset": "xyz:SMSN", "side": "SHORT", "notional_usd": 300},
            {"address": _address("3"), "asset": "BTC", "side": "LONG", "notional_usd": 99999},
        ],
        previous_net={"xyz:SMSN": 400},
        fills=[
            {"address": _address("1"), "asset": "xyz:SMSN", "side": "BUY", "notional_usd": 250, "time_ms": 2},
            {"address": _address("2"), "asset": "BTC", "side": "BUY", "notional_usd": 999, "time_ms": 3},
            {"address": _address("2"), "asset": "xyz:SMSN", "side": "SELL", "notional_usd": 100, "time_ms": 1},
        ],
    )
    samsung = rows[0]
    assert samsung["symbol"] == "005930"
    assert samsung["net_notional_usd"] == 600
    assert samsung["delta_net_notional_usd"] == 200
    assert samsung["wallet_count"] == 2
    assert samsung["recent_trade_count"] == 2
    assert samsung["recent_net_trade_usd"] == 150
    assert rows[1]["wallet_count"] == 0
    assert all(row["symbol"] != "BTC" for row in rows)


def test_provider_queries_only_xyz_and_registered_assets() -> None:
    calls = []

    def fetch(method, url, payload):
        calls.append((method, url, payload))
        if url == LEADERBOARD_URL:
            return {"leaderboardRows": [
                {"ethAddress": _address("a"), "accountValue": "900000"},
                {"ethAddress": _address("b"), "accountValue": "100000"},
            ]}
        assert url == INFO_URL
        if payload["type"] == "clearinghouseState":
            assert payload["dex"] == "xyz"
            return {"assetPositions": [
                {"position": {"coin": "xyz:SMSN", "szi": "2", "positionValue": "1000", "markPx": "500"}},
                {"position": {"coin": "BTC", "szi": "3", "positionValue": "3000", "markPx": "1000"}},
            ]}
        assert payload["type"] == "userFillsByTime"
        return [{"coin": "xyz:SMSN", "side": "B", "dir": "Open Long", "px": "500", "sz": "1", "time": "10"}]

    result = StockWhalePositionProvider(fetch, max_accounts=4).snapshot(
        [{"symbol": "005930", "name": "삼성전자"}]
    )

    assert result["status"] == "OBSERVED"
    assert result["registered_symbols"] == ["005930"]
    assert result["rows"][0]["linked_asset"] == "xyz:SMSN"
    assert result["rows"][0]["long_notional_usd"] == 1000
    assert result["attempted_wallets"] == 1
    assert result["rows"][0]["recent_trade_count"] == 1
    assert len(calls) == 3
