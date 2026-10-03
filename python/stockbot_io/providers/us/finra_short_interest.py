"""FINRA 공매도 잔고(Consolidated Short Interest, 월 2회) → 종목 ``features`` ``us_shint__*`` (DAT-24 US ④, 관측 전용 · 가중 0).

Reg SHO 일별 공매도 거래량은 market-trackers 덤프(``us_shvol``)가 이미 1차 출처 그대로 주므로 여기서 다시 받지 않는다(같은 값을
두 원천이 쓰지 않는다). 이 모듈은 **잔고**(결제일 기준 미상환 공매도 주식 수) — 거래량과 다른 양이다.

원천: FINRA Query API ``https://api.finra.org/data/group/otcMarket/name/consolidatedShortInterest`` (POST, JSON). 칸 = FINRA
메타데이터 API(2026-10-03 실독): ``settlementDate`` · ``symbolCode`` · ``issueName`` · ``marketClassCode`` ·
``currentShortPositionQuantity`` · ``previousShortPositionQuantity`` · ``averageDailyVolumeQuantity``("Default value is 0") ·
``daysToCoverQuantity``("Default value is 0") · ``changePercent`` · ``changePreviousNumber`` · ``stockSplitFlag``('S') ·
``revisionFlag``('R' = 직전 회차 잔고 정정). 공개 데이터셋 — 자격 없이 부르고, ``--client-id-env``/``--client-secret-env`` 가
지목한 FINRA API 자격이 있으면 OAuth 토큰을 붙인다(값은 어디에도 남기지 않는다). 한 회차 ≈ 2만 행 → 5,000행씩.

* ``ts_ns`` = 결제일 16:00 ET 라벨(그날 장 마감 포지션). 가용 시각 = **수신 순간** — FINRA 가 행마다 게시 시각을 주지 않는다
  (회차 게시는 결제일 뒤 약 7영업일, 일정은 원천 시각이 아니다). 그래서 첫 수신이 그 회차의 가용 시각이 된다.
* QTY = 잔고·직전 잔고·평균 거래량·변화 주식 수(정수), STAT = 커버 일수·변화율, 표지 = ``stock_split``·``prior_revised``
  (1/0 — 원천 문자 'S'·'R' 의 있음/없음). 평균 거래량·커버 일수의 0 은 원천 기본값과 실제 0 을 구분할 수 없어 ``DEGRADED``.
* 판정 = 결제일 기준이 아니라 수집 시작 순간(원천 심볼 = 그 회차의 심볼이지만 최근 회차만 받는 기본 창에서 같다).
"""

from __future__ import annotations

import base64
import json
from collections.abc import Callable, Mapping
from datetime import UTC, date, datetime, timedelta
from typing import Any

from ...normalize.features import instrument_feature_row
from ...normalize.relations import exact_decimal
from ..base import ProviderError, as_text
from ..open_data import Collected, Pending, day_of, decimal_text, us_close_label_ns
from ..public_http import PublicHttp

SOURCE_ID = "finra_shint"
PROVIDER_VERSION = "1.0.0"
URL = "https://api.finra.org/data/group/otcMarket/name/consolidatedShortInterest"
TOKEN_URL = (
    "https://ews.fip.finra.org/fip/rest/ews/oauth2/access_token?grant_type=client_credentials"
)
FEATURE_SET = "us_shint"
PAGE = 5_000
DEFAULT_DAYS = 45
MAX_PAGES = 400
QTY_FIELDS = (
    ("currentShortPositionQuantity", "short_position"),
    ("previousShortPositionQuantity", "prior_short_position"),
    ("averageDailyVolumeQuantity", "avg_daily_volume"),
    ("changePreviousNumber", "change_shares"),
)
STAT_FIELDS = (("daysToCoverQuantity", "days_to_cover"), ("changePercent", "change_pct"))
#: 원천이 "Default value is 0" 이라 밝힌 칸 — 0 은 실제 0 인지 기본값인지 모른다.
DEFAULT_ZERO = frozenset({"averageDailyVolumeQuantity", "daysToCoverQuantity"})


class FinraShortInterestSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        days: int = DEFAULT_DAYS,
        credentials: tuple[str, str] | None = None,
        now_ns: Callable[[], int],
    ) -> None:
        if not 1 <= days <= 400:
            raise ProviderError("--days 는 1~400(FINRA 는 결제일 기준 1년을 보관한다)")
        self._http = http
        self._days = days
        self._credentials = credentials
        self._now_ns = now_ns

    def _headers(self) -> dict[str, str]:
        headers = {"Accept": "application/json", "Content-Type": "application/json"}
        if self._credentials is None:
            return headers
        basic = base64.b64encode(f"{self._credentials[0]}:{self._credentials[1]}".encode()).decode()
        fetched = self._http.post_json(TOKEN_URL, None, headers={"Authorization": f"Basic {basic}"})
        try:
            token = json.loads((fetched.body or b"").decode("utf-8"))["access_token"]
        except (ValueError, KeyError, TypeError, UnicodeDecodeError):
            raise ProviderError("FINRA 토큰 응답에 access_token 이 없다") from None
        return {**headers, "Authorization": f"Bearer {token}"}

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, UTC).date()
        start = today - timedelta(days=self._days)
        headers = self._headers()
        offset = 0
        for _page in range(MAX_PAGES):
            body = {
                "limit": PAGE,
                "offset": offset,
                "dateRangeFilters": [
                    {
                        "fieldName": "settlementDate",
                        "startDate": start.isoformat(),
                        "endDate": today.isoformat(),
                    }
                ],
                "sortFields": ["settlementDate", "symbolCode"],
            }
            fetched = self._http.post_json(URL, body, headers=headers)
            revision = f"{SOURCE_ID}:{start}:{offset}:{fetched.sha256[:16]}"
            out.revisions.append(revision)
            try:
                rows = json.loads((fetched.body or b"").decode("utf-8")) if fetched.body else []
            except (UnicodeDecodeError, ValueError):
                raise ProviderError("FINRA 응답이 JSON 이 아니다") from None
            if not isinstance(rows, list):
                raise ProviderError("FINRA 응답이 배열이 아니다")
            for row in rows:
                if isinstance(row, Mapping):
                    normalize_row(row, out, fetched.received_ns, revision)
            if len(rows) < PAGE:
                break
            offset += PAGE
        else:
            out.note(f"finra_shint: {MAX_PAGES}쪽 상한 — 나머지는 다음 실행")
        out.calls = self._http.calls
        return out


def normalize_row(row: Mapping[str, Any], out: Collected, received: int, revision: str) -> None:
    day = day_of(row.get("settlementDate"))
    symbol = as_text(row.get("symbolCode")).upper()
    if day is None or not symbol:
        out.note("finra_shint: 결제일·심볼 없는 행 — 버림")
        return
    ts_ns = us_close_label_ns(day)
    available = max(received, ts_ns)

    def make(ids, row=row, ts_ns=ts_ns, available=available):
        rows = []
        for source_key, name in QTY_FIELDS:
            number = decimal_text(row.get(source_key))
            exact = (
                exact_decimal(number)
                if number is not None and number == number.to_integral_value()
                else None
            )
            quality = None if exact else "MISSING"
            if exact and source_key in DEFAULT_ZERO and number == 0:
                quality = "DEGRADED"
            rows.append(
                instrument_feature_row(
                    ids[0],
                    f"{FEATURE_SET}__{name}",
                    ts_ns,
                    available,
                    kind="QTY",
                    raw=exact[0] if exact else None,
                    scale=exact[1] if exact else None,
                    quality=quality,
                )
            )
        for source_key, name in STAT_FIELDS:
            number = decimal_text(row.get(source_key))
            quality = None
            if number is not None and source_key in DEFAULT_ZERO and number == 0:
                quality = "DEGRADED"
            rows.append(
                instrument_feature_row(
                    ids[0],
                    f"{FEATURE_SET}__{name}",
                    ts_ns,
                    available,
                    kind="STAT",
                    value=float(number) if number is not None else None,
                    quality=quality,
                )
            )
        for source_key, name, mark in (
            ("stockSplitFlag", "stock_split", "S"),
            ("revisionFlag", "prior_revised", "R"),
        ):
            flag = as_text(row.get(source_key)).upper()
            rows.append(
                instrument_feature_row(
                    ids[0],
                    f"{FEATURE_SET}__{name}",
                    ts_ns,
                    available,
                    kind="STAT",
                    value=1.0 if flag == mark else 0.0,
                )
            )
        for built in rows:
            built["_rev"] = revision
        return rows

    out.pending.append(
        Pending("features", ((symbol, None),), make, (True,), f"shint:{symbol}:{day}")
    )


def settlement_window(today: date, days: int) -> tuple[date, date]:
    return today - timedelta(days=days), today


__all__ = [
    "FEATURE_SET",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "URL",
    "FinraShortInterestSource",
    "normalize_row",
]
