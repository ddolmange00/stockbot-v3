"""Registered-stock ownership facts kept separate from derivative positioning proxies."""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from datetime import date
from typing import Any

_UNDERLYING_EVENT_TYPES = frozenset({
    "DART_INSIDER", "DART_5PCT", "DART_TREASURY",
    "SEC_FORM4", "SEC_13DG", "SEC_13F",
})
_DERIVATIVE_TYPES = frozenset({"HL_HIP3_PERP", "BYBIT_TRADFI_PERP", "BYBIT_XSTOCK_SPOT"})


def _lag_days(trade_date: object, filing_date: object) -> int | None:
    try:
        if not trade_date or not filing_date:
            return None
        return (date.fromisoformat(str(filing_date)) - date.fromisoformat(str(trade_date))).days
    except ValueError:
        return None


def _underlying(row: Mapping[str, Any]) -> dict[str, Any] | None:
    event_type = str(row.get("event_type") or "").upper()
    if event_type not in _UNDERLYING_EVENT_TYPES:
        return None
    trade_date = row.get("trade_date") or row.get("transaction_date") or row.get("event_date")
    filing_date = row.get("filing_date") or row.get("filed_date")
    return {
        **dict(row),
        "event_type": event_type,
        "trade_date": trade_date,
        "filing_date": filing_date,
        "effective_date": row.get("effective_date"),
        "reported_shares": row.get("reported_shares", row.get("shares")),
        "reported_ratio": row.get("reported_ratio", row.get("holding_pct")),
        "delta_shares": row.get("delta_shares", row.get("shares_change")),
        "delta_ratio_pp": row.get("delta_ratio_pp", row.get("holding_pct_change")),
        "lag_days": row.get("lag_days", _lag_days(trade_date, filing_date)),
        "ownership_rights": True,
    }


def _proxy(row: Mapping[str, Any]) -> dict[str, Any] | None:
    source_type = str(row.get("source_type") or "").upper()
    if source_type not in _DERIVATIVE_TYPES:
        return None
    product_kind = {
        "HL_HIP3_PERP": "EQUITY_PERPETUAL",
        "BYBIT_TRADFI_PERP": "EQUITY_PERPETUAL",
        "BYBIT_XSTOCK_SPOT": "BACKED_EQUITY_TOKEN_SPOT",
    }[source_type]
    return {
        **dict(row),
        "source_type": source_type,
        "product_kind": product_kind,
        "ownership_rights": False,
        "rights_note": (
            "원주 주주권·의결권·배당 청구권을 부여하지 않는 외부 시장 프록시입니다."
        ),
    }


def build_stock_ownership_radar(
    registered_rows: Iterable[Mapping[str, Any]],
    dart: Iterable[Mapping[str, Any]],
    sec: Iterable[Mapping[str, Any]],
    derivative: Mapping[str, Any],
    registration_error: str | None = None,
) -> dict[str, Any]:
    registered: dict[str, dict[str, Any]] = {}
    for source in registered_rows:
        symbol = str(source.get("symbol") or "").strip().upper()
        if symbol:
            registered.setdefault(symbol, dict(source))
    underlying_by_symbol: dict[str, list[dict[str, Any]]] = {symbol: [] for symbol in registered}
    for source in (*tuple(dart), *tuple(sec)):
        symbol = str(source.get("symbol") or "").strip().upper()
        normalized = _underlying(source)
        if symbol in registered and normalized is not None:
            underlying_by_symbol[symbol].append(normalized)
    proxy_by_symbol: dict[str, dict[str, Any]] = {}
    for source in derivative.get("rows") or []:
        if not isinstance(source, Mapping):
            continue
        symbol = str(source.get("symbol") or "").strip().upper()
        normalized = _proxy({
            "source_type": derivative.get("source_type"),
            "as_of": derivative.get("as_of"),
            **dict(source),
        })
        if symbol in registered and normalized is not None:
            proxy_by_symbol.setdefault(symbol, normalized)
    proxy_status = str(derivative.get("status") or "OBSERVED").upper()
    rows = []
    for symbol, registration in registered.items():
        underlying = sorted(
            underlying_by_symbol[symbol],
            key=lambda row: str(row.get("filing_date") or ""),
            reverse=True,
        )
        proxy = proxy_by_symbol.get(symbol)
        ownership_as_of = max(
            (str(row.get("filing_date") or "") for row in underlying), default=""
        ) or None
        rows.append({
            "symbol": symbol,
            "name": registration.get("name"),
            "market": str(registration.get("market") or "KR").strip().upper(),
            "underlying_events": underlying,
            "derivative_proxy": proxy,
            "ownership_as_of": ownership_as_of,
            "proxy_as_of": proxy.get("as_of") if proxy else None,
            # 행에 프록시가 잡혔다는 사실이 수집 성공을 뜻하지 않는다(부분 성공·실패 사이클의
            # 잔여일 수 있다). 파생 소스 상태를 그대로 전파해 행 단위 재승격을 막는다.
            "proxy_status": proxy_status,
            "source_lag_note": "공시는 실제 거래·기준일 뒤 제출될 수 있습니다.",
            "status": "OBSERVED" if underlying or proxy else "EMPTY",
        })
    partial = proxy_status in {"UNAVAILABLE", "ERROR", "FAILED", "BROKEN"} or bool(
        derivative.get("error") or derivative.get("errors") or registration_error
    )
    if partial:
        status = "PARTIAL"
    elif any(row["status"] == "OBSERVED" for row in rows):
        status = "OBSERVED"
    else:
        status = "EMPTY"
    return {
        "schema": "stock_ownership_radar.v1",
        "status": status,
        "as_of": max(
            (str(row.get("ownership_as_of") or row.get("proxy_as_of") or "") for row in rows),
            default="",
        ) or None,
        "rows": rows,
        "registered_symbols": list(registered),
        "error": registration_error or derivative.get("error"),
        "registration_error": registration_error,
        "blank_reason": "등록 종목의 원주 공시·파생 프록시가 없습니다." if status == "EMPTY" else None,
    }


__all__ = ["build_stock_ownership_radar"]
