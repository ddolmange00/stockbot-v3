"""KIS 과거 1분봉 — 국내 일자지정 분봉(`FHKST03010230`)과 해외 분봉(`HHDFS76950200`)을 lake 행으로.

정규장 분봉은 `bars/market=<M>/tf=M1/date=<D>`, 연장 시간(장전·장후) 분봉은 **따로**
`bars_ext/market=<M>/tf=M1/date=<D>`(`stock_domain::lake::bars_ext_partition`)에 간다 — `bars` 의 분봉은
모든 reader 가 정규장으로 읽으므로 연장 시간 봉이 섞이면 가를 수 없다.

시세 전용 키(`KisQuoteClient`, `KIS_QUOTE_*`)만 쓴다(GET · ``/quotations/`` · ``FH``/``HH`` TR).

장 구분(`stockcore.minute_session` = `stock_data::volume_basis::minute_session`, 봉 **시작** 라벨 기준):

| 장 | KR (KST) | US (ET) |
|---|---|---|
| `PRE` | 08:00 ≤ 시작 < 09:00 | 04:00 ≤ 시작 < 09:30 |
| `REGULAR` | 09:00 ≤ 시작 ≤ 마감(15:30) | 09:30 ≤ 시작 ≤ 마감(16:00, 조기 13:00) |
| `AFTER` | 마감 < 시작 < 20:00 | 마감 < 시작 < 20:00 |

마감 분은 **정규장**이다: KR 15:30 행 = 종가 단일가, US 16:00:00 행 = 16:00:00 종가 크로스(closing
cross) + 16:00:00~16:00:59 체결(2026-10-05 원문 실측, AAPL NAS 2026-10-02: 15:59 501,129 · **16:00
7,981,514** · 16:01 1,313). 2026-10-05 전에는 US 정규장 거름이 `< 16:00` 이라 이 행(일봉 대비 ≈ 8 %)을
버렸다. 마감 시각은 호출자가 거래일마다 달력에서 준다(조기 마감 = 13:00, 그날 13:01~ 은 장후).

국내 ``/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice`` (레거시
`stockbot/markets/kr/feed/kis_daily_minute_records.py` 가 2026-08-02 실측한 규칙, 2026-09-27 재확인):

* ``FID_INPUT_DATE_1`` = 조회 거래일, ``FID_INPUT_HOUR_1`` = 그 안의 앵커(그 이하 120행, 최신순).
  **필터가 아니다** — 요청일 행이 모자라면 앞 거래일 행으로 채우고, 휴장일을 물으면 직전 거래일을 준다
  (2026-09-25 추석 요청 → 09-23 행). 그래서 요청일 행만 쓰고, 다른 날이 섞인 쪽(또는 짧은 쪽)에서 그날은
  끝이다 — 그 쪽에 닿아야 장전까지 다 받은 것이다.
* 첫 앵커 = ``200000``: KRX 애프터마켓(2026-09-14 개설, 16:00~20:00 연속매매)의 행도 J 구분이 준다(리드
  실측 005930 2026-10-02 18:00~19:59). 2026-09-14 전 거래일의 `AFTER` 는 애프터마켓이 아니라 그때의 KRX
  시간외(15:40~16:00 종가 · 16:00~18:00 단일가, 10분 간격) 체결이다 — 같은 dataset, 다른 시장 구조.
  2026-09-14 부터 16:00~18:00 단일가는 없어지고 애프터마켓(16:00~20:00 연속매매)으로 바뀌었다. 15:40~16:00 장후 시간외
  종가(당일 종가 고정)는 남아 있다(b6 2026-10-13, KIS 포털 order-cash 2026-05-07 판).
  NXT 는 다른 시장이라 받지 않는다(J = KRX 만 — 거래량 기준 `stockcore.volume_basis("KR",
  "kis_domestic_minute_history")` = ``KRX_ONLY``, `UN` = `J` + `NX` 2026-09-28 실측). KIS 는 09:00 이전
  행을 주지 않았다(2026-10-05 lake 실측: KR 분봉 약 1.8억 행 중 09:00 이전 0 — 그 쪽까지 받는 페이저였다);
  주면 `PRE` 로 간다.
* 커서 = 그 쪽 가장 이른 라벨 - 1분. 하루 ≈ 382행(정규장) + 장후 ≈ 270행 = 6콜.
* ``stck_cntg_hour`` = 봉 **시작** 라벨. 행 = 시·고·저·종(``stck_oprc/hgpr/lwpr/prpr``) · ``cntg_vol`` ·
  ``acml_tr_pbmn``(**그날 누적** 거래대금 — 2026-09-27 실측). 분 거래대금 = 누적 차분이고, 사슬은 라벨
  순서로 하루 전체(장전·정규장·장후)를 한 번에 잇는다. 차분의 평균가가 그 봉의 저가~고가 밖이면 누적의
  뜻을 확인할 수 없으므로 거래대금 없음 · `DEGRADED`(장후 누적이 이어지지 않으면 장후 첫 분이 그렇게 된다 —
  정직한 결과다).
* 거래량 0 인 행 = 그 분 체결 없음 — 봉이 아니다(누적 차분의 사슬에는 쓴다).

해외 ``/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice`` (`kis_us_quote_feed.py` 실측 규칙):

* ``NEXT=1`` + ``KEYB`` = 앞 쪽 가장 이른 봉(ET ``xymd``+``xhms``) - 1분 → 그 앞 120행, 겹침 0. 첫 쪽은
  ``NEXT``·``KEYB`` 빈 값(최신). 연장 시간(04:00~20:00 ET)을 함께 주므로 하루 ≈ 8쪽이고, 깊이는 약
  20거래일이다(2026-09-27 실측: 158쪽에서 끝, 2026-08-28~09-25). 가장 이른 날의 장전까지 받으려면 그 앞
  날짜의 행에 닿을 때까지 넘긴다.
* 행 = ``open/high/low/last`` · ``evol``(분 거래량) · ``eamt``(분 거래대금).
* **거래량 기준 = 거래소 체결만**(`stockcore.volume_basis("US", "kis_overseas_minute")` =
  ``EXCHANGE_PRINTS_ONLY``): 2026-10-05 실측 — 정규장 분 거래량 합 / 일봉(통합) = 0.49, FINRA 장외(TRF) / 일봉
  = 0.40, 둘의 합 0.92(나머지 ≈ 종가 크로스). 웹소켓 체결·REST 분봉 테이프와 분 단위로 같다(비 1.0).
  가격은 맞다. 이건 원천의 거래량 기준이지 품질이 아니다 — 행 품질은 KR 과 같은 거래대금 검사 하나다
  (2026-10-05 전에는 US 분봉을 전부 `DEGRADED` 로 썼고, reader 가 그 행을 값으로 다시 판정한다:
  `stock_data::volume_basis::effective_bar_quality`).

두 시장 공통: `ts_ns` = 봉 시작의 그 시장 현지 시각(UTC ns), `pit_available_at_ns` = 그 쪽을 받은 시각.
정규장은 그날 개장 전까지(KR: 다른 날·짧은 쪽, US: 개장 전 라벨 또는 앞 날짜) 받았을 때만 행이 되고
(`complete`), 연장 시간은 장전과 장후를 **둘 다** 끝까지 받았을 때만 행이 된다(`extended_complete`: 앞
날짜에 닿았고, 그날 20:00 이후에 받았거나 뒤 날짜의 행을 봤다). 반쪽은 행이 아니라 `incomplete` 다. 봉
기하가 틀린 행은 버리고 센다.

여기 남는 것은 페이저(원천 호출)와 원문 파싱(`decimal_of`·`integer_of`)이다. 파싱된 값으로 봉을 만드는
계산 — 거래량 0 · 0 이하 가격 · 봉 기하 · 거래대금 평균가 검사 · KR 누적 거래대금 차분 사슬 · 품질 · 가격
scale/틱 — 은 Rust `stock_data::bars_ingest::minute`(`stockcore.kis_minute_day`, STR-25 S6)이고, 장 구분은
`stockcore.minute_session` 이다.
"""

from __future__ import annotations

import time
from collections.abc import Mapping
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
from .us.kis_symbols import kis_symbol

PROVIDER_VERSION = "1.1.0"
TIMEFRAME = "M1"
PAGE_ROWS = 120

SESSION_PRE = "PRE"
SESSION_REGULAR = "REGULAR"
SESSION_AFTER = "AFTER"
#: 연장 시간이 끝나는 현지 시각 — 그 뒤에 받은 쪽이어야 장후가 끝까지다(+ 1분 마무리).
EXTENDED_END = "200100"

KR_SOURCE = "kis_domestic_minute_history"
KR_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice"
KR_TR = "FHKST03010230"
KR_TZ = ZoneInfo("Asia/Seoul")
#: 첫 앵커 — 애프터마켓 끝(20:00) 이하 120행부터.
KR_ANCHOR = "200000"
#: KRX 정규장 마감(종가 단일가) — 달력이 다른 마감을 주지 않을 때.
KR_CLOSE = "153000"
#: 정규장 ≈ 382 + 장후 ≈ 270 = 6콜 + 경계 여유 2.
KR_MAX_PAGES_PER_DAY = 8
#: 국내 분봉을 묻는 시장 — KRX(`J`). NXT(`NX`)·통합(`UN`)은 다른 시장이라 받지 않는다.
KR_MARKET_DIV = "J"
#: 종가 단일가 라벨 이동의 계보 표지(SB-43b) — ``auction-relabel:M1:<날>:<종목>:<원래 라벨>``.
AUCTION_RELABEL_MARKER = "auction-relabel"
#: 마감 뒤 이 폭 안의 첫 행 = 종가 단일가 체결(KRX 는 15:30~15:40 에 다른 체결이 없다).
AUCTION_WINDOW = timedelta(minutes=10)

US_SOURCE = "kis_overseas_minute"
US_PATH = "/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice"
US_TR = "HHDFS76950200"
US_TZ = ZoneInfo("America/New_York")
US_REGULAR_OPEN = "093000"
#: 정규장 마감(16:00:00 종가 크로스 행 포함) — 조기 마감 날은 달력이 `130000` 을 준다.
US_REGULAR_CLOSE = "160000"
US_EARLY_CLOSE = "130000"
#: 연장 시간 포함 하루 ≈ 8쪽 — 깊이(약 20거래일) 전체 ≈ 160쪽. 상한은 여유를 둔 값.
US_MAX_PAGES = 400


@dataclass
class MinuteDay:
    """한 종목 하루의 결과 — 정규장(`rows`)과 연장 시간(`extended_rows`)을 따로."""

    rows: list[dict[str, Any]] = field(default_factory=list)
    lineage: list[str] = field(default_factory=list)
    #: 정규장을 끝까지 받았는가(아니면 `rows` 를 쓰지 않는다).
    complete: bool = False
    #: 끝까지 받지 못한 원천 쪽 사유(`complete` 가 거짓일 때): ``SOURCE_EMPTY``(그날을 물었는데 원천이 행을 하나도
    #: 주지 않았다) · ``SOURCE_NO_ROWS_FOR_DAY``(행은 왔으나 그날 날짜가 아니다) · ``PAGE_LIMIT``(쪽 상한까지 개장에
    #: 닿지 못했다) · ``NOT_REACHED_OPEN``(US: 커서가 그날 개장 전에 닿지 못했다).
    incomplete_reason: str | None = None
    #: 버린 행과 사유.
    dropped: list[str] = field(default_factory=list)
    degraded: int = 0
    #: 장전·장후 행(`bars_ext`) — `extended_complete` 일 때만 채운다.
    extended_rows: list[dict[str, Any]] = field(default_factory=list)
    #: 장전과 장후를 둘 다 끝까지 받았는가.
    extended_complete: bool = False
    extended_degraded: int = 0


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


def closing_auction_relabel(collected: dict[str, Any], close_hhmmss: str, market_div: str) -> str | None:
    """KIS 가 종가 단일가 체결을 마감 라벨이 아니라 몇 분 뒤 라벨로 준 날, 그 행을 마감 라벨로 옮긴다.

    실측(SB-43b, 2026-10-13): KRX(`J`) 분봉 이력에서 일부 종목·날의 종가 단일가 체결이 ``153200`` 으로 온다
    (`153000` 행은 없다). 그 행의 종가·거래량은 크레온 5분봉의 15:30 봉과 같고(293780 2026-08-21: 6,800·10,001 vs
    6,800·10,005), lake 33일 동안 15:31~15:39 라벨 행은 196개 전부 ``153200`` 이었으며 같은 종목·날의 ``153000``
    행과 함께 온 적이 없다. 그대로 두면 `minute_session` 이 장후(`AFTER`)로 분류해 `bars_ext` 로 가거나, 장후를 끝까지
    받지 않은 날(저녁 16시대 수집)에는 아예 버려져 정규장에 종가 단일가가 빠졌다(KR `M1` 종목·일의 7.4 %).

    규칙: `market_div` 가 KRX(`J`)이고 마감 라벨 행이 없으며 마감 뒤 :data:`AUCTION_WINDOW` 안에 행이 있으면, 그
    첫 행을 마감 라벨로 옮긴다(`collected` 를 바꾼다). 옮긴 원래 라벨을 돌려준다(없으면 None). NXT·통합 시장은
    15:30 뒤에도 체결이 이어지므로 이 규칙을 쓰지 않는다 — 응답 행에는 거래소 칸이 없고, 요청한 시장 구분이 곧
    거래소 구분이다.
    """
    if market_div != KR_MARKET_DIV or close_hhmmss in collected:
        return None
    close = datetime.strptime(close_hhmmss, "%H%M%S")
    end = (close + AUCTION_WINDOW).strftime("%H%M%S")
    late = sorted(label for label in collected if close_hhmmss < label < end)
    if not late:
        return None
    collected[close_hhmmss] = collected.pop(late[0])
    return late[0]


def session_of(market: str, hhmmss: str, close_hhmmss: str) -> str | None:
    """분봉 시작 라벨의 장(`PRE`·`REGULAR`·`AFTER`, 밖이면 `None`) — `stockcore.minute_session`."""
    return call_kernel(stockcore.minute_session, market, hhmmss, close_hhmmss)


def _assemble(
    out: MinuteDay,
    records: list[tuple[Any, ...]],
    sessions: list[str],
    *,
    symbol: str,
    market: str,
    source_id: str,
    cumulative: bool,
    keep_regular: bool,
    keep_extended: bool,
) -> list[int]:
    """파싱된 기록(하루 전체, 라벨 순) → `out` 의 정규장·연장 시간 행·버린 사유·DEGRADED 수.

    커널은 하루 전체를 한 번에 본다 — KR 누적 거래대금 사슬이 장 경계에서 끊기지 않게. 행이 된 기록의
    위치를 돌려준다(쓰지 않는 쪽의 행은 세지 않는다)."""
    built = call_kernel(stockcore.kis_minute_day, records, cumulative)
    used = []
    for record, ts_ns, prices, scale, volume, turnover, pit, degraded in built["bars"]:
        regular = sessions[record] == SESSION_REGULAR
        if not (keep_regular if regular else keep_extended):
            continue
        row = {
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
        if regular:
            out.rows.append(row)
            out.degraded += int(bool(degraded))
        else:
            out.extended_rows.append(row)
            out.extended_degraded += int(bool(degraded))
        used.append(record)
    out.dropped.extend(built["dropped"])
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
    def kr_day(self, symbol: str, day: date, close_hhmmss: str = KR_CLOSE) -> MinuteDay:
        """한 종목 한 거래일(KRX, ``FID_COND_MRKT_DIV_CODE=J``) — 정규장과 장전·장후.

        `close_hhmmss` = 그날 정규장 마감(달력; 기본 15:30)."""
        ymd = day.strftime("%Y%m%d")
        out = MinuteDay()
        collected: dict[str, tuple[dict[str, Any], RawPayload]] = {}
        anchor = KR_ANCHOR
        first_fetch: int | None = None
        for _ in range(KR_MAX_PAGES_PER_DAY):
            params = {
                "FID_COND_MRKT_DIV_CODE": KR_MARKET_DIV,
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_HOUR_1": anchor,
                "FID_INPUT_DATE_1": ymd,
                "FID_PW_DATA_INCU_YN": "Y",
                "FID_FAKE_TICK_INCU_YN": "N",
            }
            payload = self._get(KR_PATH, KR_TR, params, f"dailychartprice-minute:{symbol}:{ymd}:{anchor}")
            if first_fetch is None:
                first_fetch = payload.fetched_at_ns
            out.lineage.append(source_revision(KR_SOURCE, day.isoformat(), payload))
            rows = payload.body.get("output2")
            if not isinstance(rows, list) or not rows:
                out.complete = bool(collected)  # 빈 쪽 = 그날 더 없다
                if not collected:
                    out.incomplete_reason = "SOURCE_EMPTY"
                break
            same = [r for r in rows if isinstance(r, dict) and as_text(r.get("stck_bsop_date")) == ymd]
            for row in same:
                label = as_text(row.get("stck_cntg_hour"))
                if len(label) == 6 and label.isdigit():
                    collected.setdefault(label, (row, payload))
            labels = sorted(as_text(r.get("stck_cntg_hour")) for r in same)
            labels = [label for label in labels if len(label) == 6 and label.isdigit()]
            if not same or len(same) < len(rows) or len(rows) < PAGE_ROWS or not labels or labels[0] == "000000":
                # 다른 날이 섞였다 · 쪽이 짧다 = 그날은 장전까지 여기서 끝이다.
                out.complete = bool(collected)
                if not collected:
                    out.incomplete_reason = "SOURCE_NO_ROWS_FOR_DAY"
                break
            anchor = (datetime.strptime(labels[0], "%H%M%S") - timedelta(minutes=1)).strftime("%H%M%S")
        else:
            out.incomplete_reason = "PAGE_LIMIT"
        if not out.complete:
            return out
        out.extended_complete = first_fetch is not None and first_fetch >= _ns(day, EXTENDED_END, KR_TZ)
        moved = closing_auction_relabel(collected, close_hhmmss, KR_MARKET_DIV)
        if moved is not None:
            out.lineage.append(f"{AUCTION_RELABEL_MARKER}:{TIMEFRAME}:{day.isoformat()}:{symbol}:{moved}")
        records, sessions = [], []
        for label in sorted(collected):
            row, payload = collected[label]
            where = f"{symbol} {ymd} {label}"
            session = session_of("KR", label, close_hhmmss)
            if session is None:
                out.dropped.append(f"{where}: 장 밖(08:00~20:00 KST 밖)")
                continue
            sessions.append(session)
            records.append(
                (
                    where,
                    _ns(day, label, KR_TZ),
                    payload.fetched_at_ns,
                    _amount(as_text(row.get("acml_tr_pbmn")), f"{where} acml_tr_pbmn"),
                    _fields(row, KR_FIELDS, where),
                )
            )
        _assemble(
            out, records, sessions, symbol=symbol, market="KR", source_id=KR_SOURCE, cumulative=True,
            keep_regular=True, keep_extended=out.extended_complete,
        )
        return out

    # ── 해외 ─────────────────────────────────────────────────────────────
    def us_days(self, symbol: str, excd: str, days: Mapping[date, str]) -> dict[date, MinuteDay]:
        """최신부터 거슬러 `days` 중 가장 이른 날의 앞 날짜까지. `days` = 거래일 → 그날 정규장 마감
        (달력의 ``HHMMSS`` — ``160000`` 또는 조기 ``130000``)."""
        wanted = {d.strftime("%Y%m%d"): d for d in days}
        closes = {d.strftime("%Y%m%d"): close for d, close in days.items()}
        oldest = min(wanted)
        rows_by_key: dict[tuple[str, str], tuple[dict[str, Any], RawPayload]] = {}
        pages: list[RawPayload] = []
        keyb, next_flag = "", ""
        earliest_seen: tuple[str, str] | None = None
        latest_seen: tuple[str, str] | None = None
        # KIS 의 표기로 보내고(BRK.B → BRK/B), 계보는 보낸 표기를 남긴다 — 행은 마스터 id(`symbol`)다.
        sent = kis_symbol(symbol)
        for _ in range(US_MAX_PAGES):
            params = {
                "AUTH": "",
                "EXCD": excd,
                "SYMB": sent,
                "NMIN": "1",
                "PINC": "1",
                "NEXT": next_flag,
                "NREC": str(PAGE_ROWS),
                "FILL": "",
                "KEYB": keyb,
            }
            payload = self._get(US_PATH, US_TR, params, f"itemchartprice-minute:{excd}:{sent}:{keyb or 'latest'}")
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
            page_newest = max((as_text(r["xymd"]), as_text(r["xhms"])) for r in rows)
            latest_seen = page_newest if latest_seen is None else max(latest_seen, page_newest)
            if earliest_seen is not None and page_oldest >= earliest_seen:
                break  # 커서가 나아가지 않는다
            earliest_seen = page_oldest
            if page_oldest[0] < oldest:
                break  # 가장 이른 날의 장전까지 받았다
            anchor = datetime.strptime(page_oldest[0] + page_oldest[1], "%Y%m%d%H%M%S") - timedelta(minutes=1)
            keyb, next_flag = anchor.strftime("%Y%m%d%H%M%S"), "1"
        last_fetch = max((payload.fetched_at_ns for payload in pages), default=None)
        out: dict[date, MinuteDay] = {}
        for ymd, day in wanted.items():
            result = MinuteDay()
            # 그날 개장 전 봉(또는 앞 날)을 봤으면 정규장 전체가 받은 범위 안이다.
            result.complete = earliest_seen is not None and (
                earliest_seen[0] < ymd or (earliest_seen[0] == ymd and earliest_seen[1] < US_REGULAR_OPEN)
            )
            if not result.complete:
                result.incomplete_reason = "SOURCE_EMPTY" if earliest_seen is None else "NOT_REACHED_OPEN"
            # 장전 = 앞 날짜에 닿았다 · 장후 = 뒤 날짜를 봤거나 그날 20:00 이후에 받았다.
            result.extended_complete = (
                result.complete
                and earliest_seen is not None
                and earliest_seen[0] < ymd
                and latest_seen is not None
                and (latest_seen[0] > ymd or (last_fetch is not None and last_fetch >= _ns(day, EXTENDED_END, US_TZ)))
            )
            used: set[str] = set()
            if result.complete:
                records, sessions, payloads = [], [], []
                for (row_ymd, hms), (row, payload) in sorted(rows_by_key.items()):
                    if row_ymd != ymd:
                        continue
                    where = f"{excd}:{symbol} {ymd} {hms}"
                    if not hms.isdigit():
                        result.dropped.append(f"{where}: 시각 라벨이 숫자가 아니다")
                        continue
                    session = session_of("US", hms, closes[ymd])
                    if session is None:
                        result.dropped.append(f"{where}: 장 밖(04:00~20:00 ET 밖)")
                        continue
                    if session != SESSION_REGULAR and not result.extended_complete:
                        continue
                    sessions.append(session)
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
                for index in _assemble(
                    result, records, sessions, symbol=symbol, market="US", source_id=US_SOURCE, cumulative=False,
                    keep_regular=True, keep_extended=result.extended_complete,
                ):
                    used.add(payloads[index].sha256)
            result.lineage = [
                source_revision(US_SOURCE, day.isoformat(), payload) for payload in pages if payload.sha256 in used
            ]
            out[day] = result
        return out


__all__ = [
    "KR_CLOSE",
    "KR_SOURCE",
    "PROVIDER_VERSION",
    "SESSION_AFTER",
    "SESSION_PRE",
    "SESSION_REGULAR",
    "TIMEFRAME",
    "US_EARLY_CLOSE",
    "US_REGULAR_CLOSE",
    "US_SOURCE",
    "KisMinuteHistory",
    "MinuteDay",
    "session_of",
]
