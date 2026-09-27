"""KIS 과거 1분봉 — 국내 일자지정 분봉(`FHKST03010230`)과 해외 분봉(`HHDFS76950200`)을 lake `bars` 행으로.

시세 전용 키(`KisQuoteClient`, `KIS_QUOTE_*`)만 쓴다(GET · ``/quotations/`` · ``FH``/``HH`` TR).

국내 ``/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice`` (레거시
`stockbot/markets/kr/feed/kis_daily_minute_records.py` 가 2026-08-02 실측한 규칙, 2026-09-27 재확인):

* ``FID_INPUT_DATE_1`` = 조회 거래일, ``FID_INPUT_HOUR_1`` = 그 안의 앵커(그 이하 120행, 최신순).
  **필터가 아니다** — 요청일 행이 모자라면 앞 거래일 행으로 채우고, 휴장일을 물으면 직전 거래일을 준다
  (2026-09-25 추석 요청 → 09-23 행). 그래서 요청일 행만 쓰고, 다른 날이 섞인 쪽에서 그날은 끝이다.
* 커서 = 그 쪽 가장 이른 라벨 - 1분(같은 라벨을 다시 주면 경계 1행이 겹친다). 하루 ≈ 382행(09:00~15:19
  연속 + 15:30 종가 단일가) = 4콜.
* ``stck_cntg_hour`` = 봉 **시작** 라벨(15:19 = 15:19~15:20, 15:30 = 종가 단일가). 행 = 시·고·저·종
  (``stck_oprc/hgpr/lwpr/prpr``) · ``cntg_vol`` · ``acml_tr_pbmn``(**그날 누적** 거래대금 — 2026-09-27 실측:
  15:18→15:19 차분 10.1억 = 35,609주 × 약 284,500원). 분 거래대금 = 누적 차분. 차분의 평균가가 그 봉의
  저가~고가 밖이면 누적의 뜻을 확인할 수 없으므로 거래대금 없음 · `DEGRADED`.
* 거래량 0 인 행 = 그 분 체결 없음 — 봉이 아니다(누적 차분의 사슬에는 쓴다).

해외 ``/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice`` (`kis_us_quote_feed.py` 실측 규칙):

* ``NEXT=1`` + ``KEYB`` = 앞 쪽 가장 이른 봉(ET ``xymd``+``xhms``) - 1분 → 그 앞 120행, 겹침 0. 첫 쪽은
  ``NEXT``·``KEYB`` 빈 값(최신). 연장 시간(04:00~20:00 ET)을 함께 주므로 하루 ≈ 8쪽이고, 깊이는 약
  20거래일이다(2026-09-27 실측: 158쪽에서 끝, 2026-08-28~09-25).
* 행 = ``open/high/low/last`` · ``evol``(분 거래량) · ``eamt``(분 거래대금). **정규장(09:30~16:00 ET)만**
  봉으로 쓴다 — `bars` 에 장 구분 열이 없어 연장 시간 봉이 섞이면 reader 가 가를 수 없다.
* **거래량은 통합 체결이 아니다**: 2026-09-23·25 AAPL·MSFT 정규장 분 거래량 합 = 같은 날 일봉(통합) 거래량의
  48~57%(거래대금도 같은 비율) — 가격(시가·분 종가)은 맞는다. 원인(거래소 한정 체결 등)은 확인하지 못했다.
  그래서 US 분봉은 전부 `DEGRADED` 다(가격은 쓸 수 있고, 거래량·거래대금은 통합 값으로 읽지 말 것).

두 시장 공통: `ts_ns` = 봉 시작의 그 시장 현지 시각(UTC ns), `pit_available_at_ns` = 그 쪽을 받은 시각.
그날이 **끝까지** 받아졌을 때만(개장 전 라벨 또는 앞 날짜에 닿음) 그날을 돌려준다 — 반쪽 하루는 행이
아니라 `incomplete` 다. 봉 기하가 틀린 행은 버리고 센다.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from decimal import Decimal
from typing import Any
from zoneinfo import ZoneInfo

from ..normalize.bars import (
    QUALITY_DEGRADED,
    QUALITY_HEALTHY,
    NormalizeError,
    bars_row,
    decimal_of,
    integer_of,
)
from .base import RawPayload, as_text, payload_sha256, source_revision
from .kis import KisQuoteClient

PROVIDER_VERSION = "1.0.0"
TIMEFRAME = "M1"
PAGE_ROWS = 120

KR_SOURCE = "kis_domestic_minute_history"
KR_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice"
KR_TR = "FHKST03010230"
KR_TZ = ZoneInfo("Asia/Seoul")
KR_ANCHOR = "153000"
KR_OPEN = "090000"
#: 하루 4콜 + 경계 여유 1.
KR_MAX_PAGES_PER_DAY = 6

US_SOURCE = "kis_overseas_minute"
US_PATH = "/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice"
US_TR = "HHDFS76950200"
US_TZ = ZoneInfo("America/New_York")
US_REGULAR_OPEN = "093000"
US_REGULAR_CLOSE = "160000"
#: 연장 시간 포함 하루 ≈ 8쪽 — 깊이(약 20거래일) 전체 ≈ 160쪽. 상한은 여유를 둔 값.
US_MAX_PAGES = 400


@dataclass
class MinuteDay:
    """한 종목 하루의 결과."""

    rows: list[dict[str, Any]] = field(default_factory=list)
    lineage: list[str] = field(default_factory=list)
    #: 그날을 끝까지 받았는가(아니면 행을 쓰지 않는다).
    complete: bool = False
    #: 버린 행과 사유.
    dropped: list[str] = field(default_factory=list)
    degraded: int = 0


def _ns(day: date, hhmmss: str, tz: ZoneInfo) -> int:
    local = datetime(day.year, day.month, day.day, int(hhmmss[:2]), int(hhmmss[2:4]), int(hhmmss[4:6]), tzinfo=tz)
    return int(local.timestamp()) * 1_000_000_000


def _bar(
    *,
    symbol: str,
    market: str,
    ts_ns: int,
    source: dict[str, Any],
    fields: dict[str, str],
    turnover: Decimal | None,
    fetched_at_ns: int,
    source_id: str,
    where: str,
    degraded: bool = False,
) -> tuple[dict[str, Any] | None, str | None, bool]:
    """행 하나 → (bars 행 또는 None, 버린 사유, DEGRADED 인가). 거래량 0 = 봉 아님(사유 없음)."""
    prices = {
        name: decimal_of(as_text(source.get(key)), f"{where} {key}") for name, key in fields.items() if name != "volume"
    }
    volume = integer_of(as_text(source.get(fields["volume"])), f"{where} {fields['volume']}")
    if volume == 0:
        return None, None, False
    if volume < 0 or any(value <= 0 for value in prices.values()):
        return None, f"{where}: 0 이하 가격·음수 거래량", False
    low, high = prices["low"], prices["high"]
    if not (low <= min(prices["open"], prices["close"]) and max(prices["open"], prices["close"]) <= high):
        return None, f"{where}: 봉 기하(low {low} · high {high})", False
    quality = QUALITY_HEALTHY
    if turnover is not None:
        average = turnover / volume
        if turnover < 0 or not (low <= average <= high):
            turnover = None
    if turnover is None or degraded:
        quality = QUALITY_DEGRADED
    row = bars_row(
        instrument_id=symbol,
        market=market,
        ts_ns=ts_ns,
        prices=prices,
        volume=volume,
        turnover=turnover,
        pit_available_at_ns=fetched_at_ns,
        quality=quality,
        source_id=source_id,
    )
    return row, None, quality == QUALITY_DEGRADED


class KisMinuteHistory:
    """시세 전용 클라이언트 위의 두 시장 1분봉 페이저."""

    def __init__(self, kis: KisQuoteClient, *, now_ns: Any = time.time_ns) -> None:
        self._kis = kis
        self._now_ns = now_ns
        self.calls = 0

    def _get(self, path: str, tr: str, params: dict[str, str], endpoint: str) -> RawPayload:
        body = self._kis.get(path, tr, params)
        self.calls += 1
        return RawPayload(
            endpoint=endpoint,
            params=params,
            body=body,
            sha256=payload_sha256(body),
            fetched_at_ns=int(self._now_ns()),
        )

    # ── 국내 ─────────────────────────────────────────────────────────────
    def kr_day(self, symbol: str, day: date) -> MinuteDay:
        """한 종목 한 거래일(KRX, ``FID_COND_MRKT_DIV_CODE=J``)."""
        ymd = day.strftime("%Y%m%d")
        out = MinuteDay()
        collected: dict[str, tuple[dict[str, Any], RawPayload]] = {}
        anchor = KR_ANCHOR
        for _ in range(KR_MAX_PAGES_PER_DAY):
            params = {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_HOUR_1": anchor,
                "FID_INPUT_DATE_1": ymd,
                "FID_PW_DATA_INCU_YN": "Y",
                "FID_FAKE_TICK_INCU_YN": "N",
            }
            payload = self._get(KR_PATH, KR_TR, params, f"dailychartprice-minute:{symbol}:{ymd}:{anchor}")
            out.lineage.append(source_revision(KR_SOURCE, day.isoformat(), payload))
            rows = payload.body.get("output2")
            if not isinstance(rows, list) or not rows:
                out.complete = bool(collected)  # 빈 쪽 = 그날 더 없다
                break
            same = [r for r in rows if isinstance(r, dict) and as_text(r.get("stck_bsop_date")) == ymd]
            for row in same:
                label = as_text(row.get("stck_cntg_hour"))
                if len(label) == 6 and label.isdigit():
                    collected.setdefault(label, (row, payload))
            labels = sorted(as_text(r.get("stck_cntg_hour")) for r in same)
            labels = [label for label in labels if len(label) == 6 and label.isdigit()]
            if not same or len(same) < len(rows) or len(rows) < PAGE_ROWS or (labels and labels[0] <= KR_OPEN):
                # 다른 날이 섞였다 · 쪽이 짧다 · 개장에 닿았다 = 그날은 여기까지다.
                out.complete = bool(collected)
                break
            anchor = (datetime.strptime(labels[0], "%H%M%S") - timedelta(minutes=1)).strftime("%H%M%S")
        if not out.complete:
            return out
        previous_acml: Decimal | None = Decimal(0)
        for label in sorted(collected):
            row, payload = collected[label]
            where = f"{symbol} {ymd} {label}"
            acml_text = as_text(row.get("acml_tr_pbmn"))
            try:
                acml = decimal_of(acml_text, f"{where} acml_tr_pbmn") if acml_text else None
                turnover = acml - previous_acml if acml is not None and previous_acml is not None else None
                bar, reason, degraded = _bar(
                    symbol=symbol,
                    market="KR",
                    ts_ns=_ns(day, label, KR_TZ),
                    source=row,
                    fields={
                        "open": "stck_oprc",
                        "high": "stck_hgpr",
                        "low": "stck_lwpr",
                        "close": "stck_prpr",
                        "volume": "cntg_vol",
                    },
                    turnover=turnover,
                    fetched_at_ns=payload.fetched_at_ns,
                    source_id=KR_SOURCE,
                    where=where,
                )
            except NormalizeError as exc:
                out.dropped.append(str(exc))
                previous_acml = None
                continue
            previous_acml = acml
            if reason:
                out.dropped.append(reason)
            if bar is not None:
                out.rows.append(bar)
                out.degraded += degraded
        return out

    # ── 해외 ─────────────────────────────────────────────────────────────
    def us_days(self, symbol: str, excd: str, days: list[date]) -> dict[date, MinuteDay]:
        """최신부터 거슬러 `days` 중 가장 이른 날의 개장 전까지. 정규장 봉만, 끝까지 받은 날만 complete."""
        wanted = {d.strftime("%Y%m%d"): d for d in days}
        oldest = min(wanted)
        rows_by_key: dict[tuple[str, str], tuple[dict[str, Any], RawPayload]] = {}
        pages: list[RawPayload] = []
        keyb, next_flag = "", ""
        earliest_seen: tuple[str, str] | None = None
        for _ in range(US_MAX_PAGES):
            params = {
                "AUTH": "",
                "EXCD": excd,
                "SYMB": symbol,
                "NMIN": "1",
                "PINC": "1",
                "NEXT": next_flag,
                "NREC": str(PAGE_ROWS),
                "FILL": "",
                "KEYB": keyb,
            }
            payload = self._get(US_PATH, US_TR, params, f"itemchartprice-minute:{excd}:{symbol}:{keyb or 'latest'}")
            pages.append(payload)
            rows = [
                r
                for r in (payload.body.get("output2") or [])
                if isinstance(r, dict) and len(as_text(r.get("xymd"))) == 8 and len(as_text(r.get("xhms"))) == 6
            ]
            if not rows:
                break
            for row in rows:
                key = (as_text(row["xymd"]), as_text(row["xhms"]))
                rows_by_key.setdefault(key, (row, payload))
            page_oldest = min((as_text(r["xymd"]), as_text(r["xhms"])) for r in rows)
            if earliest_seen is not None and page_oldest >= earliest_seen:
                break  # 커서가 나아가지 않는다
            earliest_seen = page_oldest
            if page_oldest[0] < oldest or (page_oldest[0] == oldest and page_oldest[1] < US_REGULAR_OPEN):
                break
            anchor = datetime.strptime(page_oldest[0] + page_oldest[1], "%Y%m%d%H%M%S") - timedelta(minutes=1)
            keyb, next_flag = anchor.strftime("%Y%m%d%H%M%S"), "1"
        out: dict[date, MinuteDay] = {}
        for ymd, day in wanted.items():
            result = MinuteDay()
            # 그날 개장 전 봉(또는 앞 날)을 봤으면 정규장 전체가 받은 범위 안이다.
            result.complete = earliest_seen is not None and (
                earliest_seen[0] < ymd or (earliest_seen[0] == ymd and earliest_seen[1] < US_REGULAR_OPEN)
            )
            used: set[str] = set()
            if result.complete:
                for (row_ymd, hms), (row, payload) in sorted(rows_by_key.items()):
                    if row_ymd != ymd or not (US_REGULAR_OPEN <= hms < US_REGULAR_CLOSE):
                        continue
                    where = f"{excd}:{symbol} {ymd} {hms}"
                    try:
                        amount = as_text(row.get("eamt"))
                        bar, reason, degraded = _bar(
                            symbol=symbol,
                            market="US",
                            ts_ns=_ns(day, hms, US_TZ),
                            source=row,
                            fields={"open": "open", "high": "high", "low": "low", "close": "last", "volume": "evol"},
                            turnover=decimal_of(amount, f"{where} eamt") if amount else None,
                            fetched_at_ns=payload.fetched_at_ns,
                            source_id=US_SOURCE,
                            where=where,
                            degraded=True,  # 통합 거래량이 아니다(모듈 설명)
                        )
                    except NormalizeError as exc:
                        result.dropped.append(str(exc))
                        continue
                    if reason:
                        result.dropped.append(reason)
                    if bar is not None:
                        result.rows.append(bar)
                        result.degraded += degraded
                        used.add(payload.sha256)
            result.lineage = [
                source_revision(US_SOURCE, day.isoformat(), payload) for payload in pages if payload.sha256 in used
            ]
            out[day] = result
        return out


__all__ = [
    "KR_SOURCE",
    "PROVIDER_VERSION",
    "TIMEFRAME",
    "US_SOURCE",
    "KisMinuteHistory",
    "MinuteDay",
]
