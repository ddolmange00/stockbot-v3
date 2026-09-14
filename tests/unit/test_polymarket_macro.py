import json
from datetime import UTC, datetime

import httpx
import pytest

import stockbot.markets.us.sources.polymarket_macro as subject
from stockbot.markets.us.sources.polymarket_macro import (
    PolymarketMacroConfig,
    collect_polymarket_macro_probabilities,
    parse_registry,
)

_CONDITION = "0x" + "a" * 64
_TOKEN_YES = "33339798372916037220786136133406478491116150628220441951753426683441228279665"
_TOKEN_NO = "47945908176629211070955964388512944900045792986503538917734382046977453685797"
_BLOCK_HASH = "0x" + "b" * 64
_TX_HASH = "0x" + "c" * 64
_FINAL_HASH = "0x" + "f" * 64
_MAPPING = {
    "mapping_id": "CPI-2026-09-YES",
    "macro_event_id": "US:BLS:CPI:2026-09-11",
    "condition_id": _CONDITION,
    "exchange": "NEG_RISK_CTF",
    "outcome_token_id": _TOKEN_YES,
    "market_slug": "will-cpi-be-above-3-in-september-2026",
    "expected_question": "Will CPI be above 3% in September 2026?",
    "outcome_label": "Yes",
    "market_closes_at_utc": "2026-09-11T12:30:00Z",
}


def _word(value: int) -> str:
    return f"{value:064x}"


def _log(
    *,
    token_id: str = _TOKEN_YES,
    side: int = 0,
    maker_amount: int = 630_000,
    taker_amount: int = 1_000_000,
    block_number: int = 118,
    block_hash: str = _BLOCK_HASH,
    log_index: int = 7,
) -> dict:
    return {
        "address": "0xe2222d279d744050d28e00520010520000310f59",
        "topics": [subject._ORDERS_MATCHED_TOPIC, "0x" + "1" * 64, "0x" + "2" * 64],
        "data": "0x" + "".join(
            _word(value)
            for value in (side, int(token_id), maker_amount, taker_amount)
        ),
        "blockNumber": hex(block_number),
        "blockHash": block_hash,
        "transactionHash": _TX_HASH,
        "transactionIndex": "0x2",
        "logIndex": hex(log_index),
        "removed": False,
    }


def _rpc(logs: list[dict], *, finalized: int = 120):
    calls: list[tuple[str, list[object]]] = []
    block_by_hash = {
        str(log["blockHash"]): {
            "number": log["blockNumber"],
            "hash": log["blockHash"],
            "timestamp": hex(1_787_830_000 + int(log["blockNumber"], 16)),
        }
        for log in logs
    }
    transaction_by_hash = {
        str(log["transactionHash"]): {
            "hash": log["transactionHash"],
            "to": log["address"],
            "blockNumber": log["blockNumber"],
            "blockHash": log["blockHash"],
            "input": subject._MATCH_ORDERS_SELECTOR + _CONDITION[2:] + "0" * 64,
        }
        for log in logs
    }

    def call(method: str, params: list[object]) -> object:
        calls.append((method, params))
        if method == "eth_chainId":
            return "0x89"
        if method == "eth_getBlockByNumber":
            assert params == ["finalized", False]
            return {"number": hex(finalized), "hash": _FINAL_HASH}
        if method == "eth_getLogs":
            query = params[0]
            assert isinstance(query, dict)
            start = int(str(query["fromBlock"]), 16)
            stop = int(str(query["toBlock"]), 16)
            return [
                log for log in logs
                if start <= int(str(log["blockNumber"]), 16) <= stop
            ]
        if method == "eth_getBlockByHash":
            return block_by_hash[str(params[0])]
        if method == "eth_getTransactionByHash":
            return transaction_by_hash[str(params[0])]
        raise AssertionError(f"unexpected RPC method: {method}")

    return call, calls


def test_registry_requires_exact_versioned_onchain_identity():
    rows = parse_registry({"schema": "polymarket_macro_markets.v2", "markets": [_MAPPING]})
    assert rows == (_MAPPING,)

    with pytest.raises(ValueError, match="schema mismatch"):
        parse_registry({"schema": "polymarket_macro_markets.v1", "markets": []})
    with pytest.raises(ValueError, match="missing fields"):
        parse_registry({
            "schema": "polymarket_macro_markets.v2",
            "markets": [{"mapping_id": "only-one-field"}],
        })
    with pytest.raises(ValueError, match="duplicate Polymarket outcome token"):
        parse_registry({
            "schema": "polymarket_macro_markets.v2",
            "markets": [_MAPPING, {**_MAPPING, "mapping_id": "DUPLICATE", "outcome_label": "No"}],
        })
    with pytest.raises(ValueError, match="invalid Polymarket condition_id"):
        parse_registry({
            "schema": "polymarket_macro_markets.v2",
            "markets": [{**_MAPPING, "condition_id": "0xabc"}],
        })
    with pytest.raises(ValueError, match="invalid Polymarket exchange"):
        parse_registry({
            "schema": "polymarket_macro_markets.v2",
            "markets": [{**_MAPPING, "exchange": "UNKNOWN"}],
        })


def test_collection_refuses_rpc_without_independent_license_ack():
    calls: list[tuple[str, list[object]]] = []
    with pytest.raises(PermissionError, match="permission is not acknowledged"):
        collect_polymarket_macro_probabilities(
            [_MAPPING],
            now=datetime(2026, 8, 27, tzinfo=UTC),
            config=PolymarketMacroConfig(
                rpc_call=lambda method, params: calls.append((method, params))
            ),
        )
    assert calls == []


def test_collection_projects_finalized_buy_fill_as_context_only_probability():
    rpc, calls = _rpc([_log()])
    result = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, 1, 2, 3, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=rpc,
            license_acknowledged=True,
            bootstrap_blocks=20,
        ),
    )

    assert calls[0][0] == "eth_chainId"
    assert calls[1] == ("eth_getBlockByNumber", ["finalized", False])
    log_filter = next(params[0] for method, params in calls if method == "eth_getLogs")
    assert log_filter["fromBlock"] == hex(101)
    assert log_filter["toBlock"] == hex(120)
    assert log_filter["topics"] == [subject._ORDERS_MATCHED_TOPIC]
    assert len(result.rows) == len(result.receipts) == 1
    market = result.rows[0]["prediction_markets"][0]
    assert market["probability"] == 0.63
    assert market["probability_basis"] == "LAST_CONFIRMED_ONCHAIN_FILL"
    assert market["mapping_basis"] == "EXACT_ONCHAIN_TOKEN_REGISTRY"
    assert market["confirmation_basis"] == "POLYGON_FINALIZED_BLOCK_TAG"
    assert market["provider_route"] == "POLYGON_ONCHAIN"
    assert market["decision_use"] == "CONTEXT_ONLY"
    assert market["outcome_token_id"] == _TOKEN_YES
    assert market["block_number"] == 118 and market["log_index"] == 7
    assert market["evidence_url"] == f"https://polygonscan.com/tx/{_TX_HASH}#eventlog"
    assert result.receipts[0]["source_type"] == "PREDICTION_MARKET"
    assert len(result.receipts[0]["raw_sha256"]) == 64
    assert result.checkpoint["last_scanned_finalized_block"] == 120
    assert result.errors == () and result.has_more is False


def test_sell_fill_uses_collateral_over_token_amount():
    rpc, _calls = _rpc([
        _log(side=1, maker_amount=1_000_000, taker_amount=438_480)
    ])
    result = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=rpc, license_acknowledged=True, bootstrap_blocks=20
        ),
    )
    market = result.rows[0]["prediction_markets"][0]
    assert market["side"] == "SELL"
    assert market["probability"] == 0.43848


def test_cursor_is_incremental_and_full_event_snapshot_keeps_prior_outcome():
    no_mapping = {**_MAPPING, "mapping_id": "CPI-2026-09-NO", "outcome_token_id": _TOKEN_NO,
                  "outcome_label": "No"}
    mappings = parse_registry({
        "schema": "polymarket_macro_markets.v2", "markets": [_MAPPING, no_mapping]
    })
    first_log = _log(
        token_id=_TOKEN_NO, side=1, maker_amount=1_000_000, taker_amount=370_000,
        block_number=100, block_hash="0x" + "d" * 64,
    )
    first_rpc, _calls = _rpc([first_log], finalized=100)
    first = collect_polymarket_macro_probabilities(
        mappings,
        now=datetime(2026, 8, 27, 0, 0, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=first_rpc, license_acknowledged=True, bootstrap_blocks=10
        ),
    )

    second_log = _log(block_number=110, block_hash=_BLOCK_HASH)
    second_rpc, second_calls = _rpc([second_log], finalized=110)
    second = collect_polymarket_macro_probabilities(
        mappings,
        now=datetime(2026, 8, 27, 0, 10, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=second_rpc, license_acknowledged=True, bootstrap_blocks=10
        ),
        checkpoint=first.checkpoint,
    )

    query = next(params[0] for method, params in second_calls if method == "eth_getLogs")
    assert query["fromBlock"] == hex(101) and query["toBlock"] == hex(110)
    markets = second.rows[0]["prediction_markets"]
    assert [market["outcome_label"] for market in markets] == ["No", "Yes"]
    assert {market["probability"] for market in markets} == {0.37, 0.63}


def test_unrelated_token_advances_cursor_without_publishing_a_probability():
    rpc, _calls = _rpc([_log(token_id="999")])
    result = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=rpc, license_acknowledged=True, bootstrap_blocks=20
        ),
    )
    assert result.rows == () and result.receipts == () and result.errors == ()
    assert result.checkpoint["last_scanned_finalized_block"] == 120


def test_wrong_chain_and_malformed_log_fail_closed_without_advancing_cursor():
    def wrong_chain(method, _params):
        return "0x1" if method == "eth_chainId" else None

    wrong = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(rpc_call=wrong_chain, license_acknowledged=True),
    )
    assert wrong.errors[0]["error_code"] == "FINALITY_QUERY_ERROR"
    assert wrong.checkpoint["last_scanned_finalized_block"] is None

    malformed = _log()
    malformed["data"] = "0x00"
    rpc, _calls = _rpc([malformed])
    broken = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=rpc, license_acknowledged=True, bootstrap_blocks=20
        ),
    )
    assert broken.rows == ()
    assert broken.errors[0]["error_code"] == "LOG_RANGE_ERROR"
    assert broken.checkpoint["last_scanned_finalized_block"] is None


def test_transaction_condition_id_must_match_the_exact_registry():
    base_rpc, _calls = _rpc([_log()])

    def wrong_condition_rpc(method, params):
        result = base_rpc(method, params)
        if method == "eth_getTransactionByHash":
            result = dict(result)
            result["input"] = subject._MATCH_ORDERS_SELECTOR + "d" * 64 + "0" * 64
        return result

    rejected = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=wrong_condition_rpc, license_acknowledged=True, bootstrap_blocks=20
        ),
    )
    assert rejected.rows == ()
    assert rejected.errors[0]["error_code"] == "LOG_RANGE_ERROR"
    assert rejected.checkpoint["last_scanned_finalized_block"] is None


def test_registry_change_resets_cursor_and_drops_changed_mapping_cache():
    rpc, _calls = _rpc([_log()], finalized=120)
    first = collect_polymarket_macro_probabilities(
        [_MAPPING],
        now=datetime(2026, 8, 27, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=rpc, license_acknowledged=True, bootstrap_blocks=20
        ),
    )
    changed = {**_MAPPING, "expected_question": "A corrected exact question?"}
    empty_rpc, calls = _rpc([], finalized=130)
    second = collect_polymarket_macro_probabilities(
        [changed],
        now=datetime(2026, 8, 27, 1, tzinfo=UTC),
        config=PolymarketMacroConfig(
            rpc_call=empty_rpc, license_acknowledged=True, bootstrap_blocks=10
        ),
        checkpoint=first.checkpoint,
    )
    query = next(params[0] for method, params in calls if method == "eth_getLogs")
    assert query["fromBlock"] == hex(121)
    assert second.checkpoint["latest_by_mapping"] == {}


def test_default_rpc_client_rejects_unapproved_host_and_streams_with_cap(monkeypatch):
    with pytest.raises(ValueError, match="not allowlisted"):
        subject._default_rpc_call(
            PolymarketMacroConfig(rpc_url="https://example.com"), "eth_chainId", []
        )

    original_client = httpx.Client
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "result": "x" * 5_000}).encode()

    def handler(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, content=body)

    def mock_client(**kwargs):
        return original_client(transport=httpx.MockTransport(handler), **kwargs)

    monkeypatch.setattr(subject.httpx, "Client", mock_client)
    with pytest.raises(ValueError, match="response exceeds size cap"):
        subject._default_rpc_call(
            PolymarketMacroConfig(max_response_bytes=500), "eth_chainId", []
        )
