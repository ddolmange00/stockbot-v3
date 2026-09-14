"""Public Bybit equity-token/perpetual catalog with explicit product semantics.

The two product families are intentionally never normalized into one ambiguous
"tokenized stock" type: xStocks are backed spot tokens, while TradFi contracts
are cash-settled derivatives with no ownership rights.
"""

from __future__ import annotations

import math
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from typing import Any

BYBIT_INSTRUMENTS_URL = "https://api.bybit.com/v5/market/instruments-info"
BYBIT_TICKERS_URL = "https://api.bybit.com/v5/market/tickers"
SOURCE_XSTOCK = "BYBIT_XSTOCK_SPOT"
SOURCE_TRADFI_PERP = "BYBIT_TRADFI_PERP"
TOKENIZED_MARKETS_SCHEMA = "tokenized_markets.v1"

_KOREAN_PERP_NAMES = {
    "HYUNDAIUSDT": "현대차",
    "SKHYNIXUSDT": "SK하이닉스",
    "SKHYUSDT": "SK하이닉스 ADR",
    "SAMSUNGUSDT": "삼성전자",
    "SAMSUNGEMUSDT": "삼성전자 우선주",
}


def _finite(value: Any) -> float | None:
    if value is None or isinstance(value, bool):
        return None
    try:
        parsed = float(value)
    except (TypeError, ValueError):
        return None
    return parsed if math.isfinite(parsed) else None


class BybitResponseError(RuntimeError):
    """Bybit 가 본문으로 돌려준 에러(retCode != 0). 조용한 빈 목록으로 강등하지 않는다."""

    def __init__(self, ret_code: str, ret_msg: str) -> None:
        super().__init__(f"bybit retCode={ret_code} retMsg={ret_msg}")
        self.ret_code = ret_code
        self.ret_msg = ret_msg


def _result_rows(payload: Any) -> list[Mapping[str, Any]]:
    """정상 응답의 행 목록. 본문 에러·형식 파손은 예외로 올려 영수증에 남긴다."""
    if not isinstance(payload, Mapping):
        raise ValueError("bybit response must be an object")
    ret_code = str(payload.get("retCode"))
    if ret_code != "0":
        raise BybitResponseError(ret_code, str(payload.get("retMsg") or ""))
    result = payload.get("result")
    rows = result.get("list") if isinstance(result, Mapping) else None
    if not isinstance(rows, list):
        raise ValueError("bybit result.list is missing")
    return [row for row in rows if isinstance(row, Mapping)]


def bybit_next_cursor(payload: Any) -> str:
    """페이지 절단 표식(``nextPageCursor``). 빈 문자열 = 절단 없음."""
    result = payload.get("result") if isinstance(payload, Mapping) else None
    if not isinstance(result, Mapping):
        return ""
    return str(result.get("nextPageCursor") or "").strip()


@dataclass(frozen=True)
class TokenizedMarketRow:
    source_type: str
    venue: str
    symbol: str
    display_name: str
    base_coin: str
    quote_coin: str
    status: str
    product_kind: str
    shareholder_rights: bool
    underlying_multiplier: float | None
    last_price: float | None
    mark_price: float | None
    index_price: float | None
    underlying_equivalent_price: float | None
    change_24h_pct: float | None
    turnover_24h: float | None
    underlying_market: str | None
    fetched_at_utc: str
    disclaimer: str


def parse_bybit_market(
    instruments_payload: Any,
    tickers_payload: Any,
    *,
    source_type: str,
    fetched_at_utc: str,
) -> list[TokenizedMarketRow]:
    if source_type not in {SOURCE_XSTOCK, SOURCE_TRADFI_PERP}:
        raise ValueError("unsupported tokenized-market source type")
    tickers = {
        str(row.get("symbol") or ""): row for row in _result_rows(tickers_payload)
    }
    output: list[TokenizedMarketRow] = []
    for instrument in _result_rows(instruments_payload):
        symbol = str(instrument.get("symbol") or "").strip()
        if not symbol:
            continue
        ticker = tickers.get(symbol, {})
        multiplier = _finite(instrument.get("xstockMultiplier"))
        last = _finite(ticker.get("lastPrice"))
        is_spot = source_type == SOURCE_XSTOCK
        equivalent = (
            last / multiplier
            if is_spot and last is not None and multiplier is not None and multiplier > 0
            else None
        )
        output.append(
            TokenizedMarketRow(
                source_type=source_type,
                venue="bybit",
                symbol=symbol,
                display_name=_KOREAN_PERP_NAMES.get(
                    symbol, str(instrument.get("baseCoin") or symbol)
                ),
                base_coin=str(instrument.get("baseCoin") or ""),
                quote_coin=str(instrument.get("quoteCoin") or ""),
                status=str(instrument.get("status") or "UNKNOWN"),
                product_kind=(
                    "BACKED_EQUITY_TOKEN_SPOT" if is_spot else "EQUITY_PERPETUAL"
                ),
                shareholder_rights=False,
                underlying_multiplier=multiplier,
                last_price=last,
                mark_price=_finite(ticker.get("markPrice")),
                index_price=_finite(ticker.get("indexPrice")),
                underlying_equivalent_price=equivalent,
                change_24h_pct=(
                    round(change_ratio * 100, 8)
                    if (change_ratio := _finite(ticker.get("price24hPcnt"))) is not None
                    else None
                ),
                turnover_24h=_finite(ticker.get("turnover24h")),
                underlying_market="KR" if symbol in _KOREAN_PERP_NAMES else None,
                fetched_at_utc=fetched_at_utc,
                disclaimer=(
                    "Backed 발행 현물 토큰; 직접 주주권·의결권·배당 청구권 없음."
                    if is_spot
                    else "USDT 결제 파생상품; 기초주식 소유권·의결권·배당권 없음."
                ),
            )
        )
    return output


FetchJson = Callable[[str, Mapping[str, str]], Any]


class TokenizedMarketsProvider:
    def __init__(self, fetch_json: FetchJson | None = None) -> None:
        self._fetch_json = fetch_json or self._http_fetch

    @staticmethod
    def _http_fetch(url: str, params: Mapping[str, str]) -> Any:
        import httpx

        response = httpx.get(
            url,
            params=dict(params),
            timeout=10.0,
            headers={"User-Agent": "stockbot-tokenized-observe/1.0"},
            follow_redirects=False,
        )
        response.raise_for_status()
        return response.json()

    def snapshot(self) -> dict[str, Any]:
        observed = datetime.now(UTC).isoformat()
        rows: list[TokenizedMarketRow] = []
        errors: list[str] = []
        truncated: list[str] = []
        requests: Sequence[tuple[str, str, str]] = (
            ("spot", "xstocks", SOURCE_XSTOCK),
            ("linear", "stock", SOURCE_TRADFI_PERP),
        )
        for category, symbol_type, source_type in requests:
            try:
                instruments = self._fetch_json(
                    BYBIT_INSTRUMENTS_URL,
                    {"category": category, "symbolType": symbol_type, "limit": "1000"},
                )
                tickers = self._fetch_json(BYBIT_TICKERS_URL, {"category": category})
                rows.extend(
                    parse_bybit_market(
                        instruments,
                        tickers,
                        source_type=source_type,
                        fetched_at_utc=observed,
                    )
                )
                # 커서가 남아 있으면 이 패밀리는 첫 페이지만 본 것이다. 페이저는 없으므로
                # 최소한 절단 사실을 영수증에 남겨 "전량"으로 읽히지 않게 한다.
                for endpoint, payload in (("instruments", instruments), ("tickers", tickers)):
                    if bybit_next_cursor(payload):
                        truncated.append(f"{source_type}:{endpoint}")
            except BybitResponseError as exc:
                errors.append(f"{source_type}:RET_CODE_{exc.ret_code}")
            except Exception as exc:
                errors.append(f"{source_type}:{type(exc).__name__}")
        if not rows:
            status = "UNAVAILABLE"
        elif errors or truncated:
            status = "PARTIAL"
        else:
            status = "OBSERVED"
        return {
            "schema": TOKENIZED_MARKETS_SCHEMA,
            "status": status,
            "as_of": observed,
            "source": "Bybit public market API",
            "rows": [asdict(row) for row in rows],
            "counts": {
                source: sum(row.source_type == source for row in rows)
                for source in (SOURCE_XSTOCK, SOURCE_TRADFI_PERP)
            },
            "errors": errors,
            "truncated_pages": truncated,
            "blank_reason": None if rows else "Bybit 공개 상품·시세 응답 없음.",
        }


__all__ = [
    "SOURCE_TRADFI_PERP",
    "SOURCE_XSTOCK",
    "TOKENIZED_MARKETS_SCHEMA",
    "BybitResponseError",
    "TokenizedMarketRow",
    "TokenizedMarketsProvider",
    "bybit_next_cursor",
    "parse_bybit_market",
]
