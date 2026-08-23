from trade.observe.providers.stock_whale_positions import (
    INFO_URL,
    LEADERBOARD_URL,
    StockWhalePositionProvider,
    aggregate_registered_positions,
    parse_venue_assets,
    stock_asset_mapping,
)


def _address(char: str) -> str:
    return "0x" + char * 40


_UNIVERSE = {"universe": [{"name": "SMSN"}, {"name": "SKHX"}, {"name": "NVDA"}]}


def test_registered_stock_mapping_separates_kr_and_us() -> None:
    available = parse_venue_assets(_UNIVERSE)
    assert stock_asset_mapping("005930")["asset"] == "xyz:SMSN"
    assert stock_asset_mapping("000660")["asset"] == "xyz:SKHX"
    assert stock_asset_mapping("NVDA", available_assets=available)["asset"] == "xyz:NVDA"
    assert stock_asset_mapping("BAD.SYMBOL") is None


def test_us_ticker_is_not_synthesized_without_venue_listing_proof() -> None:
    available = parse_venue_assets(_UNIVERSE)
    # universe 미확인 = 합성 금지(존재하지 않는 자산을 조회 대상으로 만들지 않는다)
    assert stock_asset_mapping("NVDA") is None
    # universe 는 받았지만 미상장 티커 = 매핑 없음
    assert stock_asset_mapping("TSLA", available_assets=available) is None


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


def test_failed_fill_leg_is_unknown_not_zero_recent_activity() -> None:
    rows = aggregate_registered_positions(
        [stock_asset_mapping("005930")],
        [{"address": _address("1"), "asset": "xyz:SMSN", "side": "LONG", "notional_usd": 900}],
        fills=[],
        fills_observed=False,
    )

    row = rows[0]
    assert row["recent_trade_count"] is None
    assert row["recent_buy_notional_usd"] is None
    assert row["recent_net_trade_usd"] is None
    assert row["recent_blank_reason"]
    assert row["long_notional_usd"] == 900  # 포지션 축은 그대로 관측값


def _provider_fetch(*, positions_ok: bool = True, fills_ok: bool = True, notional: str = "1000"):
    def fetch(method, url, payload):
        if url == LEADERBOARD_URL:
            return {"leaderboardRows": [
                {"ethAddress": _address("a"), "accountValue": "900000"},
                {"ethAddress": _address("b"), "accountValue": "100000"},
            ]}
        assert url == INFO_URL
        if payload["type"] == "meta":
            assert payload["dex"] == "xyz"
            return _UNIVERSE
        if payload["type"] == "clearinghouseState":
            assert payload["dex"] == "xyz"
            if not positions_ok:
                raise RuntimeError("clearinghouse down")
            return {"assetPositions": [
                {"position": {"coin": "xyz:SMSN", "szi": "2", "positionValue": notional,
                              "markPx": "500"}},
                {"position": {"coin": "BTC", "szi": "3", "positionValue": "3000",
                              "markPx": "1000"}},
            ]}
        assert payload["type"] == "userFillsByTime"
        if not fills_ok:
            raise RuntimeError("fills down")
        return [{"coin": "xyz:SMSN", "side": "B", "dir": "Open Long", "px": "500", "sz": "1",
                 "time": "10"}]
    return fetch


def test_provider_queries_only_xyz_and_registered_assets() -> None:
    calls = []

    def fetch(method, url, payload):
        calls.append((method, url, payload))
        return _provider_fetch()(method, url, payload)

    result = StockWhalePositionProvider(fetch, max_accounts=4).snapshot(
        [{"symbol": "005930", "name": "삼성전자"}]
    )

    assert result["status"] == "OBSERVED"
    assert result["registered_symbols"] == ["005930"]
    assert result["rows"][0]["linked_asset"] == "xyz:SMSN"
    assert result["rows"][0]["long_notional_usd"] == 1000
    assert result["attempted_wallets"] == 1
    assert result["rows"][0]["recent_trade_count"] == 1
    assert len(calls) == 4  # meta 1 + leaderboard 1 + state 1 + fills 1


def test_partial_wallet_coverage_is_reported_as_partial() -> None:
    calls = {"state": 0}

    def fetch(method, url, payload):
        if url == INFO_URL and payload.get("type") == "clearinghouseState":
            calls["state"] += 1
            if calls["state"] == 1:
                raise RuntimeError("timeout")
        return _provider_fetch()(method, url, payload)

    result = StockWhalePositionProvider(fetch, max_accounts=4, min_account_value=50_000).snapshot(
        [{"symbol": "005930", "name": "삼성전자"}]
    )

    assert result["attempted_wallets"] == 2
    assert result["successful_wallets"] == 1
    assert result["status"] == "PARTIAL"  # 24중 2 를 OBSERVED 로 부르지 않는다


def test_failed_cycle_does_not_poison_the_next_delta_baseline() -> None:
    provider = StockWhalePositionProvider(_provider_fetch(), max_accounts=4)
    registered = [{"symbol": "005930", "name": "삼성전자"}]

    first = provider.snapshot(registered)
    assert first["rows"][0]["net_notional_usd"] == 1000

    provider._fetch_json = _provider_fetch(positions_ok=False, fills_ok=False)
    failed = provider.snapshot(registered)
    assert failed["status"] == "UNAVAILABLE"
    # 관측 실패 사이클은 delta 를 만들지 않는다(0 - 1000 = 전량 청산으로 읽히면 안 된다).
    assert failed["rows"][0]["delta_net_notional_usd"] is None
    assert failed["rows"][0]["position_blank_reason"]

    provider._fetch_json = _provider_fetch(notional="1200")
    recovered = provider.snapshot(registered)
    # 실패 사이클의 0 이 기준선이 됐다면 +1200(전액 신규 유입)으로 위조된다.
    assert recovered["rows"][0]["delta_net_notional_usd"] == 200


def test_unmapped_symbols_report_why_they_were_not_mapped() -> None:
    def fetch(method, url, payload):
        if url == INFO_URL and payload.get("type") == "meta":
            raise RuntimeError("meta down")
        return _provider_fetch()(method, url, payload)

    result = StockWhalePositionProvider(fetch, max_accounts=4).snapshot(
        [{"symbol": "AAPL", "name": "Apple"}]
    )

    assert result["rows"] == []
    assert result["status"] == "UNAVAILABLE"
    assert result["unmapped_symbols"] == ["AAPL"]
    assert result["unmapped_reasons"]["AAPL"] == "VENUE_UNIVERSE_UNAVAILABLE"
    assert result["errors"] == ["meta:RuntimeError"]
