"""License-gated Polymarket macro probabilities derived from finalized Polygon fills.

Polymarket's public Gamma/CLOB endpoints are region-blocked on the current Korean server. This
provider reads the public Polygon settlement ledger instead of routing around that restriction.
It exposes only the last finalized ``OrdersMatched`` fill for an exact, locally approved outcome
token mapping. Resting orders, best bid/ask and order submission are off-chain and outside this
provider's contract.

Every emitted probability is labelled ``LAST_CONFIRMED_ONCHAIN_FILL`` and ``CONTEXT_ONLY`` so it
cannot masquerade as an official forecast, an actual release or executable order evidence.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
from typing import Any
from urllib.parse import quote, urlparse

import httpx

POLYMARKET_LICENSE_ACK = "I_HAVE_WRITTEN_POLYMARKET_AND_ICE_PERMISSION"
REGISTRY_SCHEMA = "polymarket_macro_markets.v2"
CHECKPOINT_SCHEMA = "polymarket_onchain_cursor.v1"
SOURCE_TYPE = "PREDICTION_MARKET"
CHAIN_ID = 137

DEFAULT_POLYGON_RPC_URL = "https://polygon.publicnode.com"
_RPC_HOSTS = frozenset({"polygon.publicnode.com"})
_SOURCE_BASE = "https://polymarket.com/event/"
_EVIDENCE_BASE = "https://polygonscan.com/tx/"
_SLUG_RE = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
_BYTES32_RE = re.compile(r"^0x[0-9a-fA-F]{64}$")
_MAX_MARKETS = 12
_MAX_RPC_RESPONSE_BYTES = 20_000_000
_MAX_LOGS_PER_CALL = 50_000
_DEFAULT_BOOTSTRAP_BLOCKS = 500
_DEFAULT_BLOCKS_PER_CALL = 200
_DEFAULT_BLOCKS_PER_RUN = 2_500

# Official ctf-exchange-v2 Events.sol:
# keccak256("OrdersMatched(bytes32,address,uint8,uint256,uint256,uint256)")
_ORDERS_MATCHED_TOPIC = (
    "0x174b3811690657c217184f89418266767c87e4805d09680c39fc9c031c0cab7c"
)
# keccak256 of the official v2 CTFExchange.matchOrders ABI signature, first four bytes.
_MATCH_ORDERS_SELECTOR = "0x3c2b4399"
_EXCHANGE_ADDRESSES = {
    "CTF": "0xe111180000d2663c0091e4f400237545b87b996b",
    "NEG_RISK_CTF": "0xe2222d279d744050d28e00520010520000310f59",
}
_FIELD_MAX_LENGTHS = {
    "mapping_id": 160,
    "macro_event_id": 240,
    "condition_id": 66,
    "exchange": 32,
    "outcome_token_id": 78,
    "market_slug": 240,
    "expected_question": 500,
    "outcome_label": 120,
    "market_closes_at_utc": 80,
}

RpcCall = Callable[[str, list[object]], object]


@dataclass(frozen=True)
class PolymarketMacroConfig:
    rpc_call: RpcCall | None = None
    license_acknowledged: bool = False
    rpc_url: str = DEFAULT_POLYGON_RPC_URL
    timeout_sec: float = 30.0
    max_response_bytes: int = _MAX_RPC_RESPONSE_BYTES
    bootstrap_blocks: int = _DEFAULT_BOOTSTRAP_BLOCKS
    max_blocks_per_call: int = _DEFAULT_BLOCKS_PER_CALL
    max_blocks_per_run: int = _DEFAULT_BLOCKS_PER_RUN


@dataclass(frozen=True)
class PolymarketMacroResult:
    rows: tuple[dict[str, Any], ...]
    receipts: tuple[dict[str, Any], ...]
    errors: tuple[dict[str, str], ...]
    checkpoint: dict[str, Any]
    finalized_block: int | None
    scanned_through_block: int | None
    has_more: bool


def _zulu(value: datetime) -> str:
    if value.tzinfo is None:
        value = value.replace(tzinfo=UTC)
    return value.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def _parse_utc(value: str, *, field: str) -> datetime:
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ValueError(f"Polymarket {field} must be an ISO-8601 instant") from exc
    if parsed.tzinfo is None:
        raise ValueError(f"Polymarket {field} must include a timezone")
    return parsed.astimezone(UTC)


def _finite(value: object) -> float | None:
    if isinstance(value, bool):
        return None
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _hex_int(value: object, *, field: str) -> int:
    if not isinstance(value, str) or not value.startswith("0x"):
        raise ValueError(f"Polygon {field} must be a hex quantity")
    try:
        parsed = int(value, 16)
    except ValueError as exc:
        raise ValueError(f"Polygon {field} must be a hex quantity") from exc
    if parsed < 0:
        raise ValueError(f"Polygon {field} must be non-negative")
    return parsed


def _mapping_fingerprint(mapping: Mapping[str, str]) -> str:
    encoded = json.dumps(
        dict(mapping), ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode()
    return hashlib.sha256(encoded).hexdigest()


def _registry_fingerprint(mappings: Iterable[Mapping[str, str]]) -> str:
    encoded = json.dumps(
        [dict(mapping) for mapping in mappings],
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ":"),
    ).encode()
    return hashlib.sha256(encoded).hexdigest()


def parse_registry(payload: object) -> tuple[dict[str, str], ...]:
    """Validate the exact on-chain token registry; fuzzy aliases are not accepted."""
    if not isinstance(payload, Mapping) or payload.get("schema") != REGISTRY_SCHEMA:
        raise ValueError("Polymarket macro registry schema mismatch")
    raw_markets = payload.get("markets")
    if not isinstance(raw_markets, list):
        raise ValueError("Polymarket macro registry markets must be a list")
    if len(raw_markets) > _MAX_MARKETS:
        raise ValueError(f"Polymarket macro registry exceeds {_MAX_MARKETS} markets")

    required = tuple(_FIELD_MAX_LENGTHS)
    seen_mapping_ids: set[str] = set()
    seen_tokens: set[tuple[str, str]] = set()
    seen_outcomes: set[tuple[str, str]] = set()
    condition_identities: dict[str, tuple[str, str, str]] = {}
    parsed: list[dict[str, str]] = []
    for index, raw in enumerate(raw_markets):
        if not isinstance(raw, Mapping):
            raise ValueError(f"Polymarket macro registry row {index} must be an object")
        row = {key: str(raw.get(key) or "").strip() for key in required}
        missing = [key for key in required if not row[key]]
        if missing:
            raise ValueError(
                f"Polymarket macro registry row {index} missing fields: {missing}"
            )
        oversized = [
            key for key, limit in _FIELD_MAX_LENGTHS.items() if len(row[key]) > limit
        ]
        if oversized:
            raise ValueError(
                f"Polymarket macro registry row {index} oversized fields: {oversized}"
            )
        row["exchange"] = row["exchange"].upper()
        row["condition_id"] = row["condition_id"].lower()
        if row["mapping_id"] in seen_mapping_ids:
            raise ValueError(f"duplicate Polymarket mapping_id: {row['mapping_id']}")
        if row["exchange"] not in _EXCHANGE_ADDRESSES:
            raise ValueError(f"invalid Polymarket exchange for {row['mapping_id']}")
        if not _BYTES32_RE.fullmatch(row["condition_id"]):
            raise ValueError(f"invalid Polymarket condition_id for {row['mapping_id']}")
        try:
            token_id = int(row["outcome_token_id"])
        except ValueError as exc:
            raise ValueError(
                f"invalid Polymarket outcome_token_id for {row['mapping_id']}"
            ) from exc
        if token_id <= 0 or token_id >= 2**256:
            raise ValueError(
                f"invalid Polymarket outcome_token_id for {row['mapping_id']}"
            )
        row["outcome_token_id"] = str(token_id)
        if not _SLUG_RE.fullmatch(row["market_slug"]):
            raise ValueError(f"invalid Polymarket market_slug for {row['mapping_id']}")
        row["market_closes_at_utc"] = _zulu(
            _parse_utc(row["market_closes_at_utc"], field="market_closes_at_utc")
        )

        token_identity = (row["exchange"], row["outcome_token_id"])
        if token_identity in seen_tokens:
            raise ValueError(
                f"duplicate Polymarket outcome token: {row['exchange']} / "
                f"{row['outcome_token_id']}"
            )
        outcome_identity = (row["condition_id"], row["outcome_label"])
        if outcome_identity in seen_outcomes:
            raise ValueError(
                f"duplicate Polymarket condition outcome: {row['condition_id']} / "
                f"{row['outcome_label']}"
            )
        condition_identity = (
            row["market_slug"], row["expected_question"], row["market_closes_at_utc"]
        )
        prior_identity = condition_identities.get(row["condition_id"])
        if prior_identity is not None and prior_identity != condition_identity:
            raise ValueError(
                f"conflicting Polymarket condition identity: {row['condition_id']}"
            )

        seen_mapping_ids.add(row["mapping_id"])
        seen_tokens.add(token_identity)
        seen_outcomes.add(outcome_identity)
        condition_identities[row["condition_id"]] = condition_identity
        parsed.append(row)
    return tuple(parsed)


def _response_cap(config: PolymarketMacroConfig) -> int:
    return min(_MAX_RPC_RESPONSE_BYTES, max(1, int(config.max_response_bytes)))


def _default_rpc_call(config: PolymarketMacroConfig, method: str, params: list[object]) -> object:
    parsed = urlparse(config.rpc_url)
    if (
        parsed.scheme != "https"
        or parsed.hostname not in _RPC_HOSTS
        or parsed.username is not None
        or parsed.password is not None
        or parsed.port is not None
        or parsed.query
        or parsed.fragment
        or parsed.path not in {"", "/"}
    ):
        raise ValueError("Polygon RPC endpoint is not allowlisted")
    cap = _response_cap(config)
    request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    with httpx.Client(
        timeout=min(60.0, max(0.1, float(config.timeout_sec))),
        follow_redirects=False,
        headers={"Accept": "application/json", "User-Agent": "stockbot-v3/1.0"},
    ) as client, client.stream("POST", config.rpc_url, json=request) as response:
        response.raise_for_status()
        declared = response.headers.get("Content-Length")
        if declared:
            try:
                declared_bytes = int(declared)
            except ValueError as exc:
                raise ValueError("Polygon RPC Content-Length is invalid") from exc
            if declared_bytes < 0 or declared_bytes > cap:
                raise ValueError("Polygon RPC response exceeds size cap")
        chunks: list[bytes] = []
        received = 0
        for chunk in response.iter_bytes():
            received += len(chunk)
            if received > cap:
                raise ValueError("Polygon RPC response exceeds size cap")
            chunks.append(chunk)
    try:
        payload = json.loads(b"".join(chunks))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise ValueError("Polygon RPC response is not valid JSON") from exc
    if not isinstance(payload, Mapping):
        raise ValueError("Polygon RPC response must be an object")
    if payload.get("error") is not None:
        error = payload.get("error")
        code = error.get("code") if isinstance(error, Mapping) else "UNKNOWN"
        raise RuntimeError(f"Polygon RPC {method} failed with code {code}")
    if "result" not in payload:
        raise ValueError("Polygon RPC response is missing result")
    return payload["result"]


def _decode_orders_matched(raw: object) -> dict[str, Any]:
    if not isinstance(raw, Mapping):
        raise ValueError("Polygon OrdersMatched log must be an object")
    address = str(raw.get("address") or "").lower()
    if address not in _EXCHANGE_ADDRESSES.values():
        raise ValueError("Polygon OrdersMatched exchange is not allowlisted")
    topics = raw.get("topics")
    if (
        not isinstance(topics, list)
        or len(topics) != 3
        or str(topics[0]).lower() != _ORDERS_MATCHED_TOPIC
    ):
        raise ValueError("Polygon OrdersMatched topics are malformed")
    data = str(raw.get("data") or "")
    if not data.startswith("0x") or len(data) != 2 + 64 * 4:
        raise ValueError("Polygon OrdersMatched data is malformed")
    try:
        words = [int(data[2 + i * 64 : 2 + (i + 1) * 64], 16) for i in range(4)]
    except ValueError as exc:
        raise ValueError("Polygon OrdersMatched data is malformed") from exc
    side, token_id, maker_amount, taker_amount = words
    if side not in {0, 1} or token_id <= 0 or maker_amount <= 0 or taker_amount <= 0:
        raise ValueError("Polygon OrdersMatched economic values are invalid")
    block_hash = str(raw.get("blockHash") or "").lower()
    tx_hash = str(raw.get("transactionHash") or "").lower()
    if not _BYTES32_RE.fullmatch(block_hash) or not _BYTES32_RE.fullmatch(tx_hash):
        raise ValueError("Polygon OrdersMatched hashes are malformed")
    if raw.get("removed") is not False:
        raise ValueError("Polygon OrdersMatched log is removed or unconfirmed")
    return {
        "address": address,
        "side": side,
        "token_id": token_id,
        "maker_amount": maker_amount,
        "taker_amount": taker_amount,
        "block_number": _hex_int(raw.get("blockNumber"), field="blockNumber"),
        "block_hash": block_hash,
        "transaction_hash": tx_hash,
        "transaction_index": _hex_int(
            raw.get("transactionIndex"), field="transactionIndex"
        ),
        "log_index": _hex_int(raw.get("logIndex"), field="logIndex"),
    }


def _fill_probability(fill: Mapping[str, Any]) -> float:
    try:
        maker = Decimal(int(fill["maker_amount"]))
        taker = Decimal(int(fill["taker_amount"]))
        probability = maker / taker if int(fill["side"]) == 0 else taker / maker
    except (InvalidOperation, ZeroDivisionError, TypeError, ValueError, KeyError) as exc:
        raise ValueError("Polygon fill price cannot be derived") from exc
    if not probability.is_finite() or probability <= 0 or probability > 1:
        raise ValueError("Polygon fill probability must be within (0, 1]")
    return float(probability)


def _market_from_fill(
    mapping: Mapping[str, str],
    fill: Mapping[str, Any],
    block: object,
    transaction: object,
    *,
    captured_at_utc: str,
) -> dict[str, Any]:
    if not isinstance(block, Mapping):
        raise ValueError("Polygon finalized block is missing")
    block_number = _hex_int(block.get("number"), field="block.number")
    block_hash = str(block.get("hash") or "").lower()
    if block_number != fill["block_number"] or block_hash != fill["block_hash"]:
        raise ValueError("Polygon log/block identity mismatch")
    if not isinstance(transaction, Mapping):
        raise ValueError("Polygon finalized transaction is missing")
    tx_hash = str(fill["transaction_hash"])
    tx_input = str(transaction.get("input") or "").lower()
    tx_to = str(transaction.get("to") or "").lower()
    tx_block_hash = str(transaction.get("blockHash") or "").lower()
    if (
        str(transaction.get("hash") or "").lower() != tx_hash
        or tx_to != fill["address"]
        or tx_block_hash != block_hash
        or _hex_int(transaction.get("blockNumber"), field="transaction.blockNumber")
        != block_number
        or not tx_input.startswith(_MATCH_ORDERS_SELECTOR)
        or len(tx_input) < 74
    ):
        raise ValueError("Polygon matchOrders transaction identity mismatch")
    transaction_condition_id = "0x" + tx_input[10:74]
    if transaction_condition_id != mapping["condition_id"]:
        raise ValueError("Polygon matchOrders condition_id identity mismatch")
    observed_at = datetime.fromtimestamp(
        _hex_int(block.get("timestamp"), field="block.timestamp"), tz=UTC
    )
    slug = mapping["market_slug"]
    return {
        "provider": "POLYMARKET",
        "provider_route": "POLYGON_ONCHAIN",
        "mapping_id": mapping["mapping_id"],
        "market_id": None,
        "condition_id": mapping["condition_id"],
        "outcome_token_id": mapping["outcome_token_id"],
        "market_slug": slug,
        "question": mapping["expected_question"],
        "outcome_label": mapping["outcome_label"],
        "probability": _fill_probability(fill),
        "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
        "observed_at_utc": _zulu(observed_at),
        "captured_at_utc": captured_at_utc,
        "provider_updated_at_utc": None,
        "market_closes_at_utc": mapping["market_closes_at_utc"],
        "volume_usd": None,
        "liquidity_usd": None,
        "source_url": f"{_SOURCE_BASE}{quote(slug, safe='-')}",
        "evidence_url": f"{_EVIDENCE_BASE}{tx_hash}#eventlog",
        "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
        "identity_verification": "FINALIZED_TRANSACTION_CONDITION_AND_TOKEN_ID",
        "decision_use": "CONTEXT_ONLY",
        "chain_id": CHAIN_ID,
        "confirmation_basis": "POLYGON_FINALIZED_BLOCK_TAG",
        "exchange": mapping["exchange"],
        "exchange_address": fill["address"],
        "side": "BUY" if fill["side"] == 0 else "SELL",
        "maker_amount_filled": str(fill["maker_amount"]),
        "taker_amount_filled": str(fill["taker_amount"]),
        "block_number": block_number,
        "block_hash": block_hash,
        "transaction_hash": tx_hash,
        "log_index": int(fill["log_index"]),
    }


def _empty_checkpoint(registry_sha256: str) -> dict[str, Any]:
    return {
        "schema": CHECKPOINT_SCHEMA,
        "chain_id": CHAIN_ID,
        "registry_sha256": registry_sha256,
        "last_scanned_finalized_block": None,
        "latest_by_mapping": {},
    }


def _prepare_checkpoint(
    checkpoint: object,
    mappings: tuple[dict[str, str], ...],
) -> dict[str, Any]:
    registry_sha256 = _registry_fingerprint(mappings)
    if checkpoint is None:
        return _empty_checkpoint(registry_sha256)
    if not isinstance(checkpoint, Mapping):
        raise ValueError("Polymarket on-chain checkpoint must be an object")
    if checkpoint.get("schema") != CHECKPOINT_SCHEMA or checkpoint.get("chain_id") != CHAIN_ID:
        raise ValueError("Polymarket on-chain checkpoint identity mismatch")
    raw_latest = checkpoint.get("latest_by_mapping")
    if not isinstance(raw_latest, Mapping):
        raise ValueError("Polymarket on-chain checkpoint latest map is invalid")
    mapping_by_id = {mapping["mapping_id"]: mapping for mapping in mappings}
    latest: dict[str, Any] = {}
    for mapping_id, raw in raw_latest.items():
        mapping = mapping_by_id.get(str(mapping_id))
        if mapping is None:
            continue
        if not isinstance(raw, Mapping) or not isinstance(raw.get("market"), Mapping):
            raise ValueError("Polymarket on-chain checkpoint market is invalid")
        if raw.get("mapping_fingerprint") != _mapping_fingerprint(mapping):
            continue
        market = dict(raw["market"])
        probability = _finite(market.get("probability"))
        if (
            market.get("mapping_id") != mapping_id
            or market.get("mapping_basis") != "EXACT_ONCHAIN_TOKEN_REGISTRY"
            or probability is None
            or not 0 < probability <= 1
        ):
            raise ValueError("Polymarket on-chain checkpoint market identity is invalid")
        latest[str(mapping_id)] = dict(raw)
    same_registry = checkpoint.get("registry_sha256") == registry_sha256
    cursor = checkpoint.get("last_scanned_finalized_block") if same_registry else None
    if cursor is not None and (isinstance(cursor, bool) or not isinstance(cursor, int) or cursor < 0):
        raise ValueError("Polymarket on-chain checkpoint cursor is invalid")
    return {
        "schema": CHECKPOINT_SCHEMA,
        "chain_id": CHAIN_ID,
        "registry_sha256": registry_sha256,
        "last_scanned_finalized_block": cursor,
        "latest_by_mapping": latest,
    }


def _rpc_error(error_code: str, exc: Exception, **context: object) -> dict[str, str]:
    return {
        "error_code": error_code,
        "error_type": type(exc).__name__,
        **{key: str(value) for key, value in context.items()},
    }


def collect_polymarket_macro_probabilities(
    mappings: Iterable[Mapping[str, str]],
    *,
    now: datetime,
    config: PolymarketMacroConfig,
    checkpoint: object = None,
) -> PolymarketMacroResult:
    """Collect exact configured outcome tokens from finalized Polygon settlement logs."""
    if not config.license_acknowledged:
        raise PermissionError("Polymarket and ICE data permission is not acknowledged")
    mapping_rows = tuple(dict(row) for row in mappings)
    if len(mapping_rows) > _MAX_MARKETS:
        raise ValueError(f"Polymarket collection exceeds {_MAX_MARKETS} markets")
    state = _prepare_checkpoint(checkpoint, mapping_rows)
    captured_at = _zulu(now)
    if not mapping_rows:
        return PolymarketMacroResult((), (), (), state, None, None, False)

    rpc = config.rpc_call or (lambda method, params: _default_rpc_call(config, method, params))
    errors: list[dict[str, str]] = []
    try:
        chain_id = _hex_int(rpc("eth_chainId", []), field="chainId")
        if chain_id != CHAIN_ID:
            raise ValueError(f"Polygon chain id mismatch: {chain_id}")
        finalized_header = rpc("eth_getBlockByNumber", ["finalized", False])
        if not isinstance(finalized_header, Mapping):
            raise ValueError("Polygon finalized block is unavailable")
        finalized_block = _hex_int(finalized_header.get("number"), field="finalized.number")
        finalized_hash = str(finalized_header.get("hash") or "").lower()
        if not _BYTES32_RE.fullmatch(finalized_hash):
            raise ValueError("Polygon finalized block hash is invalid")
    except Exception as exc:
        errors.append(_rpc_error("FINALITY_QUERY_ERROR", exc))
        return PolymarketMacroResult(
            (), (), tuple(errors), state, None, state["last_scanned_finalized_block"], False
        )

    bootstrap_blocks = min(5_000, max(1, int(config.bootstrap_blocks)))
    blocks_per_call = min(500, max(1, int(config.max_blocks_per_call)))
    blocks_per_run = min(10_000, max(1, int(config.max_blocks_per_run)))
    prior_cursor = state["last_scanned_finalized_block"]
    start = (
        max(0, finalized_block - bootstrap_blocks + 1)
        if prior_cursor is None
        else int(prior_cursor) + 1
    )
    if start > finalized_block:
        return PolymarketMacroResult((), (), (), state, finalized_block, prior_cursor, False)
    run_stop = min(finalized_block, start + blocks_per_run - 1)
    mapping_by_token = {
        (_EXCHANGE_ADDRESSES[mapping["exchange"]], int(mapping["outcome_token_id"])): mapping
        for mapping in mapping_rows
    }
    updated_event_ids: set[str] = set()
    scanned_through = prior_cursor
    cursor = start
    while cursor <= run_stop:
        chunk_stop = min(run_stop, cursor + blocks_per_call - 1)
        log_filter = {
            "fromBlock": hex(cursor),
            "toBlock": hex(chunk_stop),
            "address": list(_EXCHANGE_ADDRESSES.values()),
            "topics": [_ORDERS_MATCHED_TOPIC],
        }
        try:
            raw_logs = rpc("eth_getLogs", [log_filter])
            if not isinstance(raw_logs, list):
                raise ValueError("Polygon eth_getLogs result must be a list")
            if len(raw_logs) > _MAX_LOGS_PER_CALL:
                raise ValueError("Polygon eth_getLogs result exceeds log-count cap")
            fills = [_decode_orders_matched(raw) for raw in raw_logs]
            fills.sort(
                key=lambda fill: (
                    fill["block_number"], fill["transaction_index"], fill["log_index"]
                )
            )
            targeted: dict[str, tuple[dict[str, str], dict[str, Any]]] = {}
            for fill in fills:
                mapping = mapping_by_token.get((fill["address"], fill["token_id"]))
                if mapping is not None:
                    targeted[mapping["mapping_id"]] = (mapping, fill)
            block_headers: dict[str, object] = {}
            transactions: dict[str, object] = {}
            for _mapping, fill in targeted.values():
                block_hash = str(fill["block_hash"])
                if block_hash not in block_headers:
                    block_headers[block_hash] = rpc(
                        "eth_getBlockByHash", [block_hash, False]
                    )
                tx_hash = str(fill["transaction_hash"])
                if tx_hash not in transactions:
                    transactions[tx_hash] = rpc(
                        "eth_getTransactionByHash", [tx_hash]
                    )
            for mapping_id, (mapping, fill) in targeted.items():
                market = _market_from_fill(
                    mapping,
                    fill,
                    block_headers[str(fill["block_hash"])],
                    transactions[str(fill["transaction_hash"])],
                    captured_at_utc=captured_at,
                )
                state["latest_by_mapping"][mapping_id] = {
                    "mapping_fingerprint": _mapping_fingerprint(mapping),
                    "block_number": market["block_number"],
                    "log_index": market["log_index"],
                    "market": market,
                }
                updated_event_ids.add(mapping["macro_event_id"])
        except Exception as exc:
            errors.append(
                _rpc_error(
                    "LOG_RANGE_ERROR", exc, from_block=cursor, to_block=chunk_stop
                )
            )
            break
        scanned_through = chunk_stop
        state["last_scanned_finalized_block"] = chunk_stop
        cursor = chunk_stop + 1

    markets_by_event: dict[str, list[dict[str, Any]]] = {}
    mapping_by_id = {mapping["mapping_id"]: mapping for mapping in mapping_rows}
    for mapping_id, latest in state["latest_by_mapping"].items():
        mapping = mapping_by_id.get(mapping_id)
        if mapping is not None:
            markets_by_event.setdefault(mapping["macro_event_id"], []).append(
                dict(latest["market"])
            )

    rows: list[dict[str, Any]] = []
    receipts: list[dict[str, Any]] = []
    for event_id in sorted(updated_event_ids):
        markets = sorted(
            markets_by_event.get(event_id, []), key=lambda row: str(row["mapping_id"])
        )
        if not markets:
            continue
        row = {
            "event_id": event_id,
            "prediction_markets": markets,
            "prediction_market_captured_at_utc": captured_at,
        }
        evidence_hash = hashlib.sha256(
            json.dumps(
                row, ensure_ascii=False, sort_keys=True, separators=(",", ":")
            ).encode()
        ).hexdigest()
        rows.append(row)
        receipts.append({
            "event_id": event_id,
            "captured_at_utc": captured_at,
            "source_type": SOURCE_TYPE,
            "raw_sha256": evidence_hash,
        })
    has_more = scanned_through is None or int(scanned_through) < finalized_block
    return PolymarketMacroResult(
        tuple(rows), tuple(receipts), tuple(errors), state,
        finalized_block, scanned_through, has_more,
    )


__all__ = [
    "CHAIN_ID",
    "CHECKPOINT_SCHEMA",
    "DEFAULT_POLYGON_RPC_URL",
    "POLYMARKET_LICENSE_ACK",
    "REGISTRY_SCHEMA",
    "PolymarketMacroConfig",
    "PolymarketMacroResult",
    "collect_polymarket_macro_probabilities",
    "parse_registry",
]
