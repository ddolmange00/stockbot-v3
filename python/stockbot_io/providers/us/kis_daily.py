"""KIS 해외주식 기간별시세 일봉 provider (`HHDFS76240000`, US D1).

원천 = KIS Open API 공식 저장소 `koreainvestment/open-trading-api`
``examples_llm/overseas_stock/dailyprice/dailyprice.py`` (+ ``chk_dailyprice.py`` 필드 표, main 커밋
d8c7f793 2025-09-17 확인): ``GET /uapi/overseas-price/v1/quotations/dailyprice``, TR ``HHDFS76240000``
(실전·모의 공통), 파라미터 ``AUTH``(빈 값) · ``EXCD``(NAS 나스닥 · NYS 뉴욕 · AMS 아멕스) · ``SYMB`` ·
``GUBN``(0 = 일) · ``BYMD``(조회 기준일 YYYYMMDD, 그날 이전 약 100행) · ``MODP``(0 미반영 · 1 수정주가).
응답 = ``output1`` {``rsym`` 실시간조회종목코드 · ``zdiv`` 소수점자리수 · ``nrec``} + ``output2`` 행 목록
{``xymd`` 일자 · ``open`` · ``high`` · ``low`` · ``clos`` · ``tvol`` 거래량 · ``tamt`` 거래대금 · …}.
레거시 `stockbot/markets/us/sources/kis_us_quote_feed.py` 가 같은 TR 을 실측해 쓰고 있다(import 하지 않는다).

이 provider 가 정한 것:

* **가격 = 원가(`MODP=0`)**. KR 일봉 provider(KRX `stk_bydd_trd`)가 거래소 원가이므로 같은 뜻으로
  맞춘다. `bars.v1` 에는 수정가/원가를 가르는 열이 없어 두 뜻이 한 파티션에 섞이면 reader 가 구분할 수
  없다 — 조정 계수는 기업행위 계층(IMP-50 §14)의 일이다.
* **거래일 = 뉴욕 날짜**. `xymd` 는 거래소 현지 일자이고, 행의 `ts_ns` 는 그날 09:30 America/New_York
  (`normalize.bars.session_open_ns`). 요청 날짜 행만 쓴다 — 응답의 나머지 약 99행은 쓰지 않는다.
* **종목 = 유니버스 파일이 준 거래소**. 거래소를 NAS→NYS→AMS 로 더듬지 않는다(추측 거래소는 다른
  종목을 부를 수 있다). 유니버스에 없는 심볼은 요청 단계에서 거부한다.
* **종목별 결손은 값이다**. 한 종목의 호출 실패·그날 행 없음·손상 행은 전체를 죽이지 않고
  `NormalizedBars.missing` 에 사유와 함께 남는다(job 이 `MISSING` 표지와 manifest 로 옮긴다). 네
  가격과 거래량이 모두 0 인 행, 그리고 가격이 있어도 거래량(``tvol``)이 0 인 행(KIS 의 직전 종가 평봉)은 체결 없음(`no_trade_symbols`)이다 — 달력이 거래일이라고 한 날에만
  묻기 때문이다. 처음 연속 :data:`ABORT_AFTER_FAILURES` 번이 모두 실패하면(자격·네트워크) 나머지를
  부르지 않고 :class:`ProviderError` 다.
* **확정 전 = 잠정 봉**. 정규장 마감 + 15시간(다음 날 07:00 ET) 전에 받은 행은 애프터마켓까지 센 누적값이라
  `DEGRADED` 로 쓴다(`normalize.bars.daily_quality`) — 러너는 그 행을 그 세션의 봉으로 읽지 않고, 20:20 KST 확정
  실행(07:20 ET)의 `HEALTHY` 행(값이 같아도 revision + 1)부터 읽는다(2026-10-27 리드).
* **자격 = 시세 전용 키**(`KisQuoteClient`, `KIS_QUOTE_*`) — GET · ``/quotations/`` 경로 · ``HH`` TR
  만 통과한다. 호출 간격·초당 한도 재시도·토큰 캐시는 그 클라이언트가 한다.
"""

from __future__ import annotations

import time
from collections.abc import Mapping
from dataclasses import dataclass
from decimal import Decimal
from typing import Any

from ...normalize.bars import (
    QUALITY_DEGRADED,
    QUALITY_HEALTHY,
    NormalizedBars,
    NormalizeError,
    bars_row,
    daily_quality,
    decimal_of,
    integer_of,
    session_open_ns,
)
from ...universe import US_KIS_EXCD
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, as_text, payload_sha256
from ..kis import KisQuoteClient
from .kis_symbols import kis_symbol, master_symbol

PROVIDER_ID = "kis_overseas_dailyprice"
PROVIDER_VERSION = "1.0.0"
MARKET = "US"
TIMEFRAME = "D1"

PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
TR_ID = "HHDFS76240000"
#: 원가. `MODP=1` 은 수정주가(레거시 차트 시리즈의 뜻)다 — 모듈 설명 참조.
MODP_RAW = "0"
GUBN_DAILY = "0"
#: 처음 이만큼 연속으로 모두 실패하면 자격·네트워크 문제로 보고 멈춘다(호출 한도를 태우지 않는다).
ABORT_AFTER_FAILURES = 5

_PRICE_FIELDS = {"open": "open", "high": "high", "low": "low", "close": "clos"}


@dataclass(frozen=True)
class KisUsRawBatch(RawBatch):
    """종목별 응답 + 응답을 받지 못한 종목과 사유(심볼 순)."""

    failures: tuple[tuple[str, str], ...] = ()


def _endpoint(excd: str, symbol: str) -> str:
    """계보의 endpoint 칸 — 종목마다 하나라 거래소·심볼을 담는다."""
    return f"dailyprice:{excd}:{symbol}"


class KisUsDailyProvider:
    """KIS 해외 일봉 어댑터 (`ProviderAdapter` 구현)."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        kis: KisQuoteClient,
        venues: Mapping[str, str],
        *,
        now_ns: Any = time.time_ns,
    ) -> None:
        bad = sorted(symbol for symbol, excd in venues.items() if excd not in US_KIS_EXCD)
        if bad:
            raise ProviderError(f"KIS 거래소 코드가 NAS·NYS·AMS 가 아닌 종목: {', '.join(bad)}")
        if not venues:
            raise ProviderError("US 유니버스가 비어 있다")
        self._kis = kis
        self._venues = dict(venues)
        self._now_ns = now_ns

    # ── fetch ────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> KisUsRawBatch:
        """종목마다 한 번. 실패한 종목은 사유와 함께 `failures` 로 넘긴다."""
        if request.market != MARKET:
            raise ProviderError(f"{PROVIDER_ID} 는 {MARKET} 만 다룬다 (요청: {request.market})")
        bymd = request.date_iso.replace("-", "")
        if len(bymd) != 8 or not bymd.isdigit():
            raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {request.date_iso}")
        symbols = sorted(self._venues) if request.symbols is None else sorted(set(request.symbols))
        unknown = [symbol for symbol in symbols if symbol not in self._venues]
        if unknown:
            raise ProviderError(
                f"유니버스에 거래소가 없는 심볼: {', '.join(unknown)} — 거래소를 추측하지 않는다"
            )

        payloads: list[RawPayload] = []
        failures: list[tuple[str, str]] = []
        for symbol in symbols:
            excd = self._venues[symbol]
            # KIS 의 표기로 보낸다(BRK.B → BRK/B, `kis_symbols`); 행은 받을 때 마스터 id 로 되돌린다.
            sent = kis_symbol(symbol)
            params = {
                "AUTH": "",
                "EXCD": excd,
                "SYMB": sent,
                "GUBN": GUBN_DAILY,
                "BYMD": bymd,
                "MODP": MODP_RAW,
                "KEYB": "",
            }
            try:
                body = self._kis.get(PATH, TR_ID, params)
            except ProviderError as exc:
                failures.append((symbol, str(exc)))
                if not payloads and len(failures) >= ABORT_AFTER_FAILURES:
                    raise ProviderError(
                        f"처음 {len(failures)}개 종목이 모두 실패했다(마지막: {exc}) — 자격·네트워크"
                        " 문제로 보고 나머지를 부르지 않는다"
                    ) from exc
                continue
            payloads.append(
                RawPayload(
                    endpoint=_endpoint(excd, sent),
                    params=params,
                    body=body,
                    sha256=payload_sha256(body),
                    fetched_at_ns=int(self._now_ns()),
                )
            )
        return KisUsRawBatch(
            provider_id=self.provider_id,
            version=self.version,
            request=request,
            payloads=tuple(payloads),
            failures=tuple(failures),
        )

    # ── normalize ────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        """`ProviderAdapter` 계약. 세부 집계가 필요하면 :meth:`normalize_report`."""
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedBars:
        """원문 → `bars` 14 열 dict + 체결 없음·결손 종목."""
        date_iso = raw.request.date_iso
        xymd = date_iso.replace("-", "")
        ts_ns = session_open_ns(MARKET, date_iso)
        report = NormalizedBars()
        for symbol, reason in getattr(raw, "failures", ()):
            report.missing[symbol] = f"호출 실패: {reason}"
        for payload in raw.payloads:
            symbol = master_symbol(str(payload.params["SYMB"]))
            excd = str(payload.params["EXCD"])
            try:
                row = self._row(payload, symbol, excd, xymd, ts_ns)
            except NormalizeError as exc:
                report.missing[symbol] = str(exc)
                continue
            if row is None:
                report.no_trade_symbols.append(symbol)
                continue
            if row["quality"] == QUALITY_DEGRADED:
                report.degraded_rows += 1
            report.rows.append(row)
        report.no_trade_symbols.sort()
        report.missing = dict(sorted(report.missing.items()))
        report.rows.sort(key=lambda row: (str(row["instrument_id"]), int(row["ts_ns"])))
        return report

    def _row(
        self, payload: RawPayload, symbol: str, excd: str, xymd: str, ts_ns: int
    ) -> dict[str, Any] | None:
        """한 종목 응답 → 그날 행. `None` = 체결 없음. 결손은 :class:`NormalizeError`(사유)."""
        body = payload.body
        head = body.get("output1")
        if isinstance(head, dict):
            rsym = as_text(head.get("rsym"))
            # 실시간조회종목코드 = `D` + 거래소 + 심볼(예: DNASAAPL). 다른 종목의 응답을 받지 않는다.
            if rsym and not rsym.endswith(f"{excd}{kis_symbol(symbol)}"):
                raise NormalizeError(
                    f"응답 종목 {rsym!r} 이 요청 {excd}:{kis_symbol(symbol)} 가 아니다"
                )
        rows = body.get("output2")
        if not isinstance(rows, list):
            raise NormalizeError(f"output2 가 목록이 아니다 ({type(rows).__name__})")
        same_day = [
            item for item in rows if isinstance(item, dict) and as_text(item.get("xymd")) == xymd
        ]
        if not same_day:
            newest = max(
                (as_text(item.get("xymd")) for item in rows if isinstance(item, dict)), default=""
            )
            raise NormalizeError(f"{xymd} 행이 없다(가장 최근 행 = {newest or '없음'})")
        if len(same_day) > 1:
            raise NormalizeError(f"{xymd} 행이 {len(same_day)}번 왔다")
        source = same_day[0]
        where = f"{excd}:{symbol} {xymd}"
        prices = {
            name: decimal_of(as_text(source.get(field)), f"{where} {field}")
            for name, field in _PRICE_FIELDS.items()
        }
        volume = integer_of(as_text(source.get("tvol")), f"{where} tvol")
        zero = [name for name, value in prices.items() if value == 0]
        if zero:
            if len(zero) == len(prices) and volume == 0:
                return None
            raise NormalizeError(f"{where}: 가격 {sorted(zero)} 만 0 이고 tvol={volume} 이다")
        if volume == 0:
            # 체결 없는 세션 — KIS 가 직전 종가 평봉(O=H=L=C, tvol 0)으로 채운 날(거래정지·상장폐지 직전·무거래).
            # 0 주 체결은 가격이 아니다: 봉 대신 체결 없음(KR `krx_daily` 와 같은 규칙, 2026-10-07 리드 결정).
            return None
        if any(value < 0 for value in prices.values()) or volume < 0:
            raise NormalizeError(f"{where}: 음수 가격·거래량")
        low, high = prices["low"], prices["high"]
        if not (
            low <= min(prices["open"], prices["close"])
            and max(prices["open"], prices["close"]) <= high
        ):
            raise NormalizeError(f"{where}: 봉 기하가 틀렸다(low {low} · high {high})")
        tamt = as_text(source.get("tamt"))
        turnover: Decimal | None
        if tamt:
            turnover = decimal_of(tamt, f"{where} tamt")
            if turnover < 0:
                raise NormalizeError(f"{where}: 음수 거래대금")
            quality = QUALITY_HEALTHY
        else:
            # 거래대금 결손 = 계약 미달이지 0 이 아니다.
            turnover = None
            quality = QUALITY_DEGRADED
        # 확정 전(마감 + 15시간 전)에 받은 행은 애프터마켓까지 센 잠정 봉 — HEALTHY 가 아니다(`daily_quality`).
        date_iso = f"{xymd[:4]}-{xymd[4:6]}-{xymd[6:]}"
        return bars_row(
            instrument_id=symbol,
            market=MARKET,
            ts_ns=ts_ns,
            prices=prices,
            volume=volume,
            turnover=turnover,
            pit_available_at_ns=payload.fetched_at_ns,
            quality=daily_quality(PROVIDER_ID, MARKET, date_iso, payload.fetched_at_ns, quality),
            source_id=PROVIDER_ID,
        )


__all__ = [
    "ABORT_AFTER_FAILURES",
    "MARKET",
    "MODP_RAW",
    "PATH",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "TIMEFRAME",
    "TR_ID",
    "KisUsDailyProvider",
    "KisUsRawBatch",
]
