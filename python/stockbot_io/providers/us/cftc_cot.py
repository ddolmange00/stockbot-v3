"""CFTC Commitments of Traders(legacy futures-only) — 공개 Socrata API 직접 → ``MKT:US`` features (DAT-24 US ①의 COT,
관측 전용 · 가중 0).

왜 직접인가: market-trackers 덤프의 COT 는 2026-09-07 manifest 기준 ``rows 0 · stale`` 이다. 같은 1차 자료(CFTC 공개 보고
API)를 키 없이 직접 받는다 — ``https://publicreporting.cftc.gov/resource/6dca-aqww.json`` (Legacy Futures Only). 칸 이름은
2026-10-03 공개 행 하나로 확인(``report_date_as_yyyy_mm_dd`` · ``cftc_contract_market_code`` · ``open_interest_all`` ·
``comm_positions_long_all`` … · ``noncomm_postions_spread_all``(원천 철자 그대로) · ``traders_tot_all``).

* 행 = 계약(``cftc_contract_market_code``) × 보고일(화요일) — feature ``cot_<계약코드>_<칸>``(QTY, 계약 수·트레이더 수),
  ``ts_ns`` = 보고일 16:00 ET 라벨(그 화요일 장 마감 포지션). market-trackers 정규화와 같은 id(같은 1차 자료).
* 가용 시각: Socrata 시스템 칸 ``:updated_at``(없으면 ``:created_at``) — 그 행이 데이터셋에 실린(고쳐진) 순간, 수신 이하.
  둘 다 없으면 수신 순간(사유). CFTC 정기 공개(금 15:30 ET)는 일정이지 행의 실제 게시 시각이 아니라 쓰지 않는다.
* 빈 칸 = MISSING 행(0 이 아니다). 같은 계약·주에 다른 값이 다시 오면 첫 수신 유지 + 충돌 줄.
"""

from __future__ import annotations

import json
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
from typing import Any

from ..base import ProviderError, as_text
from ..open_data import Collected, day_of, iso_instant_ns, us_close_label_ns
from ..public_http import PublicHttp
from .market_trackers import cot_feature_rows

SOURCE_ID = "cftc_cot"
PROVIDER_VERSION = "1.0.0"
URL = "https://publicreporting.cftc.gov/resource/6dca-aqww.json"
PAGE = 50_000
DEFAULT_WEEKS = 4
#: CFTC 칸 → 우리 칸.
FIELDS = (
    ("open_interest_all", "open_interest"),
    ("comm_positions_long_all", "commercial_long"),
    ("comm_positions_short_all", "commercial_short"),
    ("noncomm_positions_long_all", "noncommercial_long"),
    ("noncomm_positions_short_all", "noncommercial_short"),
    ("noncomm_postions_spread_all", "noncommercial_spread"),
    ("nonrept_positions_long_all", "nonreportable_long"),
    ("nonrept_positions_short_all", "nonreportable_short"),
    ("tot_rept_positions_long_all", "total_reportable_long"),
    ("tot_rept_positions_short", "total_reportable_short"),
    ("traders_tot_all", "traders_total"),
)


class CftcCotSource:
    def __init__(
        self, http: PublicHttp, *, weeks: int = DEFAULT_WEEKS, now_ns: Callable[[], int]
    ) -> None:
        if not 1 <= weeks <= 1_500:
            raise ProviderError("--weeks 는 1~1500")
        self._http = http
        self._weeks = weeks
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, UTC).date()
        since = today - timedelta(weeks=self._weeks)
        offset = 0
        receipt_basis = 0
        while True:
            fetched = self._http.get(
                URL,
                params={
                    "$select": ":*, *",
                    "$where": f"report_date_as_yyyy_mm_dd >= '{since.isoformat()}T00:00:00.000'",
                    "$order": "report_date_as_yyyy_mm_dd, cftc_contract_market_code",
                    "$limit": str(PAGE),
                    "$offset": str(offset),
                },
            )
            revision = f"{SOURCE_ID}:6dca-aqww:{since}:{offset}:{fetched.sha256[:16]}"
            out.revisions.append(revision)
            try:
                rows = json.loads((fetched.body or b"").decode("utf-8"))
            except (UnicodeDecodeError, ValueError):
                raise ProviderError("CFTC 응답이 JSON 이 아니다") from None
            if not isinstance(rows, list):
                raise ProviderError("CFTC 응답이 배열이 아니다")
            for row in rows:
                if not isinstance(row, dict):
                    continue
                receipt_basis += normalize_row(row, out, fetched.received_ns, revision)
            if len(rows) < PAGE:
                break
            offset += PAGE
        if receipt_basis:
            out.note(
                f"cftc_cot: 시스템 갱신 시각 없는 행 {receipt_basis}개 — 가용 시각 = 수신 순간"
            )
        out.calls = self._http.calls
        return out


def normalize_row(row: dict[str, Any], out: Collected, received: int, revision: str) -> int:
    """한 행 → feature 행. 반환 = 가용 시각을 수신 순간으로 둔 행 수(0/1)."""
    day = day_of(as_text(row.get("report_date_as_yyyy_mm_dd"))[:10])
    code = as_text(row.get("cftc_contract_market_code"))
    if day is None or not code:
        out.note("cftc_cot: 보고일·계약코드 없는 행 — 버림")
        return 0
    stamp = iso_instant_ns(_utc(row.get(":updated_at") or row.get(":created_at")))
    available = min(stamp, received) if stamp is not None else received
    out.add(
        "features", cot_feature_rows(code, row, FIELDS, us_close_label_ns(day), available, revision)
    )
    return 0 if stamp is not None else 1


def _utc(value: Any) -> str:
    """Socrata 시스템 시각(``2026-09-26T19:31:02.000Z``) — 시각대 없는 표기는 UTC 가 아니라고 단정하지 않고 버린다."""
    text = as_text(value)
    return text if text.endswith("Z") or "+" in text[10:] else ""


def report_window(today: date, weeks: int) -> date:
    return today - timedelta(weeks=weeks)


__all__ = ["FIELDS", "PROVIDER_VERSION", "SOURCE_ID", "URL", "CftcCotSource", "normalize_row"]
