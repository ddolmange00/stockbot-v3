"""KR 기준지수(KOSPI) 일봉 이력 — KRX Open API 지수 일별시세(`idx/kospi_dd_trd`)로 한 거래일씩 받는다.

KIS 업종 일자별지수(`kis_benchmark_daily.py`)는 매일 갱신의 원천이다. 이 provider 는 그보다 앞선 이력을
채우는 **백필 원천**이다(`jobs/ingest_benchmarks.py --from … --source krx_openapi`): S04 등급의 잔차
모멘텀(COUNTER_TREND_LEADER)이 기준지수와 날짜를 맞춘 완료 일봉 401 거래일을 읽는다
(`rust/stock-host/src/composition/derive_grade.rs` ``RESIDUAL_MIN_SESSIONS``).

원천(현행 러너가 검증한 엔드포인트 — `stockbot/markets/kr/sources/krx_openapi_client.py`
``_INDEX_ENDPOINTS``, 그 모듈을 import 하지는 않는다):

* ``GET https://data-dbg.krx.co.kr/svc/apis/idx/kospi_dd_trd?basDd=YYYYMMDD``, 헤더 ``AUTH_KEY``
  (호출·오류 판정은 일봉 provider 의 `kr/krx_daily.fetch_block` 을 같이 쓴다). 응답 ``OutBlock_1`` = 그날
  KOSPI 계열 지수 전부, 값은 문자열.
* 행 = ``IDX_NM``(지수명 — KOSPI 종합 = ``코스피``) · ``BAS_DD`` · ``OPNPRC_IDX``/``HGPRC_IDX``/``LWPRC_IDX``/
  ``CLSPRC_IDX``(시·고·저·종) · ``ACC_TRDVOL`` · ``ACC_TRDVAL``.

행 규칙(KIS 기준지수 행과 같은 뜻 — 한 시리즈를 이어 붙이므로):

* 요청한 거래일의 ``코스피`` 행이 없거나 두 번 오거나, 날짜가 요청과 다르거나, 가격이 비었거나(``""`` ·
  ``"-"``) 일부만 0 이거나 봉 기하가 틀리면 **오류** — 기준지수는 종목 하나라 결손을 값으로 둘 자리가 없다.
  빈 응답(``OutBlock_1`` 0행)도 오류다: 요청은 거래소 달력의 거래일에만 간다.
* `ts_ns` = 그 거래일 정규장 개장(`normalize.bars.session_open_ns`, 호출자가 파티션의 세션 표지로 맞출 수
  있다 — `jobs/ingest_benchmarks.py` "세션 표지"), `pit_available_at_ns` = 응답 수신 시각.
* `volume` = ``ACC_TRDVOL`` 원문 정수. 단위를 원천 문서가 말하지 않고 KIS 업종 거래량과 같다는 보장도 없다
  — 기준지수의 소비자(시장 방향 게이트 · 잔차 모멘텀)는 종가만 읽는다. `turnover` = 없음, `quality` =
  HEALTHY: KIS 행과 같은 규칙(지수 거래대금의 단위를 추측하지 않는다).

키는 헤더로만 전달하며 로그·예외 메시지·manifest 어디에도 값이 들어가지 않는다.
"""

from __future__ import annotations

import time
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import date
from typing import Any

import httpx

from ..normalize.bars import (
    QUALITY_HEALTHY,
    NormalizeError,
    bars_row,
    decimal_of,
    integer_of,
    session_open_ns,
)
from ..universe import Benchmark
from .base import ProviderError, RawPayload, as_text, require_rows, source_revision
from .kr.krx_daily import DEFAULT_TIMEOUT_S, ROWS_KEY, fetch_block

PROVIDER_ID = "krx_openapi"
PROVIDER_VERSION = "1.0.0"
#: 기준지수 `instrument_id` → (엔드포인트, ``IDX_NM``). 목록 밖 기준지수는 이 원천으로 받지 않는다.
KRX_INDEX: dict[str, tuple[str, str]] = {
    "KOSPI": ("idx/kospi_dd_trd", "코스피"),
    # SB-56. IDX_NM 미확인(추정 '코스닥') — 틀리면 provider 가 '한 행이 아님'으로 실패한다(값을 지어내지 않는다).
    "KOSDAQ": ("idx/kosdaq_dd_trd", "코스닥"),
}
#: 값이 아닌 표기.
BLANKS = frozenset({"", "-"})

_FIELDS = {
    "open": "OPNPRC_IDX",
    "high": "HGPRC_IDX",
    "low": "LWPRC_IDX",
    "close": "CLSPRC_IDX",
}


@dataclass
class KrxBenchmarkHistory:
    """정규화 결과(날짜 순)."""

    #: `bars` 14 열 행.
    rows: list[dict[str, Any]] = field(default_factory=list)
    #: 날짜(ISO) → 그 행을 준 응답의 계보 한 줄(`source_revision`).
    lineage: dict[str, str] = field(default_factory=dict)


class KrxBenchmarkDailyProvider:
    """KR 기준지수 하나의 일봉 이력(거래일마다 한 호출)."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        benchmark: Benchmark,
        *,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Any = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("KRX API 키가 비어 있다")
        if benchmark.market != "KR" or benchmark.instrument_id not in KRX_INDEX:
            raise ProviderError(
                f"{benchmark.market} {benchmark.instrument_id} 는 KRX 지수 일별시세로 받지 않는다 "
                f"(지원: {sorted(KRX_INDEX)})"
            )
        self._api_key = api_key
        self._client = client
        self._benchmark = benchmark
        self._timeout_s = timeout_s
        self._now_ns = now_ns
        self._endpoint, self._index_name = KRX_INDEX[benchmark.instrument_id]

    def fetch_sessions(self, sessions: Sequence[date]) -> list[RawPayload]:
        """거래일마다 한 번 — 날짜 순. HTTP·형식 실패는 :class:`ProviderError`(키는 메시지에 없다)."""
        return [
            fetch_block(
                self._client,
                self._api_key,
                self._endpoint,
                {"basDd": day.strftime("%Y%m%d")},
                timeout_s=self._timeout_s,
                now_ns=self._now_ns,
                label=f"{self._endpoint}:{day.strftime('%Y%m%d')}",
            )
            for day in sorted(sessions)
        ]

    def normalize(self, payloads: Sequence[RawPayload]) -> KrxBenchmarkHistory:
        """응답들 → 거래일마다 기준지수 봉 하나. 규칙 위반은 :class:`NormalizeError`."""
        history = KrxBenchmarkHistory()
        for payload in payloads:
            bas_dd = str(payload.params.get("basDd", ""))
            if len(bas_dd) != 8 or not bas_dd.isdigit():
                raise NormalizeError(f"{payload.endpoint}: 요청 basDd {bas_dd!r}")
            iso = f"{bas_dd[:4]}-{bas_dd[4:6]}-{bas_dd[6:]}"
            if iso in history.lineage:
                raise NormalizeError(f"{payload.endpoint}: {iso} 를 두 번 받았다")
            rows = require_rows(payload.body.get(ROWS_KEY), payload.endpoint)
            if not rows:
                raise NormalizeError(
                    f"{payload.endpoint}: {iso} 응답이 비었다 — 거래일 요청에 지수 행이 없다"
                )
            mine = [
                (index, row)
                for index, row in enumerate(rows)
                if as_text(row.get("IDX_NM")) == self._index_name
            ]
            if len(mine) != 1:
                raise NormalizeError(
                    f"{payload.endpoint}: {iso} 의 {self._index_name!r} 행이 {len(mine)}개다(1개여야 한다)"
                )
            index, source = mine[0]
            where = f"{payload.endpoint}[{index}] {iso}"
            if as_text(source.get("BAS_DD")) != bas_dd:
                raise NormalizeError(
                    f"{where}: BAS_DD={as_text(source.get('BAS_DD'))!r} 가 요청과 다르다"
                )
            history.rows.append(self._bar(source, where, iso, payload))
            history.lineage[iso] = source_revision(self.provider_id, iso, payload)
        history.rows.sort(key=lambda row: int(row["ts_ns"]))
        return history

    def _bar(
        self, source: dict[str, Any], where: str, iso: str, payload: RawPayload
    ) -> dict[str, Any]:
        texts = {name: as_text(source.get(field)) for name, field in _FIELDS.items()}
        blank = sorted(name for name, text in texts.items() if text in BLANKS)
        if blank:
            raise NormalizeError(f"{where}: 가격 {blank} 이 비었다")
        prices = {
            name: decimal_of(text, f"{where} {_FIELDS[name]}") for name, text in texts.items()
        }
        volume = integer_of(as_text(source.get("ACC_TRDVOL")) or "", f"{where} ACC_TRDVOL")
        if any(value <= 0 for value in prices.values()) or volume < 0:
            raise NormalizeError(f"{where}: 0 이하 가격·음수 거래량 {prices} volume={volume}")
        low, high = prices["low"], prices["high"]
        body = (prices["open"], prices["close"])
        if not (low <= min(body) and max(body) <= high):
            raise NormalizeError(f"{where}: 봉 기하가 틀렸다(low {low} · high {high})")
        return bars_row(
            instrument_id=self._benchmark.instrument_id,
            market="KR",
            ts_ns=session_open_ns("KR", iso),
            prices=prices,
            volume=volume,
            turnover=None,
            pit_available_at_ns=payload.fetched_at_ns,
            quality=QUALITY_HEALTHY,
            source_id=self.provider_id,
        )


__all__ = [
    "KRX_INDEX",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "KrxBenchmarkDailyProvider",
    "KrxBenchmarkHistory",
]
