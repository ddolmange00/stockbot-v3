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

여기 남는 것은 페이저(원천 호출)와 원문 파싱(`decimal_of`·`integer_of`)이다. 파싱된 값으로 봉을 만드는
계산 — 거래량 0 · 0 이하 가격 · 봉 기하 · 거래대금 평균가 검사 · KR 누적 거래대금 차분 사슬 · 품질 · 가격
scale/틱 — 은 Rust `stock_data::bars_ingest::minute`(`stockcore.kis_minute_day`, STR-25 S6)다.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from typing import Any
from zoneinfo import ZoneInfo

import stockcore

from ..normalize.bars import (
    QUALITY_DEGRADED,
    QUALITY_HEALTHY,
    NormalizeError,
    call_kernel,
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


#: 원문 필드 이름 — open·high·low·close·volume 순(파싱 순서 = 원본 오류 메시지 순서).
KR_FIELDS = ("stck_oprc", "stck_hgpr", "stck_lwpr", "stck_prpr", "cntg_vol")
US_FIELDS = ("open", "high", "low", "last", "evol")


def _amount(text: str, what: str) -> tuple[str, str | None]:
    """거래대금 원문 → 커널 입력(`("ok", str(Decimal) | None)` · `("err", NormalizeError 문구)`)."""
    try:
        return ("ok", str(decimal_of(text, what)) if text else None)
    except NormalizeError as exc:
        return ("err", str(exc))


def _fields(source: dict[str, Any], keys: tuple[str, ...], where: str) -> tuple[str, Any]:
    """시·고·저·종·거래량 원문 → 커널 입력. 파싱이 실패한 첫 칸의 문구가 그 행의 사유다."""
    try:
        prices = [str(decimal_of(as_text(source.get(key)), f"{where} {key}")) for key in keys[:4]]
        volume = integer_of(as_text(source.get(keys[4])), f"{where} {keys[4]}")
    except NormalizeError as exc:
        return ("err", str(exc))
    return ("ok", (prices, volume))


def _assemble(
    out: MinuteDay, records: list[tuple[Any, ...]], *, symbol: str, market: str, source_id: str, cumulative: bool
) -> list[int]:
    """파싱된 기록 → `out` 의 행·버린 사유·DEGRADED 수. 행이 된 기록의 위치를 돌려준다."""
    built = call_kernel(stockcore.kis_minute_day, records, cumulative)
    used = []
    for record, ts_ns, prices, scale, volume, turnover, pit, degraded in built["bars"]:
        out.rows.append(
            {
                "instrument_id": symbol,
                "market": market,
                "ts_ns": ts_ns,
                "open": prices[0],
                "high": prices[1],
                "low": prices[2],
                "close": prices[3],
                "price_scale": scale,
                "volume": volume,
                "turnover": turnover,
                "pit_available_at_ns": pit,
                "quality": QUALITY_DEGRADED if degraded else QUALITY_HEALTHY,
                "source_id": source_id,
                "revision": 0,
            }
        )
        used.append(record)
    out.dropped.extend(built["dropped"])
    out.degraded += built["degraded"]
    return used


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
        records = []
        for label in sorted(collected):
            row, payload = collected[label]
            where = f"{symbol} {ymd} {label}"
            records.append(
                (
                    where,
                    _ns(day, label, KR_TZ),
                    payload.fetched_at_ns,
                    _amount(as_text(row.get("acml_tr_pbmn")), f"{where} acml_tr_pbmn"),
                    _fields(row, KR_FIELDS, where),
                )
            )
        _assemble(out, records, symbol=symbol, market="KR", source_id=KR_SOURCE, cumulative=True)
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
                records = []
                payloads = []
                for (row_ymd, hms), (row, payload) in sorted(rows_by_key.items()):
                    if row_ymd != ymd or not (US_REGULAR_OPEN <= hms < US_REGULAR_CLOSE):
                        continue
                    where = f"{excd}:{symbol} {ymd} {hms}"
                    records.append(
                        (
                            where,
                            _ns(day, hms, US_TZ),
                            payload.fetched_at_ns,
                            _amount(as_text(row.get("eamt")), f"{where} eamt"),
                            _fields(row, US_FIELDS, where),
                        )
                    )
                    payloads.append(payload)
                # 통합 거래량이 아니다(모듈 설명) — 커널이 US 봉을 전부 DEGRADED 로 둔다.
                for index in _assemble(result, records, symbol=symbol, market="US", source_id=US_SOURCE, cumulative=False):
                    used.add(payloads[index].sha256)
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
