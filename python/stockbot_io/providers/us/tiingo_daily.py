"""Tiingo EOD 일봉 이력(US) — 무료 계정으로 lake US D1 의 깊이를 2010 년까지 늘리는 원천(`plan/DAT.md` DAT-17 백업 키 배선).

왜 Tiingo 인가(2026-10-04 비교 — `scripts/ops/backfill_us_history.py` 모듈 설명):

* KIS 해외 기간별시세(``HHDFS76240000``, 지금의 US 원가 원천)는 한 호출 100행이라 2010 년까지 종목당 ≈42 호출이고
  지금 상장된 종목만 부를 수 있다(시세 키는 러너와 공유).
* Massive(구 Polygon) 무료 = 이력 2년 — 지금 lake(KIS 520 세션)보다 얕다.
* Tiingo 무료(Starter) = 한 종목의 전 이력이 **한 호출**(``startDate``~``endDate``), 원가 OHLCV(``open``·``high``·``low``·
  ``close``·``volume``)와 조정값(``adj*``)·``splitFactor``·``divCash`` 가 같은 행에 온다. 한도 = 시간 50 · 일 1,000 ·
  **월 고유 종목 500**(가격표 실독 2026-09-19 · 2026-10-04 문서 번들 "Unique Symbols per Month 500"). 개인용 약관.

엔드포인트 ``GET https://api.tiingo.com/tiingo/daily/<ticker>/prices?startDate=YYYY-MM-DD&endDate=YYYY-MM-DD&format=json&
resampleFreq=daily``, 인증 = 헤더 ``Authorization: Token <key>``. 행 칸 이름은 Tiingo 공식 문서 표기이고 **실호출 전**이다.
이 provider 는 **원가**(``open``·``high``·``low``·``close``·``volume``)만 봉으로 쓴다 — 조정값은 DAT-13 계층이 계산한다
(KIS ``MODP=0`` 과 같은 뜻). 키는 헤더로만 가고 로그·예외·계보 어디에도 없다.

**US 가격 자릿수(소수 4자리, 러너가 읽는 US 의 한 scale)** — Tiingo 값의 일부는 4자리 가격을 32비트 부동소수로 담았다가
소수 6자리로 찍은 것이다(136.19 → ``136.190002``; 2026-10-06 실측: lake 의 Tiingo 426행 중 387행, 전부 $1 이상 SPY·QQQ).
가격이 소수 4자리를 넘으면: 그 가격의 4자리 반올림 ``p4`` 가 $1 이상이고 ``round6(float32(p4)) == 원문`` 이면 ``p4`` 로
되돌린다(인코딩 이름 :data:`FLOAT32_ENCODING` — 반올림이 아니라 알려진 인코딩의 결정적 역함수, $1 이상 가격은 Reg NMS
612 상 센트 단위라 원문이 실제 체결가일 수 없다). 그렇지 않은 값(1달러 미만의 5자리 가격 · ``449.823428`` 같은 중간값)은
그 행을 봉으로 쓰지 않고 사유를 ``rejected`` 에 남긴다 — 아무것도 반올림하지 않는다(리드 결정 2026-10-06). 되돌린 세션은
``decoded`` 에 남는다.
"""

from __future__ import annotations

import struct
import time
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from datetime import date
from decimal import ROUND_HALF_EVEN, Decimal, InvalidOperation
from typing import Any

import httpx

from ...normalize.bars import QUALITY_DEGRADED, NormalizeError, bars_row, session_open_ns
from ..base import ProviderError, RawPayload, payload_sha256

PROVIDER_ID = "tiingo_eod"
PROVIDER_VERSION = "1.0.0"
MARKET = "US"
BASE_URL = "https://api.tiingo.com/tiingo/daily/"
DEFAULT_TIMEOUT_S = 60.0
_PRICE_FIELDS = ("open", "high", "low", "close")


def tiingo_ticker(symbol: str) -> str:
    """우리 심볼 → Tiingo 표기(클래스 주식 ``BRK.B``·``BRK/B`` → ``BRK-B``)."""
    return symbol.replace(".", "-").replace("/", "-").lower()


class TiingoClient:
    """Tiingo 한 키. 호출 간격은 호출자가 정한다(시간 50 — 기본 쉼은 스크립트가 둔다)."""

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        *,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("Tiingo API 키가 비어 있다")
        self._key = api_key
        self._client = client
        self._timeout_s = timeout_s
        self._now_ns = now_ns

    def prices(self, symbol: str, start: date, end: date) -> RawPayload:
        """한 종목의 ``[start, end]`` 일봉 원문. 404 = 모르는 종목, 429 = 한도 — 둘 다 :class:`ProviderError`."""
        ticker = tiingo_ticker(symbol)
        endpoint = f"{ticker}/prices"
        params = {
            "startDate": start.isoformat(),
            "endDate": end.isoformat(),
            "format": "json",
            "resampleFreq": "daily",
        }
        try:
            response = self._client.get(
                BASE_URL + endpoint,
                params=params,
                headers={"Authorization": f"Token {self._key}", "Content-Type": "application/json"},
                timeout=self._timeout_s,
            )
        except httpx.HTTPError as exc:
            raise ProviderError(f"tiingo {ticker}: HTTP 전송 실패 ({type(exc).__name__})") from exc
        fetched_at_ns = int(self._now_ns())
        if response.status_code == 404:
            raise ProviderError(f"tiingo {ticker}: 404 — Tiingo 가 모르는 종목")
        if response.status_code == 429:
            raise ProviderError(f"tiingo {ticker}: 429 — 시간·일·월 한도")
        if response.status_code != 200:
            raise ProviderError(f"tiingo {ticker}: HTTP {response.status_code}")
        try:
            body = response.json()
        except ValueError as exc:
            raise ProviderError(f"tiingo {ticker}: 비-JSON 응답") from exc
        if not isinstance(body, list):
            # 오류는 {"detail": "..."} 로 온다 — 빈 목록으로 중화하지 않는다.
            detail = body.get("detail") if isinstance(body, dict) else type(body).__name__
            raise ProviderError(f"tiingo {ticker}: 행 목록이 아니다 ({detail})")
        return RawPayload(
            endpoint=endpoint,
            params=params,
            body={"rows": body},
            sha256=payload_sha256({"rows": body}),
            fetched_at_ns=fetched_at_ns,
        )


@dataclass
class TiingoHistory:
    """한 종목의 정규화 결과."""

    symbol: str
    #: 세션 → `bars` 행(원가).
    rows: dict[date, dict[str, Any]] = field(default_factory=dict)
    #: 세션 → 원가 종가(파리티 대조용).
    closes: dict[date, Decimal] = field(default_factory=dict)
    #: 봉으로 쓰지 않은 행 → 사유.
    rejected: list[str] = field(default_factory=list)
    #: 원천의 분할·배당 표시가 있던 세션(봉에는 싣지 않는다 — DAT-13 원천 후보로 manifest 에 센다).
    actions: list[str] = field(default_factory=list)
    #: 소수 4자리 가격으로 되돌린 세션(모듈 문서 "US 가격 자릿수") → 되돌린 칸.
    decoded: list[str] = field(default_factory=list)


#: US 가격의 소수 자릿수(러너의 `MarketId::price_scale` US).
US_PRICE_DECIMALS = 4
#: 되돌리는 인코딩의 이름(모듈 문서 "US 가격 자릿수") — manifest 메모에 그대로 적힌다.
FLOAT32_ENCODING = "float32_print_6dp"
_Q4 = Decimal(1).scaleb(-US_PRICE_DECIMALS)
_Q6 = Decimal("0.000001")


def us_price(value: Decimal) -> Decimal | None:
    """소수 4자리 안의 가격은 그대로, :data:`FLOAT32_ENCODING` 으로 찍힌 $1 이상 4자리 가격은 그 4자리 가격,
    그 밖은 ``None``(봉으로 쓰지 않는다)."""
    p4 = value.quantize(_Q4, rounding=ROUND_HALF_EVEN)
    if value == p4:
        return value
    if p4 < 1:
        return None
    (as_float32,) = struct.unpack("<f", struct.pack("<f", float(p4)))
    printed = Decimal(as_float32).quantize(_Q6, rounding=ROUND_HALF_EVEN)
    return p4 if printed == value else None


def _decimal(value: Any, where: str) -> Decimal:
    if isinstance(value, bool) or not isinstance(value, (int, float, str)):
        raise NormalizeError(f"{where}: 수치가 아니다 ({value!r})")
    try:
        number = Decimal(str(value))
    except InvalidOperation:
        raise NormalizeError(f"{where}: 수치가 아니다 ({value!r})") from None
    if not number.is_finite():
        raise NormalizeError(f"{where}: 유한하지 않다 ({value!r})")
    return number


def normalize(symbol: str, payload: RawPayload, sessions: Iterable[date]) -> TiingoHistory:
    """원문 → 원가 봉. 거래소 달력의 세션이 아닌 날·값이 0 이하·손상된 행은 봉이 아니라 ``rejected``."""
    calendar = set(sessions)
    out = TiingoHistory(symbol)
    for index, row in enumerate(payload.body["rows"]):
        where = f"tiingo {symbol}[{index}]"
        if not isinstance(row, dict):
            out.rejected.append(f"{where}: 객체가 아니다")
            continue
        text = str(row.get("date") or "")
        try:
            day = date.fromisoformat(text[:10])
        except ValueError:
            out.rejected.append(f"{where}: date {text!r} 가 날짜가 아니다")
            continue
        if day not in calendar:
            out.rejected.append(f"{day}: XNYS 거래일이 아니다")
            continue
        if day in out.rows:
            out.rejected.append(f"{day}: 같은 날이 두 번 왔다")
            continue
        try:
            prices = {name: _decimal(row.get(name), f"{where} {name}") for name in _PRICE_FIELDS}
            volume = int(_decimal(row.get("volume"), f"{where} volume"))
            if min(prices.values()) <= 0:
                raise NormalizeError(f"{where}: 가격이 0 이하 {prices}")
            restored = {name: us_price(value) for name, value in prices.items()}
            refused = [f"{name}={prices[name]}" for name, value in restored.items() if value is None]
            if refused:
                raise NormalizeError(
                    f"{where}: 소수 {US_PRICE_DECIMALS}자리보다 잘고 $1 이상 4자리 가격의 "
                    f"{FLOAT32_ENCODING} 도 아니다 ({', '.join(refused)}) — 반올림하지 않는다"
                )
            changed = [name for name in _PRICE_FIELDS if restored[name] != prices[name]]
            prices = {name: value for name, value in restored.items() if value is not None}
            built = bars_row(
                instrument_id=symbol,
                market=MARKET,
                ts_ns=session_open_ns(MARKET, day.isoformat()),
                prices=prices,
                volume=volume,
                # Tiingo EOD 에는 거래대금이 없다 — 결손은 0 이 아니라 계약 미달(KIS·KRX 와 같은 규칙).
                turnover=None,
                pit_available_at_ns=payload.fetched_at_ns,
                quality=QUALITY_DEGRADED,
                source_id=PROVIDER_ID,
            )
        except (NormalizeError, ValueError) as exc:
            out.rejected.append(f"{day}: {exc}")
            continue
        out.rows[day] = built
        out.closes[day] = prices["close"]
        if changed:
            out.decoded.append(f"{day}: {','.join(changed)} {FLOAT32_ENCODING} → 소수 {US_PRICE_DECIMALS}자리")
        split = row.get("splitFactor")
        cash = row.get("divCash")
        if (split not in (None, 1, 1.0)) or (cash not in (None, 0, 0.0)):
            out.actions.append(f"{day}: splitFactor={split} divCash={cash}")
    return out


__all__ = [
    "BASE_URL",
    "MARKET",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "TiingoClient",
    "TiingoHistory",
    "normalize",
    "tiingo_ticker",
]
