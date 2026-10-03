"""FINRA 공매도 잔고(Equity Short Interest, 월 2회) → 종목 ``features`` ``us_shint__*`` (DAT-24 US ④, 관측 전용 · 가중 0).

Reg SHO 일별 공매도 거래량은 market-trackers 덤프(``us_shvol``)가 이미 1차 출처 그대로 주므로 여기서 다시 받지 않는다(같은 값을
두 원천이 쓰지 않는다). 이 모듈은 **잔고**(결제일 기준 미상환 공매도 주식 수) — 거래량과 다른 양이다.

원천(2026-10-03 공식 문서 실독 · DAT-24c):

* 첫 구현은 Query API ``POST api.finra.org/data/group/otcMarket/name/consolidatedShortInterest`` 에 ``sortFields`` 를
  ``dateRangeFilters`` 와 함께 보냈고 실호출이 **HTTP 400** 이었다. 개발자 문서(developer.finra.org/docs) "Sorting Restrictions":
  ``sortFields`` 는 데이터셋 **파티션 칸에 compareType EQUAL 필터**가 있어야 하고 없으면 오류 응답 — 이 데이터셋의 파티션 칸 =
  ``settlementDate``(메타데이터 ``partitionFields``). 또 GET/POST Data 의 ``Authorization: Bearer <FIP 토큰>`` 은 **required**
  (공개 자격도 API Console 계정 발급) — 키 없는 공개 접근이 문서상 없다.
* 그래서 **FINRA 가 무료로 게시하는 결제일별 파일**을 쓴다(www.finra.org "Equity Short Interest Files"):
  ``https://cdn.finra.org/equity/otcmarket/biweekly/shrt<YYYYMMDD>.csv`` — 파이프(``|``) 구분, 따옴표, 머리 = Query API 와
  같은 칸(``accountingYearMonthNumber|symbolCode|issueName|issuerServicesGroupExchangeCode|marketClassCode|
  currentShortPositionQuantity|previousShortPositionQuantity|stockSplitFlag|averageDailyVolumeQuantity|daysToCoverQuantity|
  revisionFlag|changePercent|changePreviousNumber|settlementDate``, 2026-09-15 파일 머리 실측), 2021-06 부터 거래소 상장 종목 포함.
  어떤 결제일이 있는지 = 인증 없는 Query API 파티션 목록(``GET api.finra.org/partitions/group/otcMarket/name/
  consolidatedShortInterest`` → ``availablePartitions[].partitions[0]``, 메타데이터·파티션 GET 은 공개 — 실측).
* 칸 뜻(메타데이터 API): ``averageDailyVolumeQuantity``·``daysToCoverQuantity`` "Default value is 0", ``stockSplitFlag`` 'S',
  ``revisionFlag`` 'R' = 직전 회차 잔고 정정. 자격 없음 · 키 없음.

* ``ts_ns`` = 결제일 16:00 ET 라벨(그날 장 마감 포지션). 가용 시각 = 그 파일의 ``Last-Modified``(FINRA 가 올린 순간, 수신 이하 ·
  결제일 라벨 이상), 없으면 수신 순간 — 행마다 게시 시각은 없다(회차 게시는 결제일 뒤 약 7영업일).
* QTY = 잔고·직전 잔고·평균 거래량·변화 주식 수(정수), STAT = 커버 일수·변화율, 표지 = ``stock_split``·``prior_revised``
  (1/0 — 원천 문자 'S'·'R' 의 있음/없음). 평균 거래량·커버 일수의 0 은 원천 기본값과 실제 0 을 구분할 수 없어 ``DEGRADED``.
  빈 칸 = ``MISSING``.
* 판정 = 결제일 기준이 아니라 수집 시작 순간(원천 심볼 = 그 회차의 심볼이지만 최근 회차만 받는 기본 창에서 같다).
"""

from __future__ import annotations

import csv
import io
import json
from collections.abc import Callable, Mapping
from datetime import UTC, date, datetime, timedelta
from typing import Any

from ...normalize.features import instrument_feature_row
from ...normalize.relations import exact_decimal
from ..base import ProviderError, as_text
from ..open_data import Collected, Pending, day_of, decimal_text, us_close_label_ns
from ..public_http import PublicHttp, published_ns

SOURCE_ID = "finra_shint"
PROVIDER_VERSION = "2.0.0"
PARTITIONS_URL = "https://api.finra.org/partitions/group/otcMarket/name/consolidatedShortInterest"
FILE_URL = "https://cdn.finra.org/equity/otcmarket/biweekly/shrt{day}.csv"
FEATURE_SET = "us_shint"
DEFAULT_DAYS = 45
#: 파일 하나 ≈ 2.7 MB(2026-09-15) — 상한은 넉넉히.
MAX_FILE_BYTES = 64 * 1024 * 1024
REQUIRED_COLUMNS = frozenset({"settlementDate", "symbolCode", "currentShortPositionQuantity"})
QTY_FIELDS = (
    ("currentShortPositionQuantity", "short_position"),
    ("previousShortPositionQuantity", "prior_short_position"),
    ("averageDailyVolumeQuantity", "avg_daily_volume"),
    ("changePreviousNumber", "change_shares"),
)
STAT_FIELDS = (("daysToCoverQuantity", "days_to_cover"), ("changePercent", "change_pct"))
#: 원천이 "Default value is 0" 이라 밝힌 칸 — 0 은 실제 0 인지 기본값인지 모른다.
DEFAULT_ZERO = frozenset({"averageDailyVolumeQuantity", "daysToCoverQuantity"})


def settlement_dates(body: Any) -> list[date]:
    """파티션 목록 응답 → 결제일(오름차순). 모양이 다르면 ProviderError — 빈 목록을 "회차 없음" 으로 꾸미지 않는다."""
    if not isinstance(body, Mapping) or not isinstance(body.get("availablePartitions"), list):
        raise ProviderError("FINRA 파티션 목록에 availablePartitions 가 없다")
    out = set()
    for item in body["availablePartitions"]:
        values = item.get("partitions") if isinstance(item, Mapping) else None
        day = day_of(values[0]) if isinstance(values, list) and values else None
        if day is not None:
            out.add(day)
    return sorted(out)


class FinraShortInterestSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        days: int = DEFAULT_DAYS,
        now_ns: Callable[[], int],
    ) -> None:
        if not 1 <= days <= 400:
            raise ProviderError("--days 는 1~400(FINRA 는 결제일 기준 1년을 보관한다)")
        self._http = http
        self._days = days
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, UTC).date()
        start = today - timedelta(days=self._days)
        listing = self._http.get(PARTITIONS_URL, headers={"Accept": "application/json"})
        try:
            body = json.loads((listing.body or b"").decode("utf-8"))
        except (UnicodeDecodeError, ValueError):
            raise ProviderError("FINRA 파티션 목록이 JSON 이 아니다") from None
        days = [d for d in settlement_dates(body) if start <= d <= today]
        if not days:
            out.note(f"finra_shint: {start}~{today} 에 게시된 결제일 없음(파티션 목록)")
        for day in days:
            label = day.strftime("%Y%m%d")
            fetched = self._http.get(
                FILE_URL.format(day=label), allow=(403, 404), max_bytes=MAX_FILE_BYTES
            )
            if fetched.status != 200:
                out.note(
                    f"finra_shint: 결제일 {day} 파일 HTTP {fetched.status} — 목록엔 있으나 파일 미게시, 다음 실행"
                )
                continue
            revision = f"{SOURCE_ID}:{label}:{fetched.sha256[:16]}"
            out.revisions.append(revision)
            published, basis = published_ns(fetched)
            if basis != "last_modified":
                out.note(f"finra_shint: {day} 파일 Last-Modified 없음 — 가용 시각 = 수신 순간")
            count = read_file(fetched.body or b"", out, published, revision, day)
            out.note(f"finra_shint: 결제일 {day} 행 {count}")
        out.calls = self._http.calls
        return out


def read_file(body: bytes, out: Collected, published: int, revision: str, day: date) -> int:
    text = body.decode("utf-8-sig", errors="replace")
    reader = csv.DictReader(io.StringIO(text), delimiter="|", quotechar='"')
    names = {(n or "").strip() for n in reader.fieldnames or []}
    if not names >= REQUIRED_COLUMNS:
        raise ProviderError(f"FINRA {day} 파일 머리가 메타데이터 칸과 다르다: {reader.fieldnames}")
    count = 0
    for row in reader:
        clean = {(k or "").strip(): v for k, v in row.items() if k}
        if day_of(clean.get("settlementDate")) != day:
            out.note(f"finra_shint: {day} 파일에 다른 결제일 행 — 버림")
            continue
        normalize_row(clean, out, published, revision)
        count += 1
    return count


def normalize_row(row: Mapping[str, Any], out: Collected, published: int, revision: str) -> None:
    day = day_of(row.get("settlementDate"))
    symbol = as_text(row.get("symbolCode")).upper()
    if day is None or not symbol:
        out.note("finra_shint: 결제일·심볼 없는 행 — 버림")
        return
    ts_ns = us_close_label_ns(day)
    available = max(published, ts_ns)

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


__all__ = [
    "FEATURE_SET",
    "FILE_URL",
    "PARTITIONS_URL",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "FinraShortInterestSource",
    "normalize_row",
    "read_file",
    "settlement_dates",
]
