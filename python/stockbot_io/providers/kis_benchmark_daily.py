"""시장 방향 기준지수(benchmark) 일봉 이력 — KIS 시세 전용 키로 페이지를 거슬러 받는다.

`STRATEGY.md` §7-2 의 시장 방향 게이트(`BENCHMARK.MA50_MA200`, `rust/stock-host/src/composition/derive_acc.rs`)
는 각 시장 기준지수의 완료 `D1` 봉 200개 이상을 lake `bars` 에서 읽는다. 기준지수는 스캔 유니버스가 아니라
맥락이라 종목 일봉 job 과 따로 받는다(`universe/benchmarks.v1.json`).

원천(KIS Open API 공식 저장소 `koreainvestment/open-trading-api`, main):

* KR = 국내업종 일자별지수 ``FHPUP02120000`` ``/uapi/domestic-stock/v1/quotations/inquire-index-daily-price``
  (``examples_llm/domestic_stock/inquire_index_daily_price/``), 파라미터 ``FID_PERIOD_DIV_CODE=D`` ·
  ``FID_COND_MRKT_DIV_CODE=U`` · ``FID_INPUT_ISCD``(KOSPI 종합 = ``0001``) · ``FID_INPUT_DATE_1``(끝 날짜).
  ``output2`` 행 = ``stck_bsop_date`` · ``bstp_nmix_oprc``/``hgpr``/``lwpr``/``prpr``(시·고·저·종) · ``acml_vol`` ·
  ``acml_tr_pbmn``. 이 패키지의 시장 맥락 provider(`kr/kis_market_context.py`)가 같은 TR·페이지 규칙(100행)을 쓴다.
* US = 해외주식 기간별시세 ``HHDFS76240000``(`us/kis_daily.py` 와 같은 TR, ``MODP=0`` 원가, ``BYMD`` = 끝 날짜).

행 규칙(`normalize.bars` 계약):

* `ts_ns` = 그 거래일 정규장 개장(KR 09:00 KST · US 09:30 ET), `pit_available_at_ns` = 그 행을 처음 받은
  응답의 수신 시각 — 이력을 오늘 받았으면 오늘 알게 된 것이다.
* 요청 끝 날짜보다 늦은 행은 쓰지 않는다(호출자가 마감된 거래일을 끝으로 준다 — 장중 부분 봉 금지).
* 네 가격과 거래량이 모두 0 인 행 = KIS 가 휴장일 칸을 채운 것(레거시 실측) — 봉이 아니고 체결 없음 표지도
  아니다(기준지수·대형 ETF 에 체결 없는 거래일은 없다). 건너뛴 날짜를 보고한다.
* 일부만 0 · 봉 기하 위반 · 빈 가격(거래소 코드가 틀리면 KIS 는 성공 + 빈 문자열을 준다) = 오류. 기준지수는
  종목 하나라 결손을 값으로 둘 자리가 없다 — 실행 전체가 실패한다.
* KR 지수: `turnover` = 없음(`acml_tr_pbmn` 의 단위를 원천 문서가 말하지 않는다 — 원으로 추측하지 않는다),
  `quality` = HEALTHY(지수의 계약에 거래대금이 없다). `volume` = `acml_vol` 원문 정수(단위 = KIS 업종 거래량,
  원천이 단위를 말하지 않는다 — 게이트는 종가만 읽는다).
* US: `tamt` 가 있으면 거래대금(행의 price_scale 로), 없으면 DEGRADED — `us/kis_daily.py` 와 같다. 정규장 마감 +
  15시간 전에 받은 행(애프터마켓 도중의 누적값)도 DEGRADED 다(`normalize.bars.daily_quality`, 잠정 봉).
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field
from datetime import date, timedelta
from decimal import Decimal
from typing import Any

from ..normalize.bars import (
    QUALITY_DEGRADED,
    QUALITY_HEALTHY,
    NormalizeError,
    bars_row,
    daily_quality,
    decimal_of,
    integer_of,
    session_open_ns,
)
from ..universe import Benchmark
from .base import (
    ProviderError,
    RawBatch,
    RawPayload,
    RawRequest,
    as_text,
    payload_sha256,
    source_revision,
)
from .kis import KisQuoteClient
from .us.kis_symbols import kis_symbol

PROVIDER_VERSION = "1.0.0"
#: 한 페이지 행 수(KIS 일별 TR 공통). 이보다 적게 오면 이력의 끝이다.
PAGE_ROWS = 100
#: 한 실행의 상한 — 게이트 창(200)에 넉넉한 여유.
MAX_HISTORY_SESSIONS = 1_000

KR_INDEX_DAILY = ("/uapi/domestic-stock/v1/quotations/inquire-index-daily-price", "FHPUP02120000")
US_DAILY = ("/uapi/overseas-price/v1/quotations/dailyprice", "HHDFS76240000")

_KR_FIELDS = {
    "date": "stck_bsop_date",
    "open": "bstp_nmix_oprc",
    "high": "bstp_nmix_hgpr",
    "low": "bstp_nmix_lwpr",
    "close": "bstp_nmix_prpr",
    "volume": "acml_vol",
}
_US_FIELDS = {
    "date": "xymd",
    "open": "open",
    "high": "high",
    "low": "low",
    "close": "clos",
    "volume": "tvol",
}


#: ``MODP`` 값 — 0 = 원가(봉으로 쓰는 유일한 값), 1 = KIS 수정주가(봉으로 쓰지 않는다 — 같은 응답 안의 비율을 증거로만,
#: `scripts/ops/rebuild_us_d1.py` ``confirm``).
MODP_VALUES = ("0", "1")


@dataclass
class BenchmarkHistory:
    """정규화 결과."""

    #: `bars` 14 열 행, 날짜 순.
    rows: list[dict[str, Any]] = field(default_factory=list)
    #: 날짜(ISO) → 그 행을 처음 준 응답의 계보 한 줄(`source_revision`).
    lineage: dict[str, str] = field(default_factory=dict)
    #: 휴장일 채움(전부 0)이라 건너뛴 날짜.
    skipped_zero_days: list[str] = field(default_factory=list)
    #: US 체결 없음(거래량 0, KIS 가 직전 종가 평봉으로 채운 칸) — ``keep_no_trade=True`` 일 때만, 그 칸 그대로의 행.
    #: 날짜(ISO) → 행. 봉이 아니다(`stock_lake::d1_session` 규칙 6 이 거래량 0 을 체결 없음으로 읽는다).
    no_trade_rows: dict[str, dict[str, Any]] = field(default_factory=dict)


def _iso(ymd: str) -> str:
    return f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:]}"


class KisBenchmarkDailyProvider:
    """기준지수 하나의 일봉 이력."""

    version = PROVIDER_VERSION

    def __init__(
        self,
        kis: KisQuoteClient,
        benchmark: Benchmark,
        *,
        now_ns: Any = time.time_ns,
    ) -> None:
        self._kis = kis
        self._benchmark = benchmark
        self._now_ns = now_ns
        self.provider_id = benchmark.source
        self._fields = _KR_FIELDS if benchmark.market == "KR" else _US_FIELDS

    # ── fetch ────────────────────────────────────────────────────────────
    def fetch_history(self, end_iso: str, sessions: int) -> RawBatch:
        """`end_iso` 부터 거슬러 `sessions` 거래일을 덮을 만큼 페이지를 받는다."""
        if not 1 <= sessions <= MAX_HISTORY_SESSIONS:
            raise ProviderError(f"history_sessions 는 1..{MAX_HISTORY_SESSIONS} 이다: {sessions}")
        end = date.fromisoformat(end_iso)
        cursor = end.strftime("%Y%m%d")
        payloads: list[RawPayload] = []
        got = 0
        # 페이지 상한 — 휴장일 채움 행이 섞여도 끝나도록 여유 두 장.
        for _ in range(sessions // PAGE_ROWS + 3):
            payload = self._page(cursor)
            payloads.append(payload)
            rows = payload.body.get("output2")
            if not isinstance(rows, list):
                break  # 정규화가 위치와 함께 거부한다
            days = [
                as_text(row.get(self._fields["date"]))
                for row in rows
                if isinstance(row, dict) and row
            ]
            days = [d for d in days if len(d) == 8 and d.isdigit()]
            got += len(days)
            if len(rows) < PAGE_ROWS or not days or got >= sessions:
                break
            cursor = (date.fromisoformat(_iso(min(days))) - timedelta(days=1)).strftime("%Y%m%d")
        return RawBatch(
            provider_id=self.provider_id,
            version=self.version,
            request=RawRequest(
                market=self._benchmark.market,
                date_iso=end_iso,
                symbols=(self._benchmark.instrument_id,),
            ),
            payloads=tuple(payloads),
        )

    def fetch_range(
        self, start_iso: str, end_iso: str, *, modp: str = "0", max_pages: int | None = None
    ) -> RawBatch:
        """US: `end_iso` 부터 거슬러 `start_iso` 에 닿을 때까지(또는 이력이 끝날 때까지) 페이지를 받는다.

        `fetch_history` 의 세션 상한(:data:`MAX_HISTORY_SESSIONS`)이 없는 이력 재구축용(`scripts/ops/rebuild_us_d1.py`) —
        멈춤 = 그 쪽의 가장 이른 날짜가 `start_iso` 이하 · 짧은 쪽(< :data:`PAGE_ROWS`) · 날짜 없는 쪽 · `max_pages`
        (생략 = 달력 일수로 어림한 거래일 / 100 + 5). `modp` = :data:`MODP_VALUES`."""
        if self._benchmark.market != "US":
            raise ProviderError("fetch_range 는 US 일봉(HHDFS76240000)만 받는다")
        if modp not in MODP_VALUES:
            raise ProviderError(f"MODP 는 {MODP_VALUES} 중 하나다: {modp!r}")
        start = date.fromisoformat(start_iso)
        end = date.fromisoformat(end_iso)
        if end < start:
            raise ProviderError(f"끝 {end_iso} 가 시작 {start_iso} 보다 앞이다")
        if max_pages is None:
            max_pages = ((end - start).days * 252 // 365) // PAGE_ROWS + 5
        cursor = end.strftime("%Y%m%d")
        floor = start.strftime("%Y%m%d")
        payloads: list[RawPayload] = []
        for _ in range(max(1, max_pages)):
            payload = self._page(cursor, modp=modp)
            payloads.append(payload)
            rows = payload.body.get("output2")
            if not isinstance(rows, list):
                break  # 정규화가 위치와 함께 거부한다
            days = [
                as_text(row.get(self._fields["date"]))
                for row in rows
                if isinstance(row, dict) and row
            ]
            days = [d for d in days if len(d) == 8 and d.isdigit()]
            if len(rows) < PAGE_ROWS or not days or min(days) <= floor:
                break
            cursor = (date.fromisoformat(_iso(min(days))) - timedelta(days=1)).strftime("%Y%m%d")
        return RawBatch(
            provider_id=self.provider_id,
            version=self.version,
            request=RawRequest(
                market=self._benchmark.market,
                date_iso=end_iso,
                symbols=(self._benchmark.instrument_id,),
            ),
            payloads=tuple(payloads),
        )

    def _page(self, cursor: str, *, modp: str = "0") -> RawPayload:
        benchmark = self._benchmark
        if benchmark.market == "KR":
            path, tr_id = KR_INDEX_DAILY
            params = {
                "FID_PERIOD_DIV_CODE": "D",
                "FID_COND_MRKT_DIV_CODE": "U",
                "FID_INPUT_ISCD": str(benchmark.kis_index_code),
                "FID_INPUT_DATE_1": cursor,
            }
            label = f"index-daily:{benchmark.kis_index_code}:{cursor}"
        else:
            path, tr_id = US_DAILY
            # KIS 의 표기로 보내고(BRK.B → BRK/B), 계보는 보낸 표기를 남긴다 — 행은 마스터 id 다.
            sent = kis_symbol(benchmark.instrument_id)
            params = {
                "AUTH": "",
                "EXCD": str(benchmark.kis_excd),
                "SYMB": sent,
                "GUBN": "0",
                "BYMD": cursor,
                "MODP": modp,
                "KEYB": "",
            }
            # 원가 쪽의 계보 표기는 그대로 — 수정주가 쪽만 표기가 다르다(같은 날 같은 종목의 두 응답을 가른다).
            label = f"dailyprice:{benchmark.kis_excd}:{sent}:{cursor}" + (
                "" if modp == "0" else f":MODP{modp}"
            )
        body = self._kis.get(path, tr_id, params)
        return RawPayload(
            endpoint=label,
            params=params,
            body=body,
            sha256=payload_sha256(body),
            fetched_at_ns=int(self._now_ns()),
        )

    # ── normalize ────────────────────────────────────────────────────────
    def normalize_history(
        self, raw: RawBatch, sessions: int, *, keep_no_trade: bool = False
    ) -> BenchmarkHistory:
        """응답들 → 끝 날짜 이하 최근 `sessions` 거래일의 봉. 같은 날짜가 두 페이지에 오면 값이 같아야 한다.

        `keep_no_trade` = US 체결 없음 칸(거래량 0 평봉)을 버리지 않고 :attr:`BenchmarkHistory.no_trade_rows` 에 그
        칸 그대로 싣는다(이력 재구축이 저장된 행 위에 KIS 의 "체결 없음" 을 행으로 말할 때). 봉 목록에는 넣지 않는다."""
        benchmark = self._benchmark
        end_ymd = raw.request.date_iso.replace("-", "")
        picked: dict[str, tuple[dict[str, Any], RawPayload]] = {}
        zero_days: set[str] = set()
        no_trade: dict[str, tuple[dict[str, Any], RawPayload]] = {}
        for payload in raw.payloads:
            where = payload.endpoint
            if benchmark.market == "US":
                head = payload.body.get("output1")
                rsym = as_text(head.get("rsym")) if isinstance(head, dict) else ""
                expected = f"{benchmark.kis_excd}{kis_symbol(benchmark.instrument_id)}"
                if rsym and not rsym.endswith(expected):
                    raise NormalizeError(f"{where}: 응답 종목 {rsym!r} 이 {expected} 가 아니다")
            rows = payload.body.get("output2")
            if not isinstance(rows, list):
                raise NormalizeError(f"{where}: output2 가 목록이 아니다")
            for index, row in enumerate(rows):
                if not isinstance(row, dict):
                    raise NormalizeError(f"{where}[{index}]: 행이 객체가 아니다")
                if not row:
                    continue  # 기간 끝의 빈 칸
                ymd = as_text(row.get(self._fields["date"]))
                if len(ymd) != 8 or not ymd.isdigit():
                    raise NormalizeError(f"{where}[{index}]: 날짜 {ymd!r}")
                if ymd > end_ymd:
                    continue  # 끝 날짜 뒤(장중일 수 있음)는 확정 봉이 아니다
                at = f"{where}[{index}] {ymd}"
                bar = self._bar(row, at, ymd, payload)
                keep = ("open", "high", "low", "close", "price_scale", "volume", "turnover")
                if bar is None:
                    zero_days.add(_iso(ymd))
                    flat = (
                        self._bar(row, at, ymd, payload, no_trade_row=True)
                        if keep_no_trade and benchmark.market == "US"
                        else None
                    )
                    if flat is not None:
                        held = no_trade.get(ymd)
                        if held is None:
                            no_trade[ymd] = (flat, payload)
                        elif any(held[0][k] != flat[k] for k in keep):
                            raise NormalizeError(f"{where}[{index}]: {ymd} 값이 페이지마다 다르다")
                    continue
                first = picked.get(ymd)
                if first is None:
                    picked[ymd] = (bar, payload)
                    continue
                if any(first[0][k] != bar[k] for k in keep):
                    raise NormalizeError(f"{where}[{index}]: {ymd} 값이 페이지마다 다르다")
        history = BenchmarkHistory(skipped_zero_days=sorted(zero_days))
        for ymd in sorted(picked)[-sessions:]:
            bar, payload = picked[ymd]
            history.rows.append(bar)
            history.lineage[_iso(ymd)] = source_revision(
                self.provider_id, raw.request.date_iso, payload
            )
        for ymd in sorted(no_trade):
            flat, payload = no_trade[ymd]
            if ymd in picked:
                raise NormalizeError(f"{ymd}: 같은 날이 체결 봉이자 체결 없음이다")
            history.no_trade_rows[_iso(ymd)] = flat
            history.lineage.setdefault(
                _iso(ymd), source_revision(self.provider_id, raw.request.date_iso, payload)
            )
        return history

    def _bar(
        self,
        source: dict[str, Any],
        where: str,
        ymd: str,
        payload: RawPayload,
        *,
        no_trade_row: bool = False,
    ) -> dict[str, Any] | None:
        """한 칸 → 행. `None` = 봉이 아니다(전부 0 인 휴장일 채움, US 거래량 0).

        `no_trade_row=True` = US 거래량 0 칸을 버리지 않고 그 칸 그대로의 행(가격 = KIS 가 채운 직전 종가)을 돌려준다 —
        전부 0 인 칸은 여전히 `None`. 봉 기하·음수 검사는 같다."""
        fields = self._fields
        prices = {
            name: decimal_of(as_text(source.get(fields[name])), f"{where} {fields[name]}")
            for name in ("open", "high", "low", "close")
        }
        volume = integer_of(as_text(source.get(fields["volume"])), f"{where} {fields['volume']}")
        zero = [name for name, value in prices.items() if value == 0]
        if zero:
            if len(zero) == len(prices) and volume == 0:
                return None
            raise NormalizeError(f"{where}: 가격 {sorted(zero)} 만 0 이다(volume={volume})")
        if self._benchmark.market == "US" and volume == 0 and not no_trade_row:
            # 체결 없는 세션: KIS 는 거래정지·상장폐지 직전·무거래 날을 직전 종가 평봉(O=H=L=C, 거래량 0)으로
            # 채운다(2026-10-07 lake 12,045행, QRVO 10-05 거래 정지일 포함) — 0 주 체결은 가격이 아니다. 봉 대신
            # 체결 없음(호출자가 `bar-status:D1:<date>:NO_TRADE:<id>` 표지, KR `krx_daily` 와 같은 규칙).
            return None
        if any(value < 0 for value in prices.values()) or volume < 0:
            raise NormalizeError(f"{where}: 음수 가격·거래량")
        low, high = prices["low"], prices["high"]
        body = (prices["open"], prices["close"])
        if not (low <= min(body) and max(body) <= high):
            raise NormalizeError(f"{where}: 봉 기하가 틀렸다(low {low} · high {high})")
        turnover: Decimal | None = None
        quality = QUALITY_HEALTHY
        if self._benchmark.market == "US":
            tamt = as_text(source.get("tamt"))
            if tamt:
                turnover = decimal_of(tamt, f"{where} tamt")
            else:
                quality = QUALITY_DEGRADED
        iso = _iso(ymd)
        # US: 확정 전(마감 + 15시간 전)에 받은 행은 잠정 봉 — HEALTHY 가 아니다(`daily_quality`, KR 은 그대로).
        quality = daily_quality(
            self.provider_id, self._benchmark.market, iso, payload.fetched_at_ns, quality
        )
        return bars_row(
            instrument_id=self._benchmark.instrument_id,
            market=self._benchmark.market,
            ts_ns=session_open_ns(self._benchmark.market, iso),
            prices=prices,
            volume=volume,
            turnover=turnover,
            pit_available_at_ns=payload.fetched_at_ns,
            quality=quality,
            source_id=self.provider_id,
        )


__all__ = [
    "KR_INDEX_DAILY",
    "MAX_HISTORY_SESSIONS",
    "MODP_VALUES",
    "PAGE_ROWS",
    "PROVIDER_VERSION",
    "US_DAILY",
    "BenchmarkHistory",
    "KisBenchmarkDailyProvider",
]
