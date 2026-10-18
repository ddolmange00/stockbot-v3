"""KRX Open API 일봉 provider (`sto/stk_bydd_trd` · `sto/ksq_bydd_trd`).

엔드포인트·필드 이름은 현행 러너의 `stockbot/markets/kr/sources/krx_openapi_client.py` 가
검증한 것과 같다(그 모듈을 import 하지는 않는다 — `ARCHITECTURE.md`:57 thin adapter):

* base = ``https://data-dbg.krx.co.kr/svc/apis/``, 인증 = 헤더 ``AUTH_KEY``
* 응답 = ``{"OutBlock_1": [ {...}, ... ]}``, 값은 전부 문자열. 오류 응답에는 ``OutBlock_1`` 이
  없고 ``respCode``/``respMsg`` 만 온다
* 종목 행 = ``ISU_CD``(6자리 단축코드) · ``BAS_DD`` · ``TDD_OPNPRC``/``TDD_HGPRC``/
  ``TDD_LWPRC``/``TDD_CLSPRC`` · ``ACC_TRDVOL`` · ``ACC_TRDVAL``

이 provider 가 원문에 대해 내리는 유일한 판정은 **체결 없는 종목**이다. KRX 는 그날 거래가
없던 종목의 가격을 ``0`` 으로 준다(현행 모듈 주석의 실측: KOSPI 32 · KOSDAQ 89행). ``0`` 은
가격이 아니라 부재이고, `bars` 의 가격 열은 non-nullable 이므로 그런 행은 **쓰지 않고**
`NormalizedBars.no_trade_symbols` 로 세어 manifest 에 남긴다. 정규장 체결이 없어 시가·고가·저가만
0 이고 종가 칸에 기준가가 실린 행(거래정지 · 시간외 거래만 있는 날)도 무거래다. 그 밖에 가격 일부만 0 이거나 거래량이
있는데 가격이 0 인 행은 손상된 원문이라 오류다.

키는 헤더로만 전달하며 로그·예외 메시지·manifest 어디에도 값이 들어가지 않는다.
"""

from __future__ import annotations

import time
from typing import Any

import httpx

from ...normalize.bars import (
    MALFORMED_REASON_PREFIX,
    QUALITY_DEGRADED,
    QUALITY_HEALTHY,
    NormalizedBars,
    NormalizeError,
    bars_row,
    decimal_of,
    integer_of,
    session_open_ns,
)
from ..base import (
    ProviderError,
    RawBatch,
    RawPayload,
    RawRequest,
    as_text,
    payload_sha256,
    require_rows,
)

PROVIDER_ID = "krx_openapi"
PROVIDER_VERSION = "1.0.0"
MARKET = "KR"
TIMEFRAME = "D1"

BASE_URL = "https://data-dbg.krx.co.kr/svc/apis/"
#: 보드별 일별매매 엔드포인트. 두 응답이 한 거래일의 KR universe 를 이룬다.
ENDPOINTS: tuple[str, ...] = ("sto/stk_bydd_trd", "sto/ksq_bydd_trd")
ROWS_KEY = "OutBlock_1"
DEFAULT_TIMEOUT_S = 30.0

_PRICE_FIELDS = {
    "open": "TDD_OPNPRC",
    "high": "TDD_HGPRC",
    "low": "TDD_LWPRC",
    "close": "TDD_CLSPRC",
}
_SYMBOL_FIELD = "ISU_CD"
_DATE_FIELD = "BAS_DD"
_VOLUME_FIELD = "ACC_TRDVOL"
_TURNOVER_FIELD = "ACC_TRDVAL"


class KrxAnswerRefused(ProviderError):
    """KRX 가 **답하고 거절한** 호출 — HTTP 4xx, 또는 HTTP 200 인데 ``OutBlock_1`` 없이 ``respCode``/``respMsg`` 만 온
    응답. 전송 실패·5xx(서버 쪽 장애)와 가른다: 키 만료·해지·권한 없음은 이쪽으로 오고(KRX 의 인증 오류 코드 값은 저장소에서
    확인한 적 없음 — 그래서 코드로 거르지 않고 "답한 거절" 전체), 부르는 쪽이 같은 날 다시 부르지 않을 근거가 된다(KRX Open API
    이용약관 제11조③: 이용 계약이 끝나면 받은 정보를 이용할 수 없다). 메시지는 :class:`ProviderError` 때와 같다."""

    def __init__(self, message: str, *, http_status: int, detail: str | None) -> None:
        super().__init__(message)
        #: 응답의 HTTP 상태.
        self.http_status = http_status
        #: ``respMsg`` 또는 ``respCode``(HTTP 200 거절), HTTP 4xx 는 None.
        self.detail = detail


def fetch_block(
    client: httpx.Client,
    api_key: str,
    endpoint: str,
    params: dict[str, str],
    *,
    timeout_s: float,
    now_ns: Any,
    label: str | None = None,
) -> RawPayload:
    """KRX Open API 한 번(이 모듈과 시장 맥락 `krx_market_context.py` 가 같이 쓴다) — 헤더 인증, 오류 응답 판정,
    ``OutBlock_1`` 형식 확인. HTTP·형식 실패는 :class:`ProviderError`, 그중 KRX 가 답하고 거절한 것(HTTP 4xx ·
    ``OutBlock_1`` 없는 오류 응답)은 그 하위 :class:`KrxAnswerRefused`. ``label`` = 원문 계보의 endpoint 이름(기본 =
    ``endpoint``).

    부르기 **전에** 이 키의 하루 호출 하나를 공유 원장에 예약한다(`krx_call_ledger`, 약관 제8조④ — 같은 키를 쓰는 모든 job 의
    합, G2-T4 2). 한도면 부르지 않고 :class:`krx_call_ledger.KrxDailyLimitReached`(:class:`ProviderError`)."""
    from . import krx_call_ledger

    krx_call_ledger.reserve(api_key, endpoint, now_ns=now_ns)
    try:
        response = client.get(
            BASE_URL + endpoint,
            params=params,
            headers={"AUTH_KEY": api_key},
            timeout=timeout_s,
        )
    except httpx.HTTPError as exc:  # 네트워크·타임아웃 — 키는 메시지에 없다
        raise ProviderError(f"{endpoint}: HTTP 전송 실패 ({type(exc).__name__})") from exc
    fetched_at_ns = int(now_ns())
    if 400 <= response.status_code < 500:
        raise KrxAnswerRefused(
            f"{endpoint}: HTTP {response.status_code}",
            http_status=response.status_code,
            detail=None,
        )
    if response.status_code != 200:
        raise ProviderError(f"{endpoint}: HTTP {response.status_code}")
    try:
        body = response.json()
    except ValueError as exc:
        raise ProviderError(f"{endpoint}: 비-JSON 응답 (HTTP 200)") from exc
    if not isinstance(body, dict):
        raise ProviderError(f"{endpoint}: 응답이 객체가 아니다 ({type(body).__name__})")
    if ROWS_KEY not in body:
        # 오류 응답은 respCode/respMsg 만 온다. 빈 목록으로 중화하지 않는다.
        detail = as_text(body.get("respMsg")) or as_text(body.get("respCode")) or "사유 없음"
        raise KrxAnswerRefused(
            f"{endpoint}: {ROWS_KEY} 부재 ({detail})",
            http_status=response.status_code,
            detail=detail,
        )
    require_rows(body[ROWS_KEY], endpoint)
    return RawPayload(
        endpoint=label or endpoint,
        params=params,
        body=body,
        sha256=payload_sha256(body),
        fetched_at_ns=fetched_at_ns,
    )


class KrxDailyProvider:
    """KRX Open API 일봉 어댑터 (`ProviderAdapter` 구현)."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        *,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Any = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("KRX API 키가 비어 있다")
        self._api_key = api_key
        self._client = client
        self._timeout_s = timeout_s
        self._now_ns = now_ns

    # ── fetch ────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        """두 보드의 일별매매를 가져온다. HTTP·형식 실패는 :class:`ProviderError`."""
        if request.market != MARKET:
            raise ProviderError(f"{PROVIDER_ID} 는 {MARKET} 만 다룬다 (요청: {request.market})")
        bas_dd = request.date_iso.replace("-", "")
        if len(bas_dd) != 8 or not bas_dd.isdigit():
            raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {request.date_iso}")

        payloads = [
            fetch_block(
                self._client,
                self._api_key,
                endpoint,
                {"basDd": bas_dd},
                timeout_s=self._timeout_s,
                now_ns=self._now_ns,
            )
            for endpoint in ENDPOINTS
        ]
        return RawBatch(
            provider_id=self.provider_id,
            version=self.version,
            request=request,
            payloads=tuple(payloads),
        )

    # ── normalize ────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        """`ProviderAdapter` 계약. 세부 집계가 필요하면 :meth:`normalize_report`."""
        return self.normalize_report(raw).rows

    def normalize_report(
        self, raw: RawBatch, *, malformed_as_missing: bool = False
    ) -> NormalizedBars:
        """원문 → `bars` 14 열 dict + 버려진 행 집계.

        ``malformed_as_missing`` (기본 끔 — ``ingest_bars`` 는 라이브·이력 모두 켠다, review E4-3 리드 46
        2026-10-13): 한 종목 행의 가격·거래량 칸이 손상됐으면(수치 아님 ·
        가격 일부만 0) 거래일 전체를 거부하는 대신 그 종목만 ``report.missing`` 에 사유와 함께 남긴다 — 행을 지어내지
        않고 결손(MISSING)으로 드러낸다. 응답 자체의 결함(단축코드 없음 · 다른 거래일 · 같은 종목 두 번)은 그대로 오류다.
        """
        date_iso = raw.request.date_iso
        wanted = set(raw.request.symbols) if raw.request.symbols is not None else None
        ts_ns = session_open_ns(MARKET, date_iso)
        bas_dd = date_iso.replace("-", "")
        report = NormalizedBars()
        seen: set[str] = set()

        for payload in raw.payloads:
            rows = require_rows(payload.body[ROWS_KEY], payload.endpoint)
            if not rows:
                report.empty_sources.append(payload.endpoint)
            for index, source in enumerate(rows):
                where = f"{payload.endpoint}[{index}]"
                symbol = as_text(source.get(_SYMBOL_FIELD))
                if not symbol:
                    raise NormalizeError(f"{where}: {_SYMBOL_FIELD} 가 비어 있다")
                if wanted is not None and symbol not in wanted:
                    continue
                row_date = as_text(source.get(_DATE_FIELD))
                if row_date != bas_dd:
                    raise NormalizeError(
                        f"{where} ({symbol}): {_DATE_FIELD}={row_date!r} 는 요청 거래일 {bas_dd} 가 아니다"
                    )
                if symbol in seen:
                    raise NormalizeError(f"{where}: {symbol} 이 같은 거래일에 두 번 왔다")
                seen.add(symbol)
                try:
                    self._symbol_row(report, source, symbol, where, ts_ns, payload.fetched_at_ns)
                except NormalizeError as exc:
                    if not malformed_as_missing:
                        raise
                    report.missing[symbol] = f"{MALFORMED_REASON_PREFIX}{exc}"

        report.no_trade_symbols.sort()
        report.rows.sort(key=_row_order)
        return report

    @staticmethod
    def _symbol_row(
        report: NormalizedBars,
        source: dict[str, Any],
        symbol: str,
        where: str,
        ts_ns: int,
        fetched_at_ns: int,
    ) -> None:
        """한 종목 행 → 봉 한 행 · 무거래 · 손상(`NormalizeError`). 판정은 report 에 쌓는다."""
        prices = {
            name: decimal_of(as_text(source.get(field)), f"{where} ({symbol}) {field}")
            for name, field in _PRICE_FIELDS.items()
        }
        volume = integer_of(
            as_text(source.get(_VOLUME_FIELD)), f"{where} ({symbol}) {_VOLUME_FIELD}"
        )
        zero_prices = [name for name, value in prices.items() if value == 0]
        if zero_prices:
            if len(zero_prices) == len(prices) and volume == 0:
                report.no_trade_symbols.append(symbol)
                return
            # 정규장 체결이 없는 날 KRX 는 시가·고가·저가를 0 으로 두고 종가 칸에 기준가(직전
            # 종가)를 싣는다 — 거래정지면 거래량도 0(2024-08-06 003560), 시간외 거래만 있던 날은
            # 그 거래량이 실린다(2025-03-21 145210, 1,015주). 어느 쪽이든 정규장 봉이 아니므로
            # 봉으로 쓰지 않고 무거래로 센다(시간외 거래량은 D1 정규장 봉의 몫이 아니다).
            if set(zero_prices) == {"open", "high", "low"}:
                report.no_trade_symbols.append(symbol)
                return
            raise NormalizeError(
                f"{where} ({symbol}): 가격 {sorted(zero_prices)} 만 0 이고 "
                f"volume={volume} 이다 — 부재와 체결을 함께 주장하는 원문"
            )

        turnover_text = as_text(source.get(_TURNOVER_FIELD))
        if turnover_text:
            turnover: int | None = integer_of(
                turnover_text, f"{where} ({symbol}) {_TURNOVER_FIELD}"
            )
            quality = QUALITY_HEALTHY
        else:
            # 거래대금 결손 = 계약 미달이지 0 이 아니다.
            turnover = None
            quality = QUALITY_DEGRADED

        # 행 계약(봉 기하·scale)은 커널이 판정한다 — 어기면 NormalizeError 로 올라온다.
        report.rows.append(
            bars_row(
                instrument_id=symbol,
                market=MARKET,
                ts_ns=ts_ns,
                prices=prices,
                volume=volume,
                turnover=turnover,
                pit_available_at_ns=fetched_at_ns,
                quality=quality,
                source_id=PROVIDER_ID,
            )
        )
        if quality == QUALITY_DEGRADED:
            report.degraded_rows += 1


def _row_order(row: dict[str, Any]) -> tuple[str, int]:
    """커밋 순서를 결정론으로 고정한다 — 파일 바이트가 같아야 재실행이 멱등하다."""
    return (str(row["instrument_id"]), int(row["ts_ns"]))


__all__ = [
    "BASE_URL",
    "ENDPOINTS",
    "MARKET",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "ROWS_KEY",
    "TIMEFRAME",
    "KrxAnswerRefused",
    "KrxDailyProvider",
    "fetch_block",
]
