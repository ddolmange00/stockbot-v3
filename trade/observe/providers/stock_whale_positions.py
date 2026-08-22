"""Registered-stock Hyperliquid HIP-3 position consensus (read-only public data).

This observes large public Hyperliquid accounts and projects only positions
whose HIP-3 asset maps to a stock already registered in the local watchlist.
It is a derivative-position proxy, never an underlying shareholder trade.
"""

from __future__ import annotations

import math
import re
import time
from datetime import datetime, timezone
from typing import Any, Callable, Mapping, Sequence

LEADERBOARD_URL = "https://stats-data.hyperliquid.xyz/Mainnet/leaderboard"
INFO_URL = "https://api.hyperliquid.xyz/info"
STOCK_WHALE_SCHEMA = "external_position_consensus.v1"

_KR_HIP3 = {
    "005930": ("삼성전자", "xyz:SMSN"),
    "000660": ("SK하이닉스", "xyz:SKHX"),
    "005380": ("현대차", "xyz:HYUNDAI"),
}
_US_SYMBOL = re.compile(r"^[A-Z][A-Z0-9]{0,9}$")


def _finite(value: Any) -> float | None:
    if value is None or isinstance(value, bool):
        return None
    try:
        parsed = float(value)
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


def stock_asset_mapping(symbol: str, name: str | None = None) -> dict[str, str] | None:
    normalized = str(symbol or "").strip().upper()
    if normalized in _KR_HIP3:
        display, asset = _KR_HIP3[normalized]
        return {"symbol": normalized, "name": name or display, "asset": asset}
    if _US_SYMBOL.fullmatch(normalized):
        return {"symbol": normalized, "name": name or normalized, "asset": f"xyz:{normalized}"}
    return None


def select_large_accounts(payload: Any, *, limit: int, min_account_value: float) -> list[str]:
    rows = payload.get("leaderboardRows") if isinstance(payload, Mapping) else None
    if not isinstance(rows, list):
        raise ValueError("leaderboardRows must be a list")
    candidates: list[tuple[float, str]] = []
    for row in rows:
        if not isinstance(row, Mapping):
            continue
        address = str(row.get("ethAddress") or "").strip().lower()
        value = _finite(row.get("accountValue"))
        if not re.fullmatch(r"0x[0-9a-f]{40}", address) or value is None:
            continue
        if value >= min_account_value:
            candidates.append((value, address))
    candidates.sort(key=lambda item: (-item[0], item[1]))
    return [address for _, address in candidates[:limit]]


def parse_target_positions(
    payload: Any,
    *,
    address: str,
    target_assets: set[str],
) -> list[dict[str, Any]]:
    rows = payload.get("assetPositions") if isinstance(payload, Mapping) else None
    if not isinstance(rows, list):
        raise ValueError("assetPositions must be a list")
    output: list[dict[str, Any]] = []
    for wrapper in rows:
        position = wrapper.get("position") if isinstance(wrapper, Mapping) else None
        if not isinstance(position, Mapping):
            continue
        asset = str(position.get("coin") or "").strip()
        size = _finite(position.get("szi"))
        notional = _finite(position.get("positionValue"))
        if asset not in target_assets or size in (None, 0) or notional is None:
            continue
        leverage = position.get("leverage")
        output.append({
            "address": address,
            "asset": asset,
            "side": "LONG" if size > 0 else "SHORT",
            "notional_usd": abs(notional),
            "entry_price": _finite(position.get("entryPx")),
            "mark_price": _finite(position.get("markPx")),
            "unrealized_pnl": _finite(position.get("unrealizedPnl")),
            "liquidation_price": _finite(position.get("liquidationPx")),
            "leverage": _finite(leverage.get("value")) if isinstance(leverage, Mapping) else None,
        })
    return output


def parse_target_fills(
    payload: Any,
    *,
    address: str,
    target_assets: set[str],
) -> list[dict[str, Any]]:
    if not isinstance(payload, list):
        raise ValueError("userFillsByTime must be a list")
    output: list[dict[str, Any]] = []
    for fill in payload:
        if not isinstance(fill, Mapping):
            continue
        asset = str(fill.get("coin") or "").strip()
        px = _finite(fill.get("px"))
        size = _finite(fill.get("sz"))
        at_ms = _finite(fill.get("time"))
        if asset not in target_assets or px is None or size is None or at_ms is None:
            continue
        side = str(fill.get("side") or "").upper()
        output.append({
            "address": address,
            "asset": asset,
            "side": "BUY" if side == "B" else ("SELL" if side == "A" else side),
            "direction": str(fill.get("dir") or ""),
            "price": px,
            "size": abs(size),
            "notional_usd": abs(px * size),
            "time_ms": int(at_ms),
            "closed_pnl": _finite(fill.get("closedPnl")),
            "crossed": bool(fill.get("crossed")),
        })
    return output


def aggregate_registered_positions(
    mappings: Sequence[Mapping[str, str]],
    positions: Sequence[Mapping[str, Any]],
    *,
    previous_net: Mapping[str, float] | None = None,
    fills: Sequence[Mapping[str, Any]] = (),
) -> list[dict[str, Any]]:
    previous_net = previous_net or {}
    output: list[dict[str, Any]] = []
    for mapping in mappings:
        asset = mapping["asset"]
        selected = [row for row in positions if row.get("asset") == asset]
        longs = [row for row in selected if row.get("side") == "LONG"]
        shorts = [row for row in selected if row.get("side") == "SHORT"]
        long_notional = sum(float(row.get("notional_usd") or 0) for row in longs)
        short_notional = sum(float(row.get("notional_usd") or 0) for row in shorts)
        total = long_notional + short_notional
        net = long_notional - short_notional
        top = sorted(selected, key=lambda row: -float(row.get("notional_usd") or 0))[:3]
        asset_fills = sorted(
            (row for row in fills if row.get("asset") == asset),
            key=lambda row: -int(row.get("time_ms") or 0),
        )
        buys = sum(float(row.get("notional_usd") or 0) for row in asset_fills if row.get("side") == "BUY")
        sells = sum(float(row.get("notional_usd") or 0) for row in asset_fills if row.get("side") == "SELL")
        output.append({
            "symbol": mapping["symbol"],
            "name": mapping["name"],
            "linked_asset": asset,
            "wallet_count": len({str(row.get("address")) for row in selected}),
            "long_wallets": len({str(row.get("address")) for row in longs}),
            "short_wallets": len({str(row.get("address")) for row in shorts}),
            "long_notional_usd": long_notional,
            "short_notional_usd": short_notional,
            "net_notional_usd": net,
            "delta_net_notional_usd": (
                net - previous_net[asset] if asset in previous_net else None
            ),
            "notional_long_ratio": long_notional / total if total > 0 else None,
            "top_positions": [dict(row) for row in top],
            "recent_trade_count": len(asset_fills),
            "recent_trade_wallets": len({str(row.get("address")) for row in asset_fills}),
            "recent_buy_notional_usd": buys,
            "recent_sell_notional_usd": sells,
            "recent_net_trade_usd": buys - sells,
            "recent_trades": [dict(row) for row in asset_fills[:8]],
        })
    return output


FetchJson = Callable[[str, str, Mapping[str, Any] | None], Any]


class StockWhalePositionProvider:
    def __init__(
        self,
        fetch_json: FetchJson | None = None,
        *,
        max_accounts: int = 24,
        min_account_value: float = 250_000.0,
    ) -> None:
        self._fetch_json = fetch_json or self._http_fetch
        self._max_accounts = max_accounts
        self._min_account_value = min_account_value
        self._previous_net: dict[str, float] = {}

    @staticmethod
    def _http_fetch(method: str, url: str, payload: Mapping[str, Any] | None) -> Any:
        import httpx

        response = httpx.request(
            method,
            url,
            json=dict(payload) if payload is not None else None,
            timeout=30.0,
            headers={"User-Agent": "stockbot-stock-whale-observe/1.0"},
            follow_redirects=False,
        )
        response.raise_for_status()
        return response.json()

    def snapshot(self, registered_rows: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
        observed = datetime.now(timezone.utc).isoformat()
        mappings: list[dict[str, str]] = []
        unmapped: list[str] = []
        seen: set[str] = set()
        for row in registered_rows:
            symbol = str(row.get("symbol") or "").strip().upper()
            if not symbol or symbol in seen:
                continue
            seen.add(symbol)
            mapping = stock_asset_mapping(symbol, str(row.get("name") or "") or None)
            if mapping is None:
                unmapped.append(symbol)
            else:
                mappings.append(mapping)
        if not mappings:
            return {
                "schema": STOCK_WHALE_SCHEMA,
                "status": "EMPTY",
                "as_of": observed,
                "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
                "rows": [],
                "registered_symbols": sorted(seen),
                "unmapped_symbols": sorted(unmapped),
                "attempted_wallets": 0,
                "successful_wallets": 0,
                "blank_reason": "등록 종목 중 Hyperliquid HIP-3 매핑 가능 심볼이 없습니다.",
                "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
            }
        leaderboard = self._fetch_json("GET", LEADERBOARD_URL, None)
        accounts = select_large_accounts(
            leaderboard,
            limit=self._max_accounts,
            min_account_value=self._min_account_value,
        )
        targets = {mapping["asset"] for mapping in mappings}
        positions: list[dict[str, Any]] = []
        fills: list[dict[str, Any]] = []
        errors: list[str] = []
        successful = 0
        for address in accounts:
            try:
                payload = self._fetch_json(
                    "POST",
                    INFO_URL,
                    {"type": "clearinghouseState", "user": address, "dex": "xyz"},
                )
                positions.extend(
                    parse_target_positions(payload, address=address, target_assets=targets)
                )
                successful += 1
            except Exception as exc:
                errors.append(f"{address[:8]}:{type(exc).__name__}")
            try:
                fill_payload = self._fetch_json(
                    "POST",
                    INFO_URL,
                    {
                        "type": "userFillsByTime",
                        "user": address,
                        "startTime": int((time.time() - 6 * 3600) * 1000),
                        "endTime": int(time.time() * 1000),
                        "aggregateByTime": True,
                    },
                )
                fills.extend(
                    parse_target_fills(fill_payload, address=address, target_assets=targets)
                )
            except Exception as exc:
                errors.append(f"fills:{address[:8]}:{type(exc).__name__}")
        rows = aggregate_registered_positions(
            mappings, positions, previous_net=self._previous_net, fills=fills
        )
        self._previous_net = {row["linked_asset"]: row["net_notional_usd"] for row in rows}
        return {
            "schema": STOCK_WHALE_SCHEMA,
            "status": "OBSERVED" if successful else "UNAVAILABLE",
            "as_of": observed,
            "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
            "source_type": "HL_HIP3_PERP",
            "rows": rows,
            "registered_symbols": sorted(seen),
            "unmapped_symbols": sorted(unmapped),
            "attempted_wallets": len(accounts),
            "successful_wallets": successful,
            "errors": errors,
            "blank_reason": None if successful else "대형 공개 계정의 xyz 포지션 조회 실패.",
            "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
        }


__all__ = [
    "INFO_URL",
    "LEADERBOARD_URL",
    "STOCK_WHALE_SCHEMA",
    "StockWhalePositionProvider",
    "aggregate_registered_positions",
    "parse_target_positions",
    "parse_target_fills",
    "select_large_accounts",
    "stock_asset_mapping",
]
