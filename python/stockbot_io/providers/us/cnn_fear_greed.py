"""CNN Fear & Greed provider — 미장 시장 범위 feature(`MKT:US`)(`plan/DAT.md` DAT-22).

원천: CNN 공개 화면이 부르는 JSON ``GET https://production.dataviz.cnn.io/index/fearandgreed/graphdata``.
기본 HTTP 클라이언트 UA 는 거부되고 브라우저 요청 헤더면 200 이 온다(2026-09-24 실호출: 178,373 B,
score 34.69 "fear", timestamp 2026-09-23T23:02:03Z). 방식은 대표님 지시(2026-09-24 "미장 탐욕지수는 CNN에서
브라우저 위장해서 앤드포인트에서 가져오면 될듯하다")이고 CNN 약관 원문은 확인하지 않았다 — 부담을
줄이려고 호스트 한 곳 · 응답 크기 상한만 부르고, 호출 주기는 스케줄러가 정한다.

행(값 = CNN 이 밝힌 점수 0~100, 해석·구간 판정 없음):

* ``us_mkt_fear_greed_cnn`` — 지수. 현재값(``fear_and_greed``, ts = CNN ``timestamp``) + 1년 일별
  (``fear_and_greed_historical.data`` 의 ``x`` ms · ``y``).
* ``us_mkt_fear_greed_cnn_<구성>`` — 구성 7지표의 현재 점수(ts = 구성 ``timestamp`` ms). 구성의
  ``data`` 는 점수가 아니라 지표마다 단위가 다른 원값이라 싣지 않는다.

CNN 이 구성 하나를 빼고 보내면(구획 없음 · ``score`` 없음/null · ``score`` 0 에 원값 ``data`` 가 비어 있음 —
2026-09-27 데스크에서 주가 강도·시장 폭이 0 · HEALTHY 로 보인 결함) 그 구성은 **값 없는 행**(value null ·
quality MISSING, ts = 구성 ``timestamp``, 없으면 지수 ``timestamp``)과 사유 한 줄로 남긴다 — 0 을 점수로 쓰지 않고,
구성 하나 때문에 지수·다른 구성까지 버리지 않는다.

``available_at_ns`` = 응답 수신 시각. CNN 시각이 수신 시각보다 늦으면(시계 차이) 그 행을 만들지 않고
사유를 남긴다 — 시각을 고쳐 쓰지 않는다.
"""

from __future__ import annotations

import math
import time
from collections.abc import Callable, Mapping
from datetime import datetime
from typing import Any

import httpx

from ...normalize.bars import NormalizeError
from ...normalize.features import NormalizedFeatures, feature_row
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256

PROVIDER_ID = "cnn_fear_greed"
PROVIDER_VERSION = "1.1.0"
MARKET = "US"
URL = "https://production.dataviz.cnn.io/index/fearandgreed/graphdata"
MAX_RESPONSE_BYTES = 1_000_000
DEFAULT_TIMEOUT_S = 20.0
#: CNN 공개 화면과 같은 브라우저 요청 헤더(대표님 지시 — 모듈 머리).
BROWSER_HEADERS: Mapping[str, str] = {
    "User-Agent": (
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
        "Chrome/140.0.0.0 Safari/537.36"
    ),
    "Accept": "application/json, text/plain, */*",
    "Referer": "https://www.cnn.com/",
    "Origin": "https://www.cnn.com",
}
INDEX_ID = "us_mkt_fear_greed_cnn"
#: 응답 키(CNN 원문) → feature id 꼬리. sp125·vix_50 은 같은 축의 다른 창이라 싣지 않는다.
COMPONENTS: Mapping[str, str] = {
    "market_momentum_sp500": "momentum",
    "stock_price_strength": "strength",
    "stock_price_breadth": "breadth",
    "put_call_options": "put_call",
    "market_volatility_vix": "volatility",
    "junk_bond_demand": "junk_bond",
    "safe_haven_demand": "safe_haven",
}
_NS_PER_MS = 1_000_000


class CnnFearGreedProvider:
    """`ProviderAdapter` 구현."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: httpx.Client,
        *,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        self._client = client
        self._timeout_s = timeout_s
        self._now_ns = now_ns

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != MARKET:
            raise ProviderError(f"{PROVIDER_ID} 는 {MARKET} 만 다룬다 (요청: {request.market})")
        try:
            response = self._client.get(URL, headers=dict(BROWSER_HEADERS), timeout=self._timeout_s)
        except httpx.HTTPError as exc:
            raise ProviderError(f"CNN 전송 실패 ({type(exc).__name__})") from exc
        fetched_at_ns = int(self._now_ns())
        if response.status_code != 200:
            raise ProviderError(f"CNN HTTP {response.status_code}")
        if len(response.content) > MAX_RESPONSE_BYTES:
            raise ProviderError(
                f"CNN 응답이 상한({MAX_RESPONSE_BYTES} B)을 넘는다: {len(response.content)} B"
            )
        try:
            body = response.json()
        except ValueError as exc:
            raise ProviderError("CNN 비-JSON 응답 (HTTP 200)") from exc
        if not isinstance(body, dict):
            raise ProviderError(f"CNN 응답이 객체가 아니다 ({type(body).__name__})")
        payload = RawPayload(
            endpoint="graphdata",
            params={},
            body=body,
            sha256=payload_sha256(body),
            fetched_at_ns=fetched_at_ns,
        )
        return RawBatch(self.provider_id, self.version, request, (payload,))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        for payload in raw.payloads:
            _normalize(payload, report)
        report.rows.sort(key=lambda row: (row["feature_id"], row["ts_ns"]))
        return report


def _score(value: Any, what: str) -> float:
    if isinstance(value, bool) or not isinstance(value, int | float):
        raise NormalizeError(f"{what}: 점수가 수가 아니다 ({type(value).__name__})")
    number = float(value)
    if not math.isfinite(number) or not 0.0 <= number <= 100.0:
        raise NormalizeError(f"{what}: 점수가 0~100 밖이다 ({number})")
    return number


def _ms_ns(value: Any, what: str) -> int:
    if (
        isinstance(value, bool)
        or not isinstance(value, int | float)
        or not math.isfinite(float(value))
    ):
        raise NormalizeError(f"{what}: epoch ms 가 아니다 ({value!r})")
    return int(float(value)) * _NS_PER_MS


def _iso_ns(value: Any, what: str) -> int:
    text = str(value or "").strip()
    try:
        moment = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise NormalizeError(f"{what}: ISO 시각이 아니다 ({text!r})") from exc
    if moment.tzinfo is None:
        raise NormalizeError(f"{what}: 시간대가 없다 ({text!r})")
    return int(moment.timestamp()) * 1_000_000_000 + moment.microsecond * 1_000


def _section(body: Mapping[str, Any], key: str) -> Mapping[str, Any]:
    section = body.get(key)
    if not isinstance(section, Mapping):
        raise NormalizeError(f"graphdata: {key} 없음")
    return section


def _append(
    report: NormalizedFeatures, feature_id: str, ts_ns: int, received: int, value: float
) -> None:
    if ts_ns > received:
        report.skipped.append(
            f"{feature_id}: CNN 시각 {ts_ns} 가 수신 시각 {received} 보다 늦다(시계 차이) — 행을 만들지 않음"
        )
        return
    report.rows.append(feature_row(MARKET, feature_id, ts_ns, received, kind="STAT", value=value))


def _component_missing(section: Any) -> str | None:
    """CNN 이 구성을 뺀 모양이면 그 사유, 점수가 있으면 None."""
    if not isinstance(section, Mapping):
        return "구획 없음"
    score = section.get("score")
    if score is None:
        return "score 없음"
    series = section.get("data")
    if (
        isinstance(score, int | float)
        and not isinstance(score, bool)
        and float(score) == 0.0
        and not (isinstance(series, list) and series)
    ):
        return "score 0 · 원값 data 비어 있음(CNN 이 뺀 구성)"
    return None


def _append_missing(
    report: NormalizedFeatures, feature_id: str, ts_ns: int, received: int, why: str
) -> None:
    if ts_ns > received:
        report.skipped.append(
            f"{feature_id}: CNN 시각 {ts_ns} 가 수신 시각 {received} 보다 늦다(시계 차이) — 행을 만들지 않음"
        )
        return
    report.skipped.append(f"{feature_id}: CNN 구성 값 없음 — {why} → 값 없는 행(MISSING)")
    report.rows.append(feature_row(MARKET, feature_id, ts_ns, received, kind="STAT", value=None))


def _normalize(payload: RawPayload, report: NormalizedFeatures) -> None:
    body, received = payload.body, payload.fetched_at_ns
    head = _section(body, "fear_and_greed")
    now_ts = _iso_ns(head.get("timestamp"), "fear_and_greed.timestamp")
    _append(report, INDEX_ID, now_ts, received, _score(head.get("score"), "fear_and_greed.score"))

    history = _section(body, "fear_and_greed_historical").get("data")
    if not isinstance(history, list):
        raise NormalizeError("fear_and_greed_historical.data 가 목록이 아니다")
    seen = {now_ts}
    for index, point in enumerate(history):
        where = f"fear_and_greed_historical.data[{index}]"
        if not isinstance(point, Mapping):
            raise NormalizeError(f"{where}: 객체가 아니다")
        ts_ns = _ms_ns(point.get("x"), f"{where}.x")
        if ts_ns in seen:
            continue  # 마지막 점 = 현재값(같은 시각·같은 값) — 한 번만
        seen.add(ts_ns)
        _append(report, INDEX_ID, ts_ns, received, _score(point.get("y"), f"{where}.y"))

    for key, tail in COMPONENTS.items():
        section = body.get(key)
        why = _component_missing(section)
        if why is not None:
            stamp = section.get("timestamp") if isinstance(section, Mapping) else None
            try:
                ts_ns = _ms_ns(stamp, f"{key}.timestamp")
            except NormalizeError:
                ts_ns = now_ts
            _append_missing(report, f"{INDEX_ID}_{tail}", ts_ns, received, f"{key} {why}")
            continue
        ts_ns = _ms_ns(section.get("timestamp"), f"{key}.timestamp")
        _append(
            report,
            f"{INDEX_ID}_{tail}",
            ts_ns,
            received,
            _score(section.get("score"), f"{key}.score"),
        )


__all__ = [
    "COMPONENTS",
    "INDEX_ID",
    "MARKET",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "URL",
    "CnnFearGreedProvider",
]
