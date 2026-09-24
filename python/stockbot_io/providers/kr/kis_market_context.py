"""KIS 국내 시장 맥락 provider — 시장 범위 feature(`MKT:KR`)를 모은다(`plan/DAT.md` DAT-22).

네 묶음(`--set`)이고 묶음마다 부르는 TR 과 시각 규칙이 다르다. TR·필드는 2026-09-24 실호출로
확인한 것만 쓴다(시세 키, `scratchpad` 실측 — 경로·파라미터는 KIS 공식 예제 저장소
`koreainvestment/open-trading-api` `examples_llm` 과 같다):

* ``intraday`` — 거래일 장중(연속매매 · 종가 단일가, 09:01~15:40 KST — 09:00 정각 응답에는 전 거래일 값이 남아 있을
  수 있다는 가설로 한 분 뒤부터)에만 부른다. 업종 현재지수
  `FHPUP02100000` 의 KOSPI(0001)·KOSDAQ(1001) 상승·하락·보합·상한·하한 종목 수와 현재 지수, VKOSPI(0503)
  현재값, 지수마다 KIS 전일 대비율(``bstp_nmix_prdy_ctrt`` — 부호 포함 %, 계산하지 않고 옮긴다), 국고채 10년
  ETF(148070 KIWOOM 국고채10년) 현재가 `FHKST01010100`. ``ts_ns`` = 응답 수신 시각
  (응답에 시각 필드가 없다). VKOSPI 현재값이 장중에 얼마나 자주 바뀌는지는 미확인이다(DAT-22) — 받은 값을
  그대로 싣는다.
* ``daily`` — 업종 일별 `FHPUP02120000`(VKOSPI 0503 · KOSPI 0001 · KOSDAQ 1001)과 ETF 일별
  `FHKST03010100`(148070)의 종가(지수는 그날 KIS 전일 대비율도). 한 번에 100거래일이 오고 ``history_sessions`` 만큼 날짜를 거슬러 이어
  받는다. **요청일보다 앞선 거래일만** 쓴다 — 장중 호출의 당일 행은 확정 종가가 아니다(같은 키에 값이
  바뀌면 lake 가 거부한다). ``ts_ns`` = 그 거래일 정규장 개장(봉 라벨 규칙과 같다), 값 = 그날 종가.
* ``rates`` — 금리 종합 `FHPST07020000`(분류 "0" = 국내 — "1" 로 부르면 국내 앞 행들의 칸이 밀려 온다, 2026-09-24
  실측)의 국고채 3년 · 회사채 AA- 3년 · 회사채 BBB- 3년 금리(%)를 그 금리 날짜(요청일 이전만)의 행으로 — 정크본드
  수요(BBB- 빼기 AA- 금리차)의 원자료, 코드마다 이름을 대조하고 0 이하는 값으로 받지 않는다. KIS 는 현재값만 주므로
  과거는 매일 쌓이고 빠진 날은 다시 받을 수 없다. 한 실행 안의 묶음은 하나가 실패하면 모두 실패하므로 ``daily`` 와 떼어
  따로 부른다(금리 조회 실패가 종가를 막지 않게, 종가 실패가 그날 금리를 잃게 하지 않게).
* ``preopen`` — 예상체결 지수 `FHKUP11750000` 의 KOSPI·KOSDAQ 예상 등락률·예상 상승/보합/하락 종목 수.
  거래일 장전 동시호가(08:30~09:00 KST) 안에서만 행을 만든다. ``ts_ns`` = 응답 수신 시각.

``intraday``·``preopen`` 은 먼저 KIS 휴장일 조회 `CTCA0903R`(``opnd_yn`` = 개장일)로 요청일이 거래일인지
묻고, 휴장일이거나 창 밖이면 시세 TR 을 부르지 않고 사유만 남긴다 — 휴장일·장 마감 뒤 응답에는 직전 값이
그대로 남아 있어, 지금 시각으로 찍으면 지난 값을 새 관측으로 위장하게 된다. 조회가 요청일을 답하지 못하면
모름이고 휴장으로 접지 않는다(정규화 오류 = job 종료코드 2). 답은 ``kr_mkt_open_day`` 행(1 개장 · 0 휴장,
``ts_ns`` = 그 날짜 00:00 KST)으로도 남긴다 — 표면이 장 마감·휴장 중의 마지막 값을 "지연"이 아니라 "마감"으로
읽는 근거이고, 러너도 같은 사실을 읽는다.

판단 권한 0: 임계·해석·합성 점수는 여기서 만들지 않는다(공포·탐욕 합성 = `stockbot_io.derive.kr_fear_greed`).
"""

from __future__ import annotations

import time
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from typing import Any

import stockcore

from ...normalize.bars import NormalizeError, session_open_ns
from ...normalize.features import NormalizedFeatures, count_of, feature_row, finite_of
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from ..kis import KisQuoteClient

PROVIDER_ID = "kis_quote"
PROVIDER_VERSION = "1.2.0"
MARKET = "KR"
SETS = ("intraday", "daily", "preopen", "rates")

HOLIDAY = ("/uapi/domestic-stock/v1/quotations/chk-holiday", "CTCA0903R")
INDEX_PRICE = ("/uapi/domestic-stock/v1/quotations/inquire-index-price", "FHPUP02100000")
INDEX_DAILY = ("/uapi/domestic-stock/v1/quotations/inquire-index-daily-price", "FHPUP02120000")
EXPECTED_INDEX = ("/uapi/domestic-stock/v1/quotations/exp-total-index", "FHKUP11750000")
STOCK_PRICE = ("/uapi/domestic-stock/v1/quotations/inquire-price", "FHKST01010100")
STOCK_DAILY = ("/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice", "FHKST03010100")
RATES = ("/uapi/domestic-stock/v1/quotations/comp-interest", "FHPST07020000")
RATE_PARAMS = {
    "FID_COND_MRKT_DIV_CODE": "I",
    "FID_COND_SCR_DIV_CODE": "20702",
    "FID_DIV_CLS_CODE": "0",
    "FID_DIV_CLS_CODE1": "",
}
#: 금리 코드 → (feature id, 이름에 있어야 할 글자). 코드가 다른 금리를 가리키게 되면 이름 대조가 거부한다.
RATE_CODES = {
    "Y0101": ("kr_rate_ktb_3y", "국고채 3년"),
    "Y0102": ("kr_rate_corp_aa_3y", "AA-"),
    "Y0103": ("kr_rate_corp_bbb_3y", "BBB-"),
}

#: 시장 폭을 모으는 보드(업종코드 → feature id 안의 이름).
BREADTH_BOARDS = {"0001": "kospi", "1001": "kosdaq"}
#: 장중 현재값을 싣는 지수(업종코드 → feature id). 폭 보드 둘은 같은 응답에서 나온다.
LIVE_INDICES = {
    "0001": "kr_mkt_kospi_last",
    "1001": "kr_mkt_kosdaq_last",
    "0503": "kr_mkt_vkospi_last",
}
#: 일봉(종가)을 모으는 지수(업종코드 → feature id). 값 = 그 거래일 종가 수준.
DAILY_INDICES = {
    "0503": "kr_mkt_vkospi",
    "0001": "kr_mkt_kospi",
    "1001": "kr_mkt_kosdaq",
}
#: 안전자산 수요(주식 대 채권 20거래일 수익률 차)의 채권 쪽 — KIWOOM 국고채10년 ETF.
KTB_ETF = "148070"
KTB_ETF_LAST = "kr_mkt_ktb10y_etf_last"
KTB_ETF_DAILY = "kr_mkt_ktb10y_etf"
#: 요청일이 거래일인가(KIS 휴장일 조회 ``opnd_yn``) — 1 개장 · 0 휴장.
OPEN_DAY = "kr_mkt_open_day"
#: 폭 필드 → feature id 꼬리.
BREADTH_FIELDS = {
    "ascn_issu_cnt": "adv",
    "down_issu_cnt": "dec",
    "stnr_issu_cnt": "unch",
    "uplm_issu_cnt": "limit_up",
    "lslm_issu_cnt": "limit_down",
}
EXPECTED_FIELDS = {"ascn_issu_cnt": "adv", "stnr_issu_cnt": "unch", "down_issu_cnt": "dec"}

KST = timezone(timedelta(hours=9))
#: 장중 값을 받는 국면(`stockcore.kr_session_phase` 코드 — 09:00~15:20 연속매매 · 15:20~15:40 종가 단일가).
INTRADAY_PHASES = frozenset({"continuous", "closing"})
#: 장중 첫 수신 분(KST) — 09:00 정각 응답에는 전 거래일 값이 남아 있을 수 있어(가설, 첫 장 실측 대상) 한 분 뒤부터.
INTRADAY_FROM = (9, 1)
#: 장전 예상체결 창(KST, 시작 포함 · 끝 제외).
PREOPEN_WINDOW = ((8, 30), (9, 0))
#: 일봉 한 번에 오는 행 수(실측) — 이보다 적게 오면 더 거슬러 갈 것이 없다.
DAILY_PAGE = 100
DEFAULT_HISTORY_SESSIONS = DAILY_PAGE
MAX_HISTORY_SESSIONS = 1_000


class KisMarketContextProvider:
    """`ProviderAdapter` 구현 — 한 묶음(`feature_set`)씩."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: KisQuoteClient,
        *,
        feature_set: str,
        now_ns: Callable[[], int] = time.time_ns,
        history_sessions: int = DEFAULT_HISTORY_SESSIONS,
    ) -> None:
        if feature_set not in SETS:
            raise ProviderError(f"모르는 묶음: {feature_set!r} (가능: {', '.join(SETS)})")
        if not 1 <= history_sessions <= MAX_HISTORY_SESSIONS:
            raise ProviderError(
                f"history_sessions 는 1~{MAX_HISTORY_SESSIONS} 이어야 한다: {history_sessions}"
            )
        self._client = client
        self._set = feature_set
        self._now_ns = now_ns
        self._history = history_sessions

    # ── fetch ──────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != MARKET:
            raise ProviderError(
                f"{PROVIDER_ID} 시장 맥락은 {MARKET} 만 다룬다 (요청: {request.market})"
            )
        ymd = request.date_iso.replace("-", "")
        if len(ymd) != 8 or not ymd.isdigit():
            raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {request.date_iso}")
        payloads: list[RawPayload] = []
        if self._set in ("intraday", "preopen"):
            holiday = self._call(
                HOLIDAY, ymd, {"BASS_DT": ymd, "CTX_AREA_NK": "", "CTX_AREA_FK": ""}
            )
            payloads.append(holiday)
            open_day = open_day_of(holiday.body, ymd)
            # 휴장·모름·창 밖이면 시세를 부르지 않는다 — 정규화가 같은 원문으로 사유를 다시 만든다.
            if open_day is not True or not self._inside(int(self._now_ns()), request.date_iso):
                return RawBatch(self.provider_id, self.version, request, tuple(payloads))
        if self._set == "intraday":
            for code in BREADTH_BOARDS:
                payloads.append(
                    self._call(
                        INDEX_PRICE, code, {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": code}
                    )
                )
            payloads.append(
                self._call(
                    INDEX_PRICE, "0503", {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "0503"}
                )
            )
            payloads.append(
                self._call(
                    STOCK_PRICE, KTB_ETF, {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": KTB_ETF}
                )
            )
        elif self._set == "daily":
            for code in DAILY_INDICES:
                payloads.extend(self._index_pages(code, ymd))
            payloads.extend(self._etf_pages(ymd))
        elif self._set == "rates":
            payloads.append(self._call(RATES, "domestic", dict(RATE_PARAMS)))
        else:
            payloads.append(
                self._call(
                    EXPECTED_INDEX,
                    "0000",
                    {
                        "FID_MRKT_CLS_CODE": "0",
                        "FID_COND_MRKT_DIV_CODE": "U",
                        "FID_COND_SCR_DIV_CODE": "11175",
                        "FID_INPUT_ISCD": "0000",
                        "FID_MKOP_CLS_CODE": "1",
                    },
                )
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _call(self, target: tuple[str, str], label: str, params: dict[str, str]) -> RawPayload:
        path, tr_id = target
        body = self._client.get(path, tr_id, params)
        return RawPayload(
            endpoint=f"{tr_id}:{label}",
            params=params,
            body=body,
            sha256=payload_sha256(body),
            fetched_at_ns=int(self._now_ns()),
        )

    def _inside(self, at_ns: int, date_iso: str) -> bool:
        if self._set == "intraday":
            return in_intraday(at_ns, date_iso)
        return in_preopen(at_ns, date_iso)

    def _index_pages(self, code: str, ymd: str) -> list[RawPayload]:
        """업종 일별을 ``history_sessions`` 만큼 거슬러 받는다(요청일 행은 쓰지 않으므로 한 행 더)."""
        pages: list[RawPayload] = []
        cursor, got = ymd, 0
        while got < self._history + 1:
            payload = self._call(
                INDEX_DAILY,
                f"{code}:{cursor}",
                {
                    "FID_PERIOD_DIV_CODE": "D",
                    "FID_COND_MRKT_DIV_CODE": "U",
                    "FID_INPUT_ISCD": code,
                    "FID_INPUT_DATE_1": cursor,
                },
            )
            pages.append(payload)
            step = _next_page(payload.body, "stck_bsop_date")
            if step is None:
                break
            got += step[0]
            cursor = step[1]
        return pages

    def _etf_pages(self, ymd: str) -> list[RawPayload]:
        """ETF 일별 — 기간 끝을 거슬러 옮기며 받는다(한 번에 기간 안 최근 100행)."""
        pages: list[RawPayload] = []
        start = (_day(ymd) - timedelta(days=2 * self._history + 30)).strftime("%Y%m%d")
        cursor, got = ymd, 0
        while got < self._history + 1 and cursor >= start:
            payload = self._call(
                STOCK_DAILY,
                f"{KTB_ETF}:{cursor}",
                {
                    "FID_COND_MRKT_DIV_CODE": "J",
                    "FID_INPUT_ISCD": KTB_ETF,
                    "FID_INPUT_DATE_1": start,
                    "FID_INPUT_DATE_2": cursor,
                    "FID_PERIOD_DIV_CODE": "D",
                    "FID_ORG_ADJ_PRC": "0",
                },
            )
            pages.append(payload)
            step = _next_page(payload.body, "stck_bsop_date")
            if step is None:
                break
            got += step[0]
            cursor = step[1]
        return pages

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        date_iso = raw.request.date_iso
        ymd = date_iso.replace("-", "")
        daily: dict[str, dict[str, tuple[Decimal, Decimal | None, int]]] = {}
        open_day: bool | None = None
        for payload in raw.payloads:
            tr_id, _, rest = payload.endpoint.partition(":")
            code = rest.partition(":")[0]
            if tr_id == HOLIDAY[1]:
                open_day = open_day_of(payload.body, ymd)
                if open_day is None:
                    raise NormalizeError(
                        f"{payload.endpoint}: 휴장일 조회에 {ymd} 행이 없다 — 거래일인지 모른다"
                    )
                report.rows.append(
                    feature_row(
                        MARKET,
                        OPEN_DAY,
                        _day_start_ns(date_iso),
                        payload.fetched_at_ns,
                        kind="QTY",
                        raw=1 if open_day else 0,
                        scale=0,
                    )
                )
                if not open_day:
                    report.skipped.append(
                        f"{date_iso} 휴장(KIS 휴장일 조회 opnd_yn=N) — {self._set} 값을 만들지 않음"
                    )
                elif not self._inside(payload.fetched_at_ns, date_iso):
                    report.skipped.append(_window_reason(self._set, payload.fetched_at_ns))
                continue
            if tr_id in (INDEX_PRICE[1], STOCK_PRICE[1], EXPECTED_INDEX[1]):
                # 창 판정의 근거(휴장일 조회)가 원문에 있어야 한다 — 없으면 값의 시각을 믿을 수 없다.
                if open_day is not True:
                    raise NormalizeError(f"{payload.endpoint}: 휴장일 조회 없이 온 장중 응답")
                if not self._inside(payload.fetched_at_ns, date_iso):
                    report.skipped.append(
                        f"{payload.endpoint}: {_window_reason(self._set, payload.fetched_at_ns)}"
                    )
                    continue
            if tr_id == INDEX_PRICE[1]:
                _index_now(payload, code, report)
            elif tr_id == STOCK_PRICE[1]:
                _etf_now(payload, report)
            elif tr_id == INDEX_DAILY[1]:
                _collect_daily(
                    payload,
                    DAILY_INDICES[code],
                    "bstp_nmix_prpr",
                    ymd,
                    daily,
                    "bstp_nmix_prdy_ctrt",
                )
            elif tr_id == STOCK_DAILY[1]:
                _collect_daily(payload, KTB_ETF_DAILY, "stck_clpr", ymd, daily)
            elif tr_id == RATES[1]:
                _rates(payload, ymd, report)
            elif tr_id == EXPECTED_INDEX[1]:
                _expected(payload, report)
            else:  # fetch 가 만든 endpoint 만 온다 — 다른 값은 원문 손상이다
                raise NormalizeError(f"모르는 응답: {payload.endpoint}")
        _daily_rows(daily, date_iso, report)
        report.rows.sort(key=lambda row: (row["feature_id"], row["ts_ns"]))
        return report


# ── 시각 판정 ────────────────────────────────────────────────────────────────


def open_day_of(body: dict[str, Any], ymd: str) -> bool | None:
    """휴장일 조회(`CTCA0903R`) 원문 → 그 날짜가 개장일인가. 답이 없으면 None(모름).

    개장 여부의 권위 필드는 ``opnd_yn`` 이다 — ``tr_day_yn`` 은 주말에도 "Y" 다(레거시 실측과 같다).
    """
    rows = body.get("output")
    if not isinstance(rows, list):
        return None
    for row in rows:
        if isinstance(row, dict) and str(row.get("bass_dt") or "").strip() == ymd:
            flag = str(row.get("opnd_yn") or "").strip()
            if flag in ("Y", "N"):
                return flag == "Y"
            return None
    return None


def _day_start_ns(date_iso: str) -> int:
    """그 날짜 00:00 KST(UTC ns) — 날짜 전체를 가리키는 값의 순간."""
    day = datetime.strptime(date_iso, "%Y-%m-%d")
    return int(day.replace(tzinfo=KST).timestamp()) * 1_000_000_000


def _local(at_ns: int) -> datetime:
    return datetime.fromtimestamp(at_ns / 1_000_000_000, UTC).astimezone(KST)


def in_intraday(at_ns: int, date_iso: str) -> bool:
    """거래일 ``date_iso`` 의 장중(연속매매·종가 단일가)인가. 개장일 판정은 호출자가 먼저 했다."""
    local = _local(at_ns)
    if local.date().isoformat() != date_iso or (local.hour, local.minute) < INTRADAY_FROM:
        return False
    return stockcore.kr_session_phase(local.hour, local.minute, True) in INTRADAY_PHASES


def in_preopen(at_ns: int, date_iso: str) -> bool:
    local = _local(at_ns)
    if local.date().isoformat() != date_iso:
        return False
    return PREOPEN_WINDOW[0] <= (local.hour, local.minute) < PREOPEN_WINDOW[1]


def _window_reason(feature_set: str, at_ns: int) -> str:
    stamp = _local(at_ns).strftime("%m-%d %H:%M")
    if feature_set == "intraday":
        return f"장중 창(09:01~15:40 KST) 밖 수신 {stamp} — 지난 장중 값을 지금 관측으로 찍지 않음"
    return f"장전 예상 창(08:30~09:00 KST) 밖 수신 {stamp} — 지난 예상값을 지금 관측으로 찍지 않음"


# ── 원문 → 행 ────────────────────────────────────────────────────────────────


def _output(body: dict[str, Any], key: str, where: str) -> Any:
    if key not in body:
        raise NormalizeError(f"{where}: {key} 없음")
    return body[key]


def _index_now(payload: RawPayload, code: str, report: NormalizedFeatures) -> None:
    where = payload.endpoint
    row = _output(payload.body, "output", where)
    if not isinstance(row, dict):
        raise NormalizeError(f"{where}: output 이 객체가 아니다")
    at = payload.fetched_at_ns
    level = finite_of(row.get("bstp_nmix_prpr"), f"{where} bstp_nmix_prpr")
    change = finite_of(row.get("bstp_nmix_prdy_ctrt"), f"{where} bstp_nmix_prdy_ctrt")
    report.rows.append(
        feature_row(MARKET, LIVE_INDICES[code], at, at, kind="STAT", value=float(level))
    )
    report.rows.append(
        feature_row(
            MARKET, f"{LIVE_INDICES[code]}_change_pct", at, at, kind="RATIO", value=float(change)
        )
    )
    board = BREADTH_BOARDS.get(code)
    if board is None:
        return
    counts = {
        tail: count_of(row.get(name), f"{where} {name}") for name, tail in BREADTH_FIELDS.items()
    }
    for tail, count in counts.items():
        report.rows.append(
            feature_row(
                MARKET, f"kr_breadth_{board}_{tail}", at, at, kind="QTY", raw=count, scale=0
            )
        )
    moving = counts["adv"] + counts["dec"]
    ratio_id = f"kr_breadth_{board}_adv_ratio"
    if moving:
        report.rows.append(
            feature_row(
                MARKET,
                ratio_id,
                at,
                at,
                kind="RATIO",
                value=counts["adv"] / moving,
                sample_n=moving,
            )
        )
    else:
        report.rows.append(feature_row(MARKET, ratio_id, at, at, kind="RATIO"))
        report.skipped.append(f"{ratio_id}: 상승+하락 종목 0 — 비율 값 없음(MISSING 행)")


def _etf_now(payload: RawPayload, report: NormalizedFeatures) -> None:
    where = payload.endpoint
    row = _output(payload.body, "output", where)
    if not isinstance(row, dict):
        raise NormalizeError(f"{where}: output 이 객체가 아니다")
    price = count_of(row.get("stck_prpr"), f"{where} stck_prpr")
    if price == 0:
        raise NormalizeError(f"{where}: 현재가 0 — 값이 아니다")
    at = payload.fetched_at_ns
    report.rows.append(feature_row(MARKET, KTB_ETF_LAST, at, at, kind="PRICE", raw=price, scale=0))


def _day(ymd: str) -> date:
    return datetime.strptime(ymd, "%Y%m%d").date()


def _next_page(body: dict[str, Any], date_key: str) -> tuple[int, str] | None:
    """한 페이지의 (행 수, 다음 페이지 끝 날짜). 더 받을 것이 없으면 None."""
    rows = body.get("output2")
    if not isinstance(rows, list) or len(rows) < DAILY_PAGE:
        return None
    days = [str(row.get(date_key) or "").strip() for row in rows if isinstance(row, dict)]
    days = [d for d in days if len(d) == 8 and d.isdigit()]
    if len(days) != len(rows):
        return None  # 날짜가 깨진 행 — 정규화가 위치와 함께 거부한다
    return len(rows), (_day(min(days)) - timedelta(days=1)).strftime("%Y%m%d")


def _collect_daily(
    payload: RawPayload,
    feature_id: str,
    close_key: str,
    cutoff: str,
    daily: dict[str, dict[str, tuple[Decimal, Decimal | None, int]]],
    change_key: str | None = None,
) -> None:
    """페이지들의 종가(와 ``change_key`` 가 있으면 그날 전일 대비율)를 feature 별로 모은다. 같은 날짜가 두 번
    오면 값이 같아야 한다."""
    where = payload.endpoint
    rows = _output(payload.body, "output2", where)
    if not isinstance(rows, list):
        raise NormalizeError(f"{where}: output2 가 목록이 아니다")
    seen = daily.setdefault(feature_id, {})
    for index, row in enumerate(rows):
        if not isinstance(row, dict):
            raise NormalizeError(f"{where}[{index}]: 행이 객체가 아니다")
        if not row:
            continue  # 기간 끝의 빈 행(KIS 는 남는 칸을 빈 객체로 채운다)
        ymd = str(row.get("stck_bsop_date") or "").strip()
        if len(ymd) != 8 or not ymd.isdigit():
            raise NormalizeError(f"{where}[{index}]: stck_bsop_date={ymd!r}")
        if ymd >= cutoff:
            continue  # 요청일(장중일 수 있음)의 행은 확정 종가가 아니다
        close = finite_of(row.get(close_key), f"{where}[{index}] {close_key}")
        change = (
            None
            if change_key is None
            else finite_of(row.get(change_key), f"{where}[{index}] {change_key}")
        )
        first = seen.get(ymd)
        if first is not None and first[:2] != (close, change):
            raise NormalizeError(f"{where}[{index}]: {ymd} 종가가 페이지마다 다르다")
        if first is None:
            seen[ymd] = (close, change, payload.fetched_at_ns)


def _daily_rows(
    daily: dict[str, dict[str, tuple[Decimal, Decimal | None, int]]],
    date_iso: str,
    report: NormalizedFeatures,
) -> None:
    for feature_id, by_day in sorted(daily.items()):
        if not by_day:
            report.skipped.append(f"{feature_id}: 요청일 {date_iso} 이전 거래일 행 0")
            continue
        for ymd, (close, change, received) in sorted(by_day.items()):
            day_iso = f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:]}"
            at = session_open_ns(MARKET, day_iso)
            if feature_id == KTB_ETF_DAILY:
                if close != close.to_integral_value() or close <= 0:
                    raise NormalizeError(
                        f"{feature_id} {ymd}: 원 단위 양의 정수가 아니다 ({close})"
                    )
                report.rows.append(
                    feature_row(
                        MARKET, feature_id, at, received, kind="PRICE", raw=int(close), scale=0
                    )
                )
            else:
                report.rows.append(
                    feature_row(MARKET, feature_id, at, received, kind="STAT", value=float(close))
                )
            if change is not None:
                report.rows.append(
                    feature_row(
                        MARKET,
                        f"{feature_id}_change_pct",
                        at,
                        received,
                        kind="RATIO",
                        value=float(change),
                    )
                )


def _rates(payload: RawPayload, cutoff: str, report: NormalizedFeatures) -> None:
    """금리 종합 → 코드별 그 금리 날짜의 행. 요청일(장중일 수 있음) 이후 날짜는 확정 금리가 아니라 쓰지 않는다."""
    where = payload.endpoint
    rows = _output(payload.body, "output2", where)
    if not isinstance(rows, list):
        raise NormalizeError(f"{where}: output2 가 목록이 아니다")
    by_code = {
        str(row.get("bcdt_code") or "").strip(): row for row in rows if isinstance(row, dict)
    }
    for code, (feature_id, label) in RATE_CODES.items():
        row = by_code.get(code)
        if row is None:
            report.skipped.append(f"{where}: 금리 {code}({label}) 행 없음")
            continue
        name = str(row.get("hts_kor_isnm") or "")
        if label not in name:
            raise NormalizeError(
                f"{where}: {code} 이름 {name!r} 에 {label!r} 가 없다 — 칸이 밀렸거나 코드가 바뀌었다"
            )
        ymd = str(row.get("stck_bsop_date") or "").strip()
        if len(ymd) != 8 or not ymd.isdigit():
            raise NormalizeError(f"{where}: {code} stck_bsop_date={ymd!r}")
        if ymd >= cutoff:
            report.skipped.append(
                f"{feature_id}: 금리 날짜 {ymd} 가 요청일 이후 — 확정 금리가 아니라 쓰지 않음"
            )
            continue
        rate = finite_of(row.get("bond_mnrt_prpr"), f"{where} {code} bond_mnrt_prpr")
        if rate <= 0:
            report.skipped.append(f"{feature_id}: 금리 {rate} — 0 이하는 값으로 받지 않음")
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


def _expected(payload: RawPayload, report: NormalizedFeatures) -> None:
    where = payload.endpoint
    at = payload.fetched_at_ns
    rows = _output(payload.body, "output2", where)
    if not isinstance(rows, list):
        raise NormalizeError(f"{where}: output2 가 목록이 아니다")
    boards = {
        str(row.get("bstp_cls_code") or "").strip(): row for row in rows if isinstance(row, dict)
    }
    for code, board in BREADTH_BOARDS.items():
        row = boards.get(code)
        if row is None:
            report.skipped.append(f"{where}: 업종 {code}({board}) 행 없음")
            continue
        change = finite_of(row.get("bstp_nmix_prdy_ctrt"), f"{where} {code} bstp_nmix_prdy_ctrt")
        report.rows.append(
            feature_row(
                MARKET,
                f"kr_preopen_{board}_exp_change_pct",
                at,
                at,
                kind="RATIO",
                value=float(change),
            )
        )
        for name, tail in EXPECTED_FIELDS.items():
            count = count_of(row.get(name), f"{where} {code} {name}")
            report.rows.append(
                feature_row(
                    MARKET, f"kr_preopen_{board}_exp_{tail}", at, at, kind="QTY", raw=count, scale=0
                )
            )


__all__ = [
    "BREADTH_BOARDS",
    "DAILY_INDICES",
    "DEFAULT_HISTORY_SESSIONS",
    "KTB_ETF",
    "KTB_ETF_DAILY",
    "KTB_ETF_LAST",
    "LIVE_INDICES",
    "MARKET",
    "MAX_HISTORY_SESSIONS",
    "OPEN_DAY",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "RATE_CODES",
    "SETS",
    "KisMarketContextProvider",
    "in_intraday",
    "in_preopen",
    "open_day_of",
]
