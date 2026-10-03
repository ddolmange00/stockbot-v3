"""KIS 시세 키의 관측 전용 시장 범위 계열 — 지금 쓰지 않던 TR 을 lake `features` 에 쌓는다(`plan/DAT.md` DAT-24).

매매 가중 0: 이 모듈의 행을 읽는 판단 경로는 없다(관측·연구·데스크 표시용). 시장 범위(``MKT:KR`` · ``MKT:US``)만
다룬다 — 종목 범위 행은 canonical id(symbol master)와 `features` 종목 파티션 규칙이 생긴 뒤의 일이다(DAT-24 보고).

묶음(`--set`)과 TR — 경로·파라미터는 KIS 공식 `examples_llm` 사본과 같다. **응답 필드 이름은 실호출 전이다**: 그래서
필드를 골라 뜻을 붙이지 않고, 응답 행의 **수치 칸을 전부** 원문 필드 이름 그대로 feature 로 옮긴다
(``<접두>_<KIS 필드>`` · ``STAT`` · 원문 단위). 날짜·시각·이름·코드·Y/N 칸은 값이 아니라 싣지 않는다.

| 묶음 | 시장 | TR | 계열 | 접두 |
|---|---|---|---|---|
| ``program_daily`` | KR | ``FHPPG04600001`` 프로그램매매 종합현황(일별) | 코스피 ``K`` · 코스닥 ``Q`` | ``kr_pgm_kospi_`` · ``kr_pgm_kosdaq_`` |
| ``market_funds`` | KR | ``FHKST649100C0`` 국내 증시자금 종합(금융투자협회 자료, 단위 억원 — 예제 문서) | 하나 | ``kr_fund_`` |
| ``futures_daily`` | KR | ``FHKIF03020100`` 지수선물 기간별(일) | ``--futures-code`` 가 준 종목(기본 없음) | ``kr_fut_<코드>_`` |
| ``fx_daily`` | KR | ``FHKST03030100`` 해외 지수·환율 기간별(일, ``X`` 환율) | 기본 ``FX@KRW`` | ``kr_fx_<코드>_`` |
| ``overseas_index`` | US | ``FHKST03030100`` (``N`` 해외지수) | 기본 ``.DJI`` · ``COMP`` · ``SPX`` | ``us_idx_<코드>_`` |

기본 코드(해외지수·환율)는 KIS 해외 마스터의 표기로 보이는 값이고 실호출 전이다 — 틀린 코드는 그 계열만 실패 사유로
남고 다른 계열은 계속한다.

시각: ``ts_ns`` = 그 행 날짜의 정규장 개장(그 시장 달력 — 일봉 라벨 규칙, 개장일이 아니면 행을 만들지 않고 센다),
``available_at_ns`` = 응답 수신 시각(``features.v1`` 의 한 시계 — 원천이 발행 시각을 주지 않는다). 그 날짜의 정규장
완료 + ``SETTLE_MARGIN`` (KR 3시간 · US 2시간)이 수신보다 앞선 행만 쓴다 — 그 전의 당일 행은 확정치가 아닐 수 있고,
``features.v1`` 은 첫 수신이 서므로 잠정치를 받으면 고칠 수 없다. 이력형(날짜 인자)이라 매일 최근 몇 거래일을 다시
받고, 처음 채움은 ``history_sessions`` 를 크게 준다(기간 끝을 거슬러 옮기며 이어 받는다).

없는 값: 수치 칸이 그 행에서 비었거나("" · "-") 수가 아니면 값 없는(MISSING) 행 + 사유 — 0 으로 메우지 않는다.
같은 날짜가 두 페이지에서 다른 값으로 오면 첫 값을 쓰고 사유를 남긴다. 2^53 을 넘는 정수는 float 로 정확히 옮길 수
없어 DEGRADED.

호출 예산: 한 실행의 호출 상한(``max_calls``) — 넘으면 남은 계열을 부르지 않고 사유를 남긴다. 호출 간격·초당 한도
(EGW00201) 재시도·토큰 캐시는 :class:`~stockbot_io.providers.kis.KisQuoteClient` 몫이고, 이 묶음을 부르는 job 은
러너와 같은 앱키를 나눠 쓰므로 간격을 넓혀 만든다(`ingest_market_context` ``KIS_OBSERVE_MIN_INTERVAL_S``).
"""

from __future__ import annotations

import re
import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal, InvalidOperation
from typing import Any
from zoneinfo import ZoneInfo

from ..normalize.bars import NormalizeError, session_close_ns, session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row
from .base import ProviderError, RawBatch, RawPayload, RawRequest, as_text, payload_sha256
from .kis import KisQuoteClient

PROVIDER_ID = "kis_observe"
PROVIDER_VERSION = "1.0.0"
SETS = ("program_daily", "market_funds", "futures_daily", "fx_daily", "overseas_index")
SET_MARKET = {
    "program_daily": "KR",
    "market_funds": "KR",
    "futures_daily": "KR",
    "fx_daily": "KR",
    "overseas_index": "US",
}
#: 실행일(그 시장 현지 날짜)을 정하는 시간대.
ZONES = {"KR": timezone(timedelta(hours=9)), "US": ZoneInfo("America/New_York")}


def local_date_iso(market: str, at_ns: int) -> str:
    """``at_ns`` 의 그 시장 현지 날짜 — 요청 기간의 끝(확정 여부는 행마다 `SETTLE_MARGIN` 으로 본다)."""
    return datetime.fromtimestamp(at_ns / 1_000_000_000, ZONES[market]).date().isoformat()


#: 러너가 같은 시세 키로 시세를 받는 창(현지 벽시계, 평일) — 관측 수집은 이 창 밖에서만 돈다. 휴장일을
#: 따로 보지 않는다(보수적으로 막는다 — 휴장일에 돌리려면 job 의 ``--allow-market-hours``).
RUNNER_WINDOWS = {"KR": ((8, 30), (15, 45)), "US": ((9, 25), (16, 5))}


def runner_window(at_ns: int) -> str | None:
    """``at_ns`` 가 어느 시장의 러너 창 안이면 그 사유, 아니면 None."""
    for market, (start, end) in RUNNER_WINDOWS.items():
        local = datetime.fromtimestamp(at_ns / 1_000_000_000, ZONES[market])
        if local.weekday() < 5 and start <= (local.hour, local.minute) < end:
            return (
                f"{market} 정규장 창({start[0]:02d}:{start[1]:02d}~{end[0]:02d}:{end[1]:02d} 현지) 안 — "
                "러너와 같은 시세 키의 초당 예산을 나눠 쓰므로 관측 수집을 하지 않는다"
            )
    return None


PROGRAM_DAILY = ("/uapi/domestic-stock/v1/quotations/comp-program-trade-daily", "FHPPG04600001")
MARKET_FUNDS = ("/uapi/domestic-stock/v1/quotations/mktfunds", "FHKST649100C0")
FUTURES_DAILY = (
    "/uapi/domestic-futureoption/v1/quotations/inquire-daily-fuopchartprice",
    "FHKIF03020100",
)
OVERSEAS_DAILY = ("/uapi/overseas-price/v1/quotations/inquire-daily-chartprice", "FHKST03030100")

#: 프로그램매매 종합 — 시장구분(``FID_MRKT_CLS_CODE``) → feature id 안의 이름.
PROGRAM_BOARDS = {"K": "kospi", "Q": "kosdaq"}
DEFAULT_OVERSEAS_INDICES = (".DJI", "COMP", "SPX")
DEFAULT_FX = ("FX@KRW",)

#: 행 날짜를 담는 칸(앞의 것부터 — 실호출 전이라 TR 마다 하나로 못 박지 않는다).
DATE_FIELDS = ("stck_bsop_date", "bsop_date", "stck_bsop_dt", "xymd")
#: 값이 아닌 칸 — 날짜·시각·이름·코드·Y/N.
NON_VALUE_SUFFIXES = (
    "_date",
    "_dt",
    "ymd",
    "_hour",
    "_time",
    "_tm",
    "_nm",
    "isnm",
    "_name",
    "_code",
    "_cd",
    "_yn",
)
FIELD_NAME = re.compile(r"[a-z0-9_]+")
BLANKS = frozenset({"", "-"})
#: float 로 정확히 옮길 수 있는 정수의 끝.
EXACT_FLOAT_INT = 2**53
DEFAULT_HISTORY_SESSIONS = 5
#: 그 날짜의 행을 확정치로 받는 시각 = 정규장 완료 + 이만큼(ns). KR 18:30 KST · US 18:00 ET.
SETTLE_MARGIN = {"KR": 3 * 3_600 * 10**9, "US": 2 * 3_600 * 10**9}
MAX_HISTORY_SESSIONS = 2_500
DEFAULT_MAX_CALLS = 300
#: 한 계열에서 거슬러 가는 페이지 상한(무한 반복 방지 — 예산과 별개).
MAX_PAGES_PER_SERIES = 60


@dataclass(frozen=True)
class Series:
    """한 계열 — 같은 TR·같은 파라미터 모양으로 날짜만 바꿔 부른다."""

    label: str
    path: str
    tr_id: str
    #: (시작일, 끝일 YYYYMMDD) → 요청 파라미터. 시작일을 받지 않는 TR(증시자금)은 끝일만 쓴다.
    params: Callable[[str, str], dict[str, str]]
    rows_key: str
    prefix: str


def slug(code: str) -> str:
    """종목·지수 코드 → feature id 안의 이름(소문자·숫자·밑줄)."""
    text = re.sub(r"[^a-z0-9]+", "_", code.lower()).strip("_")
    if not text:
        raise ProviderError(f"코드가 feature id 이름이 되지 않는다: {code!r}")
    return text


def _program(board: str) -> Series:
    path, tr_id = PROGRAM_DAILY
    return Series(
        label=f"program:{board}",
        path=path,
        tr_id=tr_id,
        params=lambda start, end: {
            "FID_COND_MRKT_DIV_CODE": "J",
            "FID_MRKT_CLS_CODE": board,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": end,
        },
        rows_key="output",
        prefix=f"kr_pgm_{PROGRAM_BOARDS[board]}_",
    )


def _funds() -> Series:
    path, tr_id = MARKET_FUNDS
    return Series(
        label="funds",
        path=path,
        tr_id=tr_id,
        params=lambda _start, end: {"FID_INPUT_DATE_1": end},
        rows_key="output",
        prefix="kr_fund_",
    )


def _futures(code: str) -> Series:
    path, tr_id = FUTURES_DAILY
    return Series(
        label=f"futures:{code}",
        path=path,
        tr_id=tr_id,
        params=lambda start, end: {
            "FID_COND_MRKT_DIV_CODE": "F",
            "FID_INPUT_ISCD": code,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": end,
            "FID_PERIOD_DIV_CODE": "D",
        },
        rows_key="output2",
        prefix=f"kr_fut_{slug(code)}_",
    )


def _overseas(division: str, code: str, prefix: str) -> Series:
    path, tr_id = OVERSEAS_DAILY
    return Series(
        label=f"overseas:{division}:{code}",
        path=path,
        tr_id=tr_id,
        params=lambda start, end: {
            "FID_COND_MRKT_DIV_CODE": division,
            "FID_INPUT_ISCD": code,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": end,
            "FID_PERIOD_DIV_CODE": "D",
        },
        rows_key="output2",
        prefix=f"{prefix}{slug(code)}_",
    )


def series_of(
    feature_set: str, *, codes: tuple[str, ...] | None = None, futures_code: str | None = None
) -> list[Series]:
    """묶음의 계열들. ``codes`` = 해외지수·환율 코드(없으면 기본), ``futures_code`` = 선물 종목코드."""
    if feature_set == "program_daily":
        return [_program(board) for board in PROGRAM_BOARDS]
    if feature_set == "market_funds":
        return [_funds()]
    if feature_set == "futures_daily":
        return [_futures(futures_code)] if futures_code else []
    if feature_set == "fx_daily":
        return [_overseas("X", code, "kr_fx_") for code in codes or DEFAULT_FX]
    if feature_set == "overseas_index":
        return [_overseas("N", code, "us_idx_") for code in codes or DEFAULT_OVERSEAS_INDICES]
    raise ProviderError(f"모르는 묶음: {feature_set!r} (가능: {', '.join(SETS)})")


class CallBudget:
    """한 실행의 호출 상한. 다 쓰면 :meth:`take` 가 False — 부르지 않는다."""

    def __init__(self, limit: int) -> None:
        if limit < 1:
            raise ProviderError(f"호출 상한은 1 이상이어야 한다: {limit}")
        self.limit = limit
        self.used = 0

    def take(self) -> bool:
        if self.used >= self.limit:
            return False
        self.used += 1
        return True


class KisObserveProvider:
    """`ProviderAdapter` 구현 — 한 묶음(`feature_set`)씩, 계열마다 기간을 거슬러 받는다."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: KisQuoteClient,
        *,
        feature_set: str,
        budget: CallBudget,
        now_ns: Callable[[], int] = time.time_ns,
        history_sessions: int = DEFAULT_HISTORY_SESSIONS,
        codes: tuple[str, ...] | None = None,
        futures_code: str | None = None,
    ) -> None:
        if feature_set not in SETS:
            raise ProviderError(f"모르는 묶음: {feature_set!r} (가능: {', '.join(SETS)})")
        if not 1 <= history_sessions <= MAX_HISTORY_SESSIONS:
            raise ProviderError(
                f"history_sessions 는 1~{MAX_HISTORY_SESSIONS} 이어야 한다: {history_sessions}"
            )
        self._client = client
        self._set = feature_set
        self._budget = budget
        self._now_ns = now_ns
        self._history = history_sessions
        self.market = SET_MARKET[feature_set]
        self.series = series_of(feature_set, codes=codes, futures_code=futures_code)
        #: 부르지 못한 계열과 사유(정규화가 `skipped` 로 옮긴다 — 실패를 0행으로 숨기지 않는다).
        self.failures: list[str] = []
        if feature_set == "futures_daily" and not futures_code:
            self.failures.append(
                "futures_daily: --futures-code 없음 — 선물 종목코드를 추측하지 않는다(호출 0)"
            )

    # ── fetch ──────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != self.market:
            raise ProviderError(f"{self._set} 은 {self.market} 묶음이다 (요청: {request.market})")
        end = _parse_iso(request.date_iso)
        start = end - timedelta(days=self._history * 7 // 5 + 7)
        payloads: list[RawPayload] = []
        for series in self.series:
            try:
                payloads.extend(self._pages(series, start, end))
            except ProviderError as exc:
                # 계열 하나의 실패(틀린 코드·미신청·한도)는 그 계열만 — 사유는 TR·msg_cd 뿐(비밀 없음).
                self.failures.append(f"{series.label}: 호출 실패 — {exc}")
        if self.series and len(self.failures) >= len(self.series) and not payloads:
            raise ProviderError(f"{self._set}: 모든 계열 실패 — {' · '.join(self.failures)}")
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _pages(self, series: Series, start: date, end: date) -> list[RawPayload]:
        """``[start, end]`` 를 끝에서부터 — 받은 가장 이른 날짜 하루 전으로 끝을 옮기며 이어 받는다."""
        pages: list[RawPayload] = []
        cursor = end
        for _ in range(MAX_PAGES_PER_SERIES):
            if cursor < start:
                break
            if not self._budget.take():
                self.failures.append(
                    f"{series.label}: 호출 예산 {self._budget.limit}회 소진 — {cursor.isoformat()} 이전은 받지 않음"
                )
                break
            params = series.params(_ymd(start), _ymd(cursor))
            body = self._client.get(series.path, series.tr_id, params)
            pages.append(
                RawPayload(
                    endpoint=f"{series.tr_id}:{series.label}:{_ymd(cursor)}",
                    params=params,
                    body=body,
                    sha256=payload_sha256(body),
                    fetched_at_ns=int(self._now_ns()),
                )
            )
            days = [day for day, _row in _dated_rows(body, series.rows_key)]
            earliest = min(days, default=None)
            if earliest is None or earliest >= cursor + timedelta(days=1):
                break  # 빈 페이지 · 더 이른 날짜가 오지 않음(거슬러 갈 것이 없다)
            if earliest <= start:
                break
            cursor = earliest - timedelta(days=1)
        return pages

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        report.skipped.extend(self.failures)
        by_label = {series.label: series for series in self.series}
        # 1차: 계열마다 행을 모으고, 어느 행에서든 수가 온 칸을 그 계열의 값 칸으로 정한다 — 늘 비어 있는 칸은
        # 수인지 글자인지 모르므로 싣지 않고 사유만(글자 칸의 빈 값을 값 없는 수로 만들지 않는다).
        collected: dict[str, list[tuple[date, Mapping[str, Any], int, int]]] = {}
        numeric: dict[str, set[str]] = {}
        blank_only: dict[str, set[str]] = {}
        unsettled = closed_days = 0
        for payload in raw.payloads:
            tr_id, _, rest = payload.endpoint.partition(":")
            label = rest.rpartition(":")[0]
            series = by_label.get(label)
            if series is None or series.tr_id != tr_id:
                raise NormalizeError(f"모르는 응답: {payload.endpoint}")
            dated = _dated_rows(payload.body, series.rows_key, strict=True, where=payload.endpoint)
            for day, row in dated:
                try:
                    opened = session_open_ns(self.market, day.isoformat())
                    closed = session_close_ns(self.market, day.isoformat())
                except NormalizeError:
                    closed_days += 1
                    continue
                if closed + SETTLE_MARGIN[self.market] > payload.fetched_at_ns:
                    unsettled += 1
                    continue
                collected.setdefault(label, []).append((day, row, payload.fetched_at_ns, opened))
                for name, text in _value_cells(row):
                    target = blank_only if text in BLANKS else numeric
                    target.setdefault(label, set()).add(name)
        # 2차: 값 칸만 feature 로 — feature id → 날짜 → (원문, 수신 시각, 개장), 첫 페이지의 값이 선다.
        seen: dict[str, dict[date, tuple[str, int, int]]] = {}
        for label, rows in collected.items():
            series = by_label[label]
            fields = numeric.get(label, set())
            never = sorted(blank_only.get(label, set()) - fields)
            if never:
                report.skipped.append(
                    f"{label}: 모든 행이 빈 칸인 필드 {len(never)}개({', '.join(never[:8])}) — 수인지 몰라 싣지 않음"
                )
            for day, row, received, opened in rows:
                cells = dict(_value_cells(row))
                for name in sorted(fields):
                    text = cells.get(name, "")
                    feature_id = series.prefix + name
                    first = seen.setdefault(feature_id, {}).get(day)
                    if first is None:
                        seen[feature_id][day] = (text, received, opened)
                    elif first[0] != text:
                        report.skipped.append(
                            f"{feature_id} {day.isoformat()}: 페이지마다 값이 다르다({first[0]!r} · {text!r}) — 첫 값 사용"
                        )
        missing = degraded = 0
        for feature_id in sorted(seen):
            for _day, (text, received, at) in sorted(seen[feature_id].items()):
                value, quality = _value_of(text)
                if value is None:
                    missing += 1
                elif quality == "DEGRADED":
                    degraded += 1
                report.rows.append(
                    feature_row(
                        self.market,
                        feature_id,
                        at,
                        received,
                        kind="STAT",
                        value=value,
                        quality=quality,
                    )
                )
        if unsettled:
            report.skipped.append(
                f"{self._set}: 정규장 완료 + 확정 여유 전에 받은 행 {unsettled}개 — 확정치가 아닐 수 있어 쓰지 않음"
            )
        if closed_days:
            report.skipped.append(
                f"{self._set}: {self.market} 개장일이 아닌 날짜의 행 {closed_days}개 — 일봉 라벨이 없어 쓰지 않음"
            )
        if missing:
            report.skipped.append(
                f"{self._set}: 빈 칸·수 아닌 값 {missing}개 — 값 없는(MISSING) 행"
            )
        if degraded:
            report.skipped.append(
                f"{self._set}: 2^53 넘는 정수 {degraded}개 — float 로 정확히 옮기지 못해 DEGRADED"
            )
        if not report.rows and not self.failures:
            report.skipped.append(f"{self._set}: 확정된 거래일의 행 0")
        report.rows.sort(key=lambda row: (row["feature_id"], row["ts_ns"]))
        return report


# ── 원문 ────────────────────────────────────────────────────────────────────


def _parse_iso(text: str) -> date:
    try:
        return date.fromisoformat(text)
    except ValueError:
        raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {text}") from None


def _ymd(day: date) -> str:
    return day.strftime("%Y%m%d")


def _rows_of(body: Mapping[str, Any], key: str) -> list[Mapping[str, Any]]:
    block = body.get(key)
    if block is None:
        return []
    if isinstance(block, Mapping):
        return [block]
    if isinstance(block, list):
        return [row for row in block if isinstance(row, Mapping)]
    return []


def _date_of(row: Mapping[str, Any]) -> date | None:
    for name in DATE_FIELDS:
        text = as_text(row.get(name))
        if len(text) == 8 and text.isdigit():
            try:
                return datetime.strptime(text, "%Y%m%d").date()
            except ValueError:
                return None
    return None


def _dated_rows(
    body: Mapping[str, Any], key: str, *, strict: bool = False, where: str = ""
) -> list[tuple[date, Mapping[str, Any]]]:
    """(날짜, 행). 빈 객체(KIS 가 남는 칸을 채우는 행)는 건너뛴다. ``strict`` = 날짜 없는 행은 원문 손상."""
    if strict and key in body and not isinstance(body[key], (list, Mapping)):
        raise NormalizeError(f"{where}: {key} 가 목록·객체가 아니다")
    out = []
    for index, row in enumerate(_rows_of(body, key)):
        if not row:
            continue
        day = _date_of(row)
        if day is None:
            if strict:
                raise NormalizeError(
                    f"{where}[{index}]: 날짜 칸({'·'.join(DATE_FIELDS)}) 없음 — 응답 필드가 예상과 다르다"
                )
            continue
        out.append((day, row))
    return out


def _is_value_field(name: str) -> bool:
    return (
        bool(FIELD_NAME.fullmatch(name))
        and name not in DATE_FIELDS
        and not name.endswith(NON_VALUE_SUFFIXES)
    )


def _number(text: str) -> Decimal | None:
    try:
        value = Decimal(text.replace(",", ""))
    except InvalidOperation:
        return None
    return value if value.is_finite() else None


def _value_cells(row: Mapping[str, Any]) -> list[tuple[str, str]]:
    """수치 칸(값이 수이거나 빈 칸인 값 필드)의 (이름, 원문). 글자 값이 든 칸은 값이 아니다."""
    out = []
    for name, raw in row.items():
        if not isinstance(name, str) or not _is_value_field(name):
            continue
        text = as_text(raw)
        if text in BLANKS or _number(text) is not None:
            out.append((name, text))
    return out


def _value_of(text: str) -> tuple[float | None, str | None]:
    """원문 → (값, 품질). 빈 칸 = (None, None → MISSING). 2^53 넘는 정수 = DEGRADED."""
    if text in BLANKS:
        return None, None
    number = _number(text)
    if number is None:
        return None, None
    if number == number.to_integral_value() and abs(number) > EXACT_FLOAT_INT:
        return float(number), "DEGRADED"
    return float(number), None


__all__ = [
    "DEFAULT_FX",
    "DEFAULT_HISTORY_SESSIONS",
    "DEFAULT_MAX_CALLS",
    "DEFAULT_OVERSEAS_INDICES",
    "FUTURES_DAILY",
    "MARKET_FUNDS",
    "OVERSEAS_DAILY",
    "PROGRAM_DAILY",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "RUNNER_WINDOWS",
    "SETS",
    "SETTLE_MARGIN",
    "SET_MARKET",
    "ZONES",
    "CallBudget",
    "KisObserveProvider",
    "Series",
    "local_date_iso",
    "runner_window",
    "series_of",
    "slug",
]
