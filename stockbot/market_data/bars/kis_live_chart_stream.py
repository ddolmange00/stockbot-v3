"""KIS KR/US 실시간 체결 프레임의 검증·정규화 경계.

컬럼 순서는 한국투자증권 공식 ``overseas_stock_functions_ws.py`` 의 HDFSCNT0 및
``domestic_stock_functions_ws.py`` 의 H0STCNT0 목록을 그대로 따른다. 네트워크 루프와 무관한
순수 파서를 분리해 실응답 fixture 없이도 신원·시각·수량 계약을 회귀 검증한다.
"""
from __future__ import annotations

import asyncio
import json
import logging
import math
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import httpx
from websockets.asyncio.client import connect

from stockbot.market_data.bars.live_chart_bars import LiveChartBook, TradeTick

_TZ_KR = ZoneInfo("Asia/Seoul")
_TZ_US = ZoneInfo("America/New_York")
_US_EXCHANGE = {"NAS": "NAS", "NYS": "NYS", "AMS": "AMS"}
log = logging.getLogger(__name__)


@dataclass(frozen=True, order=True)
class LiveTarget:
    market: str
    symbol: str
    exchange: str | None = None


def resolve_live_targets(
    watches: list[object], us_symbols: dict[str, str],
) -> tuple[set[LiveTarget], tuple[str, ...]]:
    """활성 마커와 검증된 미국 유니버스 거래소 → 구독 대상. 미확인 거래소는 추측하지 않는다."""
    venues = {"NASDAQ": "NAS", "NYSE": "NYS", "NYSE AMERICAN": "AMS", "AMEX": "AMS"}
    targets: set[LiveTarget] = set()
    skipped: list[str] = []
    for raw in watches:
        market = str(raw.get("market") if isinstance(raw, dict) else getattr(raw, "market", "")).upper()
        symbol = str(raw.get("symbol") if isinstance(raw, dict) else getattr(raw, "symbol", "")).upper()
        if market == "KR" and symbol:
            targets.add(LiveTarget("KR", symbol))
        elif market == "US" and symbol:
            exchange_name = str(us_symbols.get(symbol, "")).upper()
            venue = venues.get(exchange_name)
            if venue:
                targets.add(LiveTarget("US", symbol, venue))
            else:
                skipped.append(f"US_{symbol}_EXCHANGE_UNKNOWN")
    return targets, tuple(skipped)


def _finite(raw: str) -> float | None:
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) else None


def reconnect_delay(attempt: int) -> int:
    """1,2,4,…초 지수 백오프. 장애 중 무한 폭증하지 않도록 30초 상한."""
    return min(30, 2 ** max(0, int(attempt)))


def subscription_key(market: str, symbol: str, *, exchange: str | None) -> tuple[str, str]:
    board = str(market).upper()
    code = str(symbol).strip().upper()
    if board == "KR" and code.isdigit() and len(code) == 6:
        return "H0STCNT0", code
    venue = _US_EXCHANGE.get(str(exchange or "").upper())
    if board == "US" and venue and code and all(c.isalnum() or c in ".-" for c in code):
        return "HDFSCNT0", f"D{venue}{code}"
    raise ValueError(f"unsupported live subscription identity: {market!r}/{exchange!r}/{symbol!r}")


def subscription_keys(
    market: str, symbol: str, *, exchange: str | None,
) -> tuple[tuple[str, str], ...]:
    """All verified feeds needed for one visible instrument.

    US ``D`` is pre/regular/after and ``R`` is day market.  KR KRX and NXT use
    distinct TR ids.  Both are subscribed so the chart never silently labels one venue as
    the consolidated market.
    """
    board = str(market).upper()
    code = str(symbol).strip().upper()
    if board == "KR" and code.isdigit() and len(code) == 6:
        return (("H0STCNT0", code), ("H0NXCNT0", code))
    venue = _US_EXCHANGE.get(str(exchange or "").upper())
    day_venue = {"NAS": "BAQ", "NYS": "BAY", "AMS": "BAA"}.get(venue or "")
    if board == "US" and venue and day_venue and code and all(
        char.isalnum() or char in ".-" for char in code
    ):
        return (("HDFSCNT0", f"D{venue}{code}"), ("HDFSCNT0", f"R{day_venue}{code}"))
    raise ValueError(f"unsupported live subscription identity: {market!r}/{exchange!r}/{symbol!r}")


def heartbeat_reply(raw: str) -> str | None:
    try:
        payload = json.loads(raw)
    except (TypeError, json.JSONDecodeError):
        return None
    header = payload.get("header") if isinstance(payload, dict) else None
    return raw if isinstance(header, dict) and header.get("tr_id") == "PINGPONG" else None


def parse_kis_trade_frame(
    raw: str, *, expected: set[str],
) -> tuple[list[TradeTick], str | None]:
    """KIS ``0|TR|count|rows`` 프레임 → 검증된 체결. 실패는 typed reason과 빈 목록."""
    parts = raw.split("|", 3)
    if len(parts) != 4 or parts[0] != "0":
        return [], "MALFORMED_FRAME"
    tr_id, raw_count, payload = parts[1], parts[2], parts[3]
    if tr_id not in {"H0STCNT0", "H0NXCNT0", "HDFSCNT0"}:
        return [], "UNSUPPORTED_TR"
    try:
        count = int(raw_count)
    except ValueError:
        return [], "COUNT_MISMATCH"
    # HDFSCNT0 wire 실측(2026-08-06): 공식 25개 컬럼 앞에 tr_key(DNASAAPL)가 붙어 26개.
    columns = 46 if tr_id in {"H0STCNT0", "H0NXCNT0"} else 26
    values = payload.split("^")
    if count < 1 or len(values) != count * columns:
        return [], "COUNT_MISMATCH"

    ticks: list[TradeTick] = []
    for index in range(count):
        row = values[index * columns:(index + 1) * columns]
        if tr_id in {"H0STCNT0", "H0NXCNT0"}:
            market, symbol, day, clock, price_i, size_i, total_i, tz = (
                "KR", row[0].strip().upper(), row[33], row[1], 2, 12, 13, _TZ_KR,
            )
            session = "NXT" if tr_id == "H0NXCNT0" else "REGULAR"
        else:
            subscription = row[0].strip().upper()
            market, symbol, day, clock, price_i, size_i, total_i, tz = (
                "US", row[1].strip().upper(), row[4], row[5], 11, 19, 20, _TZ_US,
            )
            if subscription.startswith("R"):
                session = "DAY"
            else:
                session = {"1": "REGULAR", "2": "PRE", "3": "AFTER"}.get(
                    row[25].strip(), ""
                )
        if f"{market}_{symbol}" not in expected:
            return [], "IDENTITY_MISMATCH"
        if tr_id == "HDFSCNT0" and not (
            subscription.startswith(("D", "R")) and subscription.endswith(symbol)
        ):
            return [], "SUBSCRIPTION_KEY_MISMATCH"
        if not session:
            return [], "UNSUPPORTED_SESSION"
        try:
            occurred = datetime.strptime(day + clock, "%Y%m%d%H%M%S").replace(tzinfo=tz)
        except ValueError:
            return [], "INVALID_TIMESTAMP"
        price, size, cumulative = _finite(row[price_i]), _finite(row[size_i]), _finite(row[total_i])
        if price is None or price <= 0 or size is None or size < 0 or cumulative is None or cumulative < 0:
            return [], "INVALID_NUMERIC"
        ticks.append(TradeTick(
            market=market, symbol=symbol, occurred_at=occurred, price=price, size=size,
            cumulative_volume=cumulative, source="kis_ws",
            session=session,
            event_id=f"{tr_id}|{symbol}|{day}{clock}|{price}|{size}|{cumulative}",
        ))
    return ticks, None


class KisLiveChartStream:
    """활성 조회 종목만 구독하는 read-only KIS 스트림.

    대상 변경은 연결을 새로 열어 구독 집합을 원자적으로 교체한다. 연결 장애는 capped backoff로
    재시도하며, 키·secret·approval token은 어떤 로그에도 넣지 않는다.
    """

    def __init__(
        self, *, app_key: str, app_secret: str, env: str,
        state_dir: str | Path, target_provider: Callable[[], set[LiveTarget]],
    ) -> None:
        self._app_key = app_key
        self._app_secret = app_secret
        self._env = env
        self._state_dir = state_dir
        self._targets = target_provider
        self._book = LiveChartBook.restore(state_dir)

    @property
    def _rest_base(self) -> str:
        return ("https://openapi.koreainvestment.com:9443" if self._env == "prod"
                else "https://openapivts.koreainvestment.com:29443")

    @property
    def _ws_url(self) -> str:
        return ("ws://ops.koreainvestment.com:21000" if self._env == "prod"
                else "ws://ops.koreainvestment.com:31000")

    async def _approval(self) -> str:
        async with httpx.AsyncClient(timeout=10) as client:
            response = await client.post(
                self._rest_base + "/oauth2/Approval",
                headers={"content-type": "application/json"},
                json={"grant_type": "client_credentials", "appkey": self._app_key,
                      "secretkey": self._app_secret},
            )
            response.raise_for_status()
            value = response.json().get("approval_key")
            if not isinstance(value, str) or not value:
                raise RuntimeError("KIS websocket approval response missing approval_key")
            return value

    @staticmethod
    def _request(approval: str, tr_id: str, tr_key: str) -> str:
        return json.dumps({
            "header": {"approval_key": approval, "custtype": "P", "tr_type": "1",
                       "content-type": "utf-8"},
            "body": {"input": {"tr_id": tr_id, "tr_key": tr_key}},
        }, separators=(",", ":"))

    async def run_forever(self) -> None:
        attempt = 0
        while True:
            targets = self._targets()
            if not targets:
                await asyncio.sleep(1)
                attempt = 0
                continue
            try:
                approval = await self._approval()
                expected = {f"{t.market}_{t.symbol}" for t in targets}
                async with connect(self._ws_url, ping_interval=None, close_timeout=5) as ws:
                    for target in sorted(targets):
                        for tr_id, tr_key in subscription_keys(
                            target.market, target.symbol, exchange=target.exchange,
                        ):
                            await ws.send(self._request(approval, tr_id, tr_key))
                            await asyncio.sleep(0.05)
                    attempt = 0
                    while True:
                        try:
                            raw = await asyncio.wait_for(ws.recv(), timeout=5)
                        except TimeoutError:
                            if self._targets() != targets:
                                break
                            continue
                        if not isinstance(raw, str):
                            continue
                        pong = heartbeat_reply(raw)
                        if pong is not None:
                            await ws.pong(pong.encode("utf-8"))
                            continue
                        ticks, error = parse_kis_trade_frame(raw, expected=expected)
                        if error is not None:
                            if error not in {"MALFORMED_FRAME"}:
                                log.debug("KIS live frame discarded: %s", error)
                            continue
                        changed = False
                        for tick in ticks:
                            changed = self._book.ingest(tick).accepted or changed
                        if changed:
                            self._book.save(self._state_dir)
                        if self._targets() != targets:
                            break
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                log.warning("KIS live chart stream disconnected: %s", type(exc).__name__)
                await asyncio.sleep(reconnect_delay(attempt))
                attempt += 1
