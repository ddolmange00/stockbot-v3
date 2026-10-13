"""한국은행 ECOS 시장금리(일별, 통계표 `817Y002`) → 금리 feature(`MKT:KR`, `plan/DAT.md` DAT-22).

공포·탐욕 정크본드 수요(회사채 BBB- 빼기 AA- 3년 금리차)의 원자료. ECOS 는 과거 날짜를 다시 준다 — 한 요청 = 한 항목의
날짜 범위(``history_sessions`` 거래일을 덮는 달력 날짜 ~ 요청일 전날). 2026-09-25 실호출로 확인한 항목(`StatisticItemList`):

* ``010200000`` 국고채(3년) → ``kr_rate_ktb_3y``
* ``010210000`` 국고채(10년) → ``kr_rate_ktb_10y`` — 기업 리포트의 KR 무위험금리(plan/impl/COMPANY-REPORT.md §1). 코드는
  2026-10-14 ``StatisticItemList`` 실호출(scripts/probe_ecos_ktb10y.py, 817Y002 항목 27개 중 단 하나, 연%, 일별,
  2000-12-18~)로 확인 — 10-12 값 4.306
* ``010300000`` 회사채(3년, AA-) → ``kr_rate_corp_aa_3y``
* ``010320000`` 회사채(3년, BBB-) → ``kr_rate_corp_bbb_3y``

(2026-09-23 값 4.006 · 4.689 · 10.489 연% — KIS 금리 종합 `FHPST07020000` 이 같은 날짜로 준 4.014 · 4.702 · 10.504 와
다르다. 금리는 이 공식 일별 계열 하나로만 쓴다.)

응답 규칙(레거시 `stockbot/markets/kr/sources/ecos_macro.py` 실측과 같다): 조회 실패도 HTTP 200 +
``{"RESULT": {"CODE", "MESSAGE"}}`` — ``INFO-200``(해당 자료 없음)은 빈 결과로 사유만, 그 밖의 코드는 오류다. 행의
``STAT_CODE``·``ITEM_CODE1`` 이 요청과 다르면 오류(값 범위로는 금리끼리 구분되지 않는다). 0 이하 금리는 값으로 받지
않는다.

키는 ECOS 규약상 **URL 경로에** 들어간다 — 오류 문구·계보(endpoint 라벨)·로그 어디에도 URL 을 싣지 않고, httpx 요청
로그(INFO)를 이 모듈에서 끈다. ``ts_ns`` = 그 날짜 정규장 개장(일봉 라벨 규칙), ``available_at_ns`` = 응답 수신 시각.

판단 권한 0: 금리를 옮기기만 한다(금리차·점수화는 `stockbot_io.derive.kr_fear_greed`).
"""

from __future__ import annotations

import logging
import time
from datetime import date, timedelta
from typing import Any

import httpx

from ...normalize.bars import NormalizeError, session_open_ns
from ...normalize.features import NormalizedFeatures, feature_row, finite_of
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, as_text, payload_sha256

# URL 경로에 키가 들어가므로 httpx 의 요청 줄 로그를 끈다(레거시 ecos_macro 와 같은 조치).
logging.getLogger("httpx").setLevel(logging.WARNING)

PROVIDER_ID = "bok_ecos"
PROVIDER_VERSION = "1.0.0"
MARKET = "KR"
BASE_URL = "https://ecos.bok.or.kr/api/StatisticSearch"
STAT_CODE = "817Y002"
#: 항목 코드 → feature id.
ITEMS = {
    "010200000": "kr_rate_ktb_3y",
    "010210000": "kr_rate_ktb_10y",
    "010300000": "kr_rate_corp_aa_3y",
    "010320000": "kr_rate_corp_bbb_3y",
}
#: 자료 없음 — 오류가 아니라 빈 결과.
NO_DATA = "INFO-200"
DEFAULT_TIMEOUT_S = 30.0
#: 한 요청 최대 행(3년 ≈ 750행 실측 — 첫 채움 725거래일을 한 번에 받는다).
MAX_ROWS = 2000


class EcosRatesProvider:
    """`ProviderAdapter` 구현 — 요청 하나 = 요청일 전날까지 ``history_sessions`` 거래일을 덮는 날짜 범위."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        *,
        history_sessions: int,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Any = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("ECOS API 키가 비어 있다")
        if not 1 <= history_sessions <= MAX_ROWS // 2:
            raise ProviderError(
                f"history_sessions 는 1~{MAX_ROWS // 2} 이어야 한다: {history_sessions}"
            )
        self._api_key = api_key
        self._client = client
        self._history = history_sessions
        self._timeout_s = timeout_s
        self._now_ns = now_ns

    def span(self, request: RawRequest) -> tuple[str, str]:
        """(시작, 끝) YYYYMMDD — 끝 = 요청일 전날, 시작 = 거래일 수를 덮는 달력 날짜(주 5일 + 휴장 여유)."""
        end = date.fromisoformat(request.date_iso) - timedelta(days=1)
        start = end - timedelta(days=self._history * 7 // 5 + 14)
        return start.strftime("%Y%m%d"), end.strftime("%Y%m%d")

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != MARKET:
            raise ProviderError(f"{PROVIDER_ID} 금리는 {MARKET} 만 다룬다 (요청: {request.market})")
        start, end = self.span(request)
        payloads = []
        for item in ITEMS:
            path = f"{self._api_key}/json/kr/1/{MAX_ROWS}/{STAT_CODE}/D/{start}/{end}/{item}"
            where = f"{STAT_CODE}:{item}:{start}-{end}"
            try:
                response = self._client.get(f"{BASE_URL}/{path}", timeout=self._timeout_s)
            except httpx.HTTPError as exc:  # 메시지에 URL(=키)이 실릴 수 있어 종류만
                raise ProviderError(
                    f"ECOS {where}: HTTP 전송 실패 ({type(exc).__name__})"
                ) from None
            fetched_at_ns = int(self._now_ns())
            if response.status_code != 200:
                raise ProviderError(f"ECOS {where}: HTTP {response.status_code}")
            try:
                body = response.json()
            except ValueError:
                raise ProviderError(f"ECOS {where}: 비-JSON 응답 (HTTP 200)") from None
            if not isinstance(body, dict):
                raise ProviderError(f"ECOS {where}: 응답이 객체가 아니다 ({type(body).__name__})")
            result = body.get("RESULT")
            if isinstance(result, dict) and as_text(result.get("CODE")) != NO_DATA:
                code = as_text(result.get("CODE")) or "코드 없음"
                raise ProviderError(f"ECOS {where}: {code} {as_text(result.get('MESSAGE'))}")
            payloads.append(
                RawPayload(
                    endpoint=where,
                    params={"stat": STAT_CODE, "item": item, "start": start, "end": end},
                    body=body,
                    sha256=payload_sha256(body),
                    fetched_at_ns=fetched_at_ns,
                )
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        cutoff = raw.request.date_iso.replace("-", "")
        for payload in raw.payloads:
            item = payload.params["item"]
            feature_id = ITEMS[item]
            if "RESULT" in payload.body:
                report.skipped.append(f"{payload.endpoint}: 자료 없음({NO_DATA})")
                continue
            block = payload.body.get("StatisticSearch")
            rows = block.get("row") if isinstance(block, dict) else None
            if not isinstance(rows, list):
                raise NormalizeError(f"{payload.endpoint}: StatisticSearch.row 가 목록이 아니다")
            for index, row in enumerate(rows):
                where = f"{payload.endpoint}[{index}]"
                if (
                    as_text(row.get("STAT_CODE")) != STAT_CODE
                    or as_text(row.get("ITEM_CODE1")) != item
                ):
                    raise NormalizeError(
                        f"{where}: STAT_CODE={row.get('STAT_CODE')!r} ITEM_CODE1={row.get('ITEM_CODE1')!r}"
                        f" — 요청 {STAT_CODE}/{item} 가 아니다"
                    )
                ymd = as_text(row.get("TIME"))
                if len(ymd) != 8 or not ymd.isdigit() or ymd >= cutoff:
                    raise NormalizeError(f"{where}: TIME={ymd!r} — 요청 범위(요청일 전까지) 밖")
                rate = finite_of(row.get("DATA_VALUE"), f"{where} DATA_VALUE")
                if rate <= 0:
                    report.skipped.append(
                        f"{feature_id} {ymd}: 금리 {rate} — 0 이하는 값으로 받지 않음"
                    )
                    continue
                day_iso = f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:]}"
                report.rows.append(
                    feature_row(
                        MARKET,
                        feature_id,
                        session_open_ns(MARKET, day_iso),
                        payload.fetched_at_ns,
                        kind="STAT",
                        value=float(rate),
                    )
                )
        report.rows.sort(key=lambda row: (row["feature_id"], row["ts_ns"]))
        return report


__all__ = [
    "BASE_URL",
    "ITEMS",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "STAT_CODE",
    "EcosRatesProvider",
]
