"""ECOS(한국은행 OpenAPI) KR 매크로 축 provider — 금리·환율·통화·물가·경기심리 한 묶음.

대표님이 ECOS 키를 발급했고(env ``BOK_API_KEY``) lead 가 9개 지표 코드를 **실호출로 검증**했다
(2026-08-02 · ``ITEM_NAME1`` 신원 대조 포함). 이 모듈은 그 9축을 한 관측으로 조립한다.

## 이 모듈이 소유하는 것 / 소유하지 않는 것

  · 소유    = 지표 정의 테이블 · URL **경로**(키 뒤 구간) 조립 · 응답 파싱/검증 · 파생 계산
  · 비소유  = **API 키**. 키는 ``build_ecos_fetch(api_key)`` 클로저 안에서만 살고, 이 모듈의
              반환값·로그·예외 어디에도 URL 이나 키가 실리지 않는다(§키 유출 차단).

## 값으로 판정한다 (HTTP 200 은 진위 증거가 아니다)

이 저장소의 KIS 실사고(코스닥을 요청하고 코스피를 받음 · 2026-07-22)와 같은 계열의 방어를 건다.
ECOS 는 조회 실패도 200 + ``{"RESULT": {"CODE","MESSAGE"}}`` 로 준다(실측 2026-08-02).

  1. **오류 봉투 우선 판별** — ``RESULT`` 키가 있으면 데이터가 아니다. 그 지표만 사유와 함께 blank.
  2. **신원 코드 guard** — 응답 행의 ``STAT_CODE``/``ITEM_CODE1``/``ITEM_CODE2`` 가 우리가 요청한
     코드와 다르면 **그 응답을 통째로 버린다**. 값 범위만으로는 기준금리(2.5)와 국고채 3년(3.8)을
     구분할 수 없어서, 코드 대조가 유일하게 정확한 신원 guard 다(``identity_mismatch``).
  3. **주기 guard** — 일별 요청인데 ``TIME`` 이 6자리(월)면 그 행을 버린다. 요청 주기와 응답
     주기가 어긋난 시리즈를 "그날 값"으로 실으면 화면이 거짓을 말한다.
  4. **sanity 범위 guard** — 지표마다 넓은 상·하한(설계 판단 · ECOS 문서값 아님)을 둔다. 범위 밖
     값은 그 행만 버리고 건수를 사유에 남긴다(0 으로 강등하지 않는다).
  5. **신원 provenance** — 응답의 ``ITEM_NAME1``/``UNIT_NAME`` 을 그대로 실어 보낸다. 화면과
     대표님이 "이 숫자가 무엇인지"를 우리 상수가 아니라 **한국은행이 붙인 이름**으로 읽는다.

⚠️ ``ITEM_NAME1``(한글 표기)은 상수로 하드코딩해 등가 비교하지 **않는다** — lead 실호출 당시의
정확한 표기 문자열이 이 작업 범위로 전달되지 않았고, 확인 못 한 문자열을 지어내 guard 로 쓰면 그
guard 자체가 거짓이 된다(§3-A). 신원 판정은 위 2의 **코드**가 하고(요청값과 대조라 날조 여지 0),
한글 이름은 관측값 그대로 노출해 사람이 최종 확인한다.

## 레이트 리밋 (ERROR-602 · 실측 2026-08-02)

3분 300콜을 넘기면 **30분 차단**이다. 정상 갱신은 지표 9콜/6시간이라 무해하지만, 한 번 걸리면
남은 콜이 차단을 연장할 뿐이므로 ``ERROR-602`` 를 만나는 즉시 **남은 지표 조회를 중단**하고
그 사유를 각 축에 남긴다(백필처럼 콜이 많아지는 경로는 호출자가 페이싱을 건다).

## 파생 (지어내지 않고 계산한다)

  · ``term_spread`` = 국고채 10년 - 3년(장단기 스프레드 · 경기 선행 축)
  · ``cpi_yoy``     = CPI **총지수에서 자체 계산**한 전년동월대비(%). ECOS 의 전년비 계열을 따로
                      부르지 않는다 — 같은 사실의 두 소스는 나이·개정이 갈린다.
                      정렬은 **월 라벨 기준**(인덱스 -12 가 아니라 "12개월 전 라벨")이다. 결측월이
                      있으면 인덱스 뺄셈은 조용히 다른 달과 비교하게 된다.
  · 각 지표의 ``change`` = 직전 관측 대비 절대 변화(금리·BSI 는 %p, 지수·환율은 포인트/원).
    ``change_pct`` 는 prev > 0 일 때만 — 0 나눗셈을 만들지 않는다.
"""
from __future__ import annotations

import logging as _logging
import math
import re
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from typing import Any

from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

# ECOS URL 은 **경로에 API 키가 그대로** 들어간다(build_ecos_fetch) — httpx 요청 라인 INFO 로깅을
# 모듈 차원에서 음소거(memory feedback-http-client-secret-leak: authed 모듈서 음소거. 2026-08-03
# customs 첫 probe 에서 같은 클래스 실누출 재발 → URL-키 모듈 전수 점검으로 이 누락을 확인).
_logging.getLogger("httpx").setLevel(_logging.WARNING)

log = get_logger(__name__)

ECOS_MACRO_SCHEMA = "macro_kr.v1"
ECOS_SOURCE = "ecos"

# StatisticSearch 서비스 URL. 키는 이 뒤에 붙고(``build_ecos_fetch`` 소관) 그 다음이 요청 경로다.
ECOS_STATISTIC_SEARCH_URL = "https://ecos.bok.or.kr/api/StatisticSearch"
# 콜당 타임아웃(실측 응답 ~0.2s · 2026-08-02)과 축 전체 벽시계 예산. 표면 export 는 단일 스레드라
# 9콜이 각자 타임아웃까지 늘어지면 스냅샷 전체가 그만큼 늦는다 — 예산이 그 상한을 잠근다
# (최악 ≈ 예산 + 진행 중 1콜 = 25s, 6시간에 한 번).
ECOS_TIMEOUT_SEC = 5.0
SNAPSHOT_BUDGET_SEC = 20.0

# 키가 아직 env 에 없을 때의 정직한 사유 SSOT(표면·대시보드가 같은 문장을 읽는다).
NOT_CONFIGURED_REASON = "BOK_API_KEY 미설정 — env 영속 대기"

STATUS_OBSERVED = "OBSERVED"
STATUS_EMPTY = "EMPTY"
STATUS_NOT_CONFIGURED = "NOT_CONFIGURED"

FREQ_DAILY = "D"
FREQ_MONTHLY = "M"

# 관측 창 — 일별은 최근 30영업일, 월별은 최근 24개월(CPI 전년동월비에 13개월 이상이 필요하다).
DAILY_POINTS = 30
MONTHLY_POINTS = 24
# 스냅샷에 싣는 스파크라인 포인트 수(원 관측 수는 n_observations 로 함께 공개 — 해상도 축소를 숨기지 않는다).
SERIES_POINTS = 12
# 한 번에 요청하는 최대 행 수. 위 창(일별 ≈ 40행 · 월별 ≈ 25행)의 열 배 이상 여유.
_MAX_ROWS = 500
# 일별 30영업일을 덮는 달력일(주말·공휴일 여유). 30 → 58일 ≈ 영업일 38~40일.
_DAILY_CALENDAR_SLACK = 1.6
_DAILY_CALENDAR_PAD_DAYS = 10

_RATE_LIMIT_CODE = "ERROR-602"


@dataclass(frozen=True)
class EcosIndicator:
    """지표 1축 정의. 코드는 **lead 실호출 검증(2026-08-02)** 을 통과한 것만 싣는다.

    ``min_value``/``max_value`` = sanity 범위(설계 판단). ECOS 가 보증하는 값이 아니라 "이 범위를
    벗어나면 다른 계열을 받았거나 파싱이 깨진 것"이라는 우리 쪽 방어선이다 — 정상 변동을 자르지
    않도록 넓게 잡는다.
    """

    key: str
    name: str
    stat_code: str
    item_code1: str
    freq: str
    min_value: float
    max_value: float
    item_code2: str | None = None


# lead 실호출 검증 표(2026-08-02) 그대로. 실측 예시값은 그날의 최신 관측이며 시간이 지나면 변한다 —
# 여기서 값을 고정하지 않고 sanity 범위만 둔다.
#   기준금리 722Y001/0101000/D(2.75) · 국고3년 817Y002/010200000/D(3.80) ·
#   국고10년 817Y002/010210000/D(4.257) · 원/달러 731Y001/0000001/D(1466.2) ·
#   M2 161Y005/BBHS00/M(3,930,032.5) · CPI 901Y009/0/M(119.92) · 근원CPI 901Y010/DB/M(115.97) ·
#   제조업 업황BSI 512Y013/C0000+AA/M(80) · 선행지수 순환변동치 901Y067/I16E/M(104.1)
INDICATORS: tuple[EcosIndicator, ...] = (
    EcosIndicator(
        key="base_rate", name="한국은행 기준금리",
        stat_code="722Y001", item_code1="0101000", freq=FREQ_DAILY,
        min_value=0.0, max_value=25.0,
    ),
    EcosIndicator(
        key="treasury_3y", name="국고채 3년",
        stat_code="817Y002", item_code1="010200000", freq=FREQ_DAILY,
        min_value=0.0, max_value=25.0,
    ),
    EcosIndicator(
        key="treasury_10y", name="국고채 10년",
        stat_code="817Y002", item_code1="010210000", freq=FREQ_DAILY,
        min_value=0.0, max_value=25.0,
    ),
    EcosIndicator(
        key="usdkrw", name="원/달러 매매기준율",
        stat_code="731Y001", item_code1="0000001", freq=FREQ_DAILY,
        min_value=300.0, max_value=5000.0,
    ),
    EcosIndicator(
        key="m2", name="M2(평잔·계절조정)",
        stat_code="161Y005", item_code1="BBHS00", freq=FREQ_MONTHLY,
        min_value=1e5, max_value=1e8,
    ),
    EcosIndicator(
        key="cpi", name="소비자물가지수 총지수",
        stat_code="901Y009", item_code1="0", freq=FREQ_MONTHLY,
        min_value=10.0, max_value=1000.0,
    ),
    EcosIndicator(
        key="core_cpi", name="근원 소비자물가지수",
        stat_code="901Y010", item_code1="DB", freq=FREQ_MONTHLY,
        min_value=10.0, max_value=1000.0,
    ),
    EcosIndicator(
        key="bsi_manufacturing", name="제조업 업황BSI 실적",
        stat_code="512Y013", item_code1="C0000", item_code2="AA", freq=FREQ_MONTHLY,
        min_value=0.0, max_value=200.0,
    ),
    EcosIndicator(
        key="leading_index", name="선행지수 순환변동치",
        stat_code="901Y067", item_code1="I16E", freq=FREQ_MONTHLY,
        min_value=50.0, max_value=200.0,
    ),
)

# 파생 축의 입력 키(테이블과 어긋나면 조립 시점에 blank 사유가 남는다 — 조용히 사라지지 않는다).
TERM_SPREAD_LONG_KEY = "treasury_10y"
TERM_SPREAD_SHORT_KEY = "treasury_3y"
CPI_YOY_SOURCE_KEY = "cpi"


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 값 계약
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class SeriesPoint:
    """관측 1점. ``t`` = 정규화 시각 라벨(일별 ``YYYY-MM-DD`` · 월별 ``YYYY-MM``)."""

    t: str
    v: float


@dataclass(frozen=True)
class MacroIndicator:
    """소비자에게 나가는 지표 1행. 값이 없어도 **행과 사유는 남는다**(빈칸을 숨기지 않는다)."""

    key: str
    name: str
    freq: str
    value: float | None
    prev: float | None
    change: float | None
    change_pct: float | None
    unit: str | None
    item_name: str | None       # 응답의 ITEM_NAME1 — 한국은행이 붙인 이름 그대로(신원 provenance)
    asof: str | None
    prev_asof: str | None
    series: tuple[SeriesPoint, ...]
    n_observations: int         # 다운샘플 전 원 관측 수
    source: str
    blank_reason: str | None


@dataclass(frozen=True)
class MacroDerived:
    """파생 1축(스프레드·전년동월비). 입력이 모자라면 값 없이 사유만 남긴다."""

    key: str
    name: str
    unit: str
    value: float | None
    prev: float | None
    change: float | None
    asof: str | None
    prev_asof: str | None
    series: tuple[SeriesPoint, ...]
    n_observations: int
    blank_reason: str | None


@dataclass(frozen=True)
class EcosMacroSnapshot:
    """매크로 축 1회 관측."""

    status: str
    indicators: tuple[MacroIndicator, ...]
    derived: dict[str, MacroDerived]
    as_of: str
    blank_reason: str | None


class EcosFetchError(Exception):
    """ECOS 전송 실패. **메시지에 URL·키를 넣지 않는다**(예외 문자열이 로그로 새는 경로 차단)."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 순수 유틸
# ══════════════════════════════════════════════════════════════════════════════════════

def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None. ``"3,930,032.5"`` 같은 천단위 구분자도 흡수한다."""
    if isinstance(value, bool):
        return None
    if isinstance(value, str):
        cleaned = value.strip().replace(",", "")
        if not cleaned:
            return None
        try:
            out = float(cleaned)
        except ValueError:
            return None
    elif isinstance(value, int | float):
        out = float(value)
    else:
        return None
    return out if math.isfinite(out) else None


def _round(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


# 키처럼 보이는 긴 영숫자 토큰(ECOS 키는 20자 내외 영숫자). 오류 메시지를 그대로 실어 나르다
# 요청 URL 이 섞여 들어오는 경우를 대비한 마지막 방어선이다 — 사유는 남기되 비밀은 남기지 않는다.
_SECRETISH_TOKEN = re.compile(r"[A-Za-z0-9]{12,}")


def redact_secretish(text: str) -> str:
    """길이 12 이상 영숫자 토큰을 ``[REDACTED]`` 로 치환(사람이 읽는 한글 사유는 그대로 남는다)."""
    return _SECRETISH_TOKEN.sub("[REDACTED]", text)


def normalize_time_label(raw: Any, freq: str) -> str | None:
    """ECOS ``TIME`` → 라벨. 일별 8자리 → ``YYYY-MM-DD`` · 월별 6자리 → ``YYYY-MM``.

    **주기 guard 지점**이다 — 요청 주기와 자릿수가 다르면 None(그 행을 버린다).
    """
    if not isinstance(raw, str):
        return None
    token = raw.strip()
    if not token.isdigit():
        return None
    if freq == FREQ_DAILY and len(token) == 8:
        return f"{token[:4]}-{token[4:6]}-{token[6:]}"
    if freq == FREQ_MONTHLY and len(token) == 6:
        return f"{token[:4]}-{token[4:]}"
    return None


def shift_month_label(label: str, months: int) -> str | None:
    """``YYYY-MM`` 라벨을 ``months`` 만큼 이동(전년동월 정렬용). 형식이 다르면 None."""
    parts = label.split("-")
    if len(parts) != 2 or not (parts[0].isdigit() and parts[1].isdigit()):
        return None
    total = int(parts[0]) * 12 + (int(parts[1]) - 1) + months
    if total < 0:
        return None
    return f"{total // 12:04d}-{total % 12 + 1:02d}"


def downsample(points: Sequence[SeriesPoint], limit: int = SERIES_POINTS) -> tuple[SeriesPoint, ...]:
    """``limit`` 개를 넘으면 **균등 간격 + 양끝 보존**으로 줄인다(창 전체 모양을 유지).

    꼬리만 자르면 30영업일 창이 12일 창으로 둔갑한다 — 스파크라인이 재는 구간이 달라지므로
    구간은 유지하고 해상도만 낮춘다(원 관측 수는 ``n_observations`` 로 함께 나간다).
    """
    total = len(points)
    if total <= limit or limit < 2:
        return tuple(points)
    picked = sorted({round(i * (total - 1) / (limit - 1)) for i in range(limit)})
    return tuple(points[i] for i in picked)


def _pct_change(value: float, prev: float) -> float | None:
    if prev <= 0.0:
        return None
    out = (value / prev - 1.0) * 100.0
    return out if math.isfinite(out) else None


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 요청 경로 (키는 이 층에 없다)
# ══════════════════════════════════════════════════════════════════════════════════════

def daily_window(today: date, points: int = DAILY_POINTS) -> tuple[str, str]:
    """일별 요청 구간(``YYYYMMDD``). 영업일 ``points`` 개를 덮도록 달력일에 여유를 준다."""
    span = int(points * _DAILY_CALENDAR_SLACK) + _DAILY_CALENDAR_PAD_DAYS
    return (today - timedelta(days=span)).strftime("%Y%m%d"), today.strftime("%Y%m%d")


def monthly_window(today: date, points: int = MONTHLY_POINTS) -> tuple[str, str]:
    """월별 요청 구간(``YYYYMM``). 이번 달은 대개 미발표라 ``points`` 개월을 더 거슬러 잡는다."""
    end_total = today.year * 12 + (today.month - 1)
    start_total = max(end_total - points, 0)
    return f"{start_total // 12:04d}{start_total % 12 + 1:02d}", f"{today.year:04d}{today.month:02d}"


def request_path(indicator: EcosIndicator, *, today: date, max_rows: int = _MAX_ROWS) -> str:
    """키 **뒤** 구간의 요청 경로. 이 문자열에는 비밀이 없다(로그·테스트에 그대로 써도 안전)."""
    if indicator.freq == FREQ_DAILY:
        start, end = daily_window(today)
    else:
        start, end = monthly_window(today)
    path = (
        f"json/kr/1/{max_rows}/{indicator.stat_code}/{indicator.freq}/{start}/{end}/"
        f"{indicator.item_code1}"
    )
    if indicator.item_code2:
        path = f"{path}/{indicator.item_code2}"
    return path


def build_ecos_fetch(api_key: str, *, timeout_sec: float = ECOS_TIMEOUT_SEC) -> Callable[[str], Any]:
    """``path -> payload`` fetch 클로저. **키는 이 클로저 밖으로 나가지 않는다.**

    예외는 ``EcosFetchError(예외 클래스명[+HTTP 상태])`` 로 다시 던진다 — httpx 예외 문자열에는
    요청 URL 이 그대로 들어 있고(= 키 포함) 그것이 로그·표면 사유로 새면 비밀 유출이다.
    호출 빈도가 6시간에 9콜이라 커넥션 재사용보다 **키 수명 최소화**를 택해 콜마다 클라이언트를 연다.
    """
    import httpx

    def _fetch(path: str) -> Any:
        url = f"{ECOS_STATISTIC_SEARCH_URL}/{api_key}/{path}"
        status: int | None = None
        try:
            with httpx.Client(timeout=timeout_sec) as http:
                response = http.get(url)
                status = response.status_code
                response.raise_for_status()
                return response.json()
        except Exception as exc:
            # 예외 **메시지를 버리는 것이 목적**이다(httpx 메시지 = 요청 URL = 키). 클래스명과
            # HTTP 상태만 남긴다 — 진단은 되고 비밀은 새지 않는다. `from None` 으로 체인도 끊는다.
            detail = type(exc).__name__ if status is None else f"{type(exc).__name__},http={status}"
            raise EcosFetchError(detail) from None

    return _fetch


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 파서 (네트워크 0 — 실응답 fixture 로 테스트)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class ParsedSeries:
    """파싱 결과 1건. ``error`` 가 있으면 데이터가 아니다."""

    points: tuple[SeriesPoint, ...]
    item_name: str | None
    unit: str | None
    error: str | None
    error_code: str | None
    dropped: int


def identity_mismatch(rows: Sequence[Any], indicator: EcosIndicator) -> str | None:
    """응답이 **요청한 계열인지** 코드로 대조. 어긋나면 사유, 맞거나 판정 불가면 None.

    ECOS 는 각 행에 ``STAT_CODE``/``ITEM_CODE1``/``ITEM_CODE2`` 를 되돌려준다(실측 2026-08-02 —
    ``STAT_CODE="722Y001"``·``ITEM_CODE1="0101000"``). 이 저장소의 KIS 실사고(코스닥을 요청하고
    코스피를 받음)와 같은 계열의 방어다 — 값 범위만으로는 기준금리(2.5)와 국고채 3년(3.8)을
    구분할 수 없으므로 **코드 대조가 유일하게 정확한 신원 guard** 다.

    ⚠️ 필드가 **없거나 비어 있으면 판정하지 않는다**(없는 걸 불일치로 만들지 않는다). 실제로
    불일치가 나면 그 축만 blank 가 되고 사유에 관측 코드가 그대로 실려 1줄로 고칠 수 있다 —
    조용히 다른 계열을 그리는 것보다 낫다.
    """
    expected = {
        "STAT_CODE": indicator.stat_code,
        "ITEM_CODE1": indicator.item_code1,
        "ITEM_CODE2": indicator.item_code2,
    }
    for row in rows:
        if not isinstance(row, Mapping):
            continue
        for field, want in expected.items():
            if not want:
                continue
            got = row.get(field)
            if not isinstance(got, str) or not got.strip():
                continue                     # 필드 부재 = 판정 불가(불일치가 아니다)
            if got.strip().upper() != want.strip().upper():
                return (
                    f"ECOS 응답 신원 불일치: {field} 요청 {want!r} vs 응답 {got.strip()!r} — "
                    "다른 계열을 그리지 않고 이 축을 비운다."
                )
    return None


def parse_statistic_search(payload: Any, *, indicator: EcosIndicator) -> ParsedSeries:
    """ECOS ``StatisticSearch`` 응답 → 시간 오름차순 시리즈.

    실측 응답 형상(2026-08-02 · 공개 sample 키로 직접 관측):
    ``{"StatisticSearch": {"list_total_count": N, "row": [{STAT_CODE, STAT_NAME, ITEM_CODE1,
    ITEM_NAME1, ..., UNIT_NAME, WGT, TIME, DATA_VALUE}, ...]}}``.
    오류는 200 + ``{"RESULT": {"CODE": "ERROR-602", "MESSAGE": "..."}}``.
    """
    if not isinstance(payload, Mapping):
        return ParsedSeries((), None, None, "ECOS 응답이 JSON 객체가 아니다.", None, 0)

    result = payload.get("RESULT")
    if isinstance(result, Mapping):
        code = str(result.get("CODE") or "UNKNOWN").strip()
        raw_message = str(result.get("MESSAGE") or "").strip().replace("\n", " ")
        message = redact_secretish(raw_message)[:160]
        return ParsedSeries(
            (), None, None, f"ECOS 오류 {code}: {message}" if message else f"ECOS 오류 {code}", code, 0,
        )

    container = payload.get("StatisticSearch")
    if not isinstance(container, Mapping):
        return ParsedSeries(
            (), None, None, "ECOS 응답에 StatisticSearch 컨테이너가 없다(형상 변경 의심).", None, 0,
        )
    rows = container.get("row")
    if not isinstance(rows, Sequence) or isinstance(rows, str | bytes) or not rows:
        return ParsedSeries((), None, None, "ECOS 관측 0행(요청 구간에 자료 없음).", None, 0)

    mismatch = identity_mismatch(rows, indicator)
    if mismatch is not None:
        # 화면의 blank_reason 만으로는 아무도 안 볼 수 있다 — 러너 로그에도 남겨 첫 라이브 채움에서
        # 바로 눈에 띄게 한다(코드 문자열엔 비밀이 없다).
        log.warning("ecos_identity_mismatch", extra={"indicator": indicator.key, "detail": mismatch})
        return ParsedSeries((), None, None, mismatch, None, len(rows))

    by_label: dict[str, float] = {}
    item_name: str | None = None
    unit: str | None = None
    dropped = 0
    for row in rows:
        if not isinstance(row, Mapping):
            dropped += 1
            continue
        label = normalize_time_label(row.get("TIME"), indicator.freq)
        value = _finite(row.get("DATA_VALUE"))
        if label is None or value is None:
            dropped += 1              # 주기 불일치·비수치("-" 결측 표기)는 행째 버린다(0 강등 금지)
            continue
        if not (indicator.min_value <= value <= indicator.max_value):
            dropped += 1              # sanity 범위 밖 = 다른 계열이거나 파싱 파손
            continue
        by_label[label] = value
        name = row.get("ITEM_NAME1")
        if isinstance(name, str) and name.strip():
            item_name = name.strip()
        unit_name = row.get("UNIT_NAME")
        if isinstance(unit_name, str) and unit_name.strip():
            unit = unit_name.strip()

    points = tuple(SeriesPoint(t=label, v=by_label[label]) for label in sorted(by_label))
    if not points:
        return ParsedSeries(
            (), item_name, unit,
            f"유효 관측 0건(주기/수치/범위 guard 로 {dropped}행 폐기).", None, dropped,
        )
    return ParsedSeries(points, item_name, unit, None, None, dropped)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 파생
# ══════════════════════════════════════════════════════════════════════════════════════

def spread_series(
    long_points: Sequence[SeriesPoint], short_points: Sequence[SeriesPoint]
) -> tuple[SeriesPoint, ...]:
    """장기 - 단기. **같은 라벨(거래일)** 끼리만 뺀다 — 날짜가 어긋난 두 값의 차는 스프레드가 아니다."""
    short_by_label = {p.t: p.v for p in short_points}
    return tuple(
        SeriesPoint(t=p.t, v=round(p.v - short_by_label[p.t], 4))
        for p in long_points
        if p.t in short_by_label
    )


def yoy_series(points: Sequence[SeriesPoint], *, lag_months: int = 12) -> tuple[SeriesPoint, ...]:
    """지수 시리즈 → 전년동월대비(%). **월 라벨로 정렬**한다(인덱스 -12 는 결측월에서 거짓말한다)."""
    by_label = {p.t: p.v for p in points}
    out: list[SeriesPoint] = []
    for point in points:
        base_label = shift_month_label(point.t, -lag_months)
        if base_label is None:
            continue
        base = by_label.get(base_label)
        if base is None:
            continue
        change = _pct_change(point.v, base)
        if change is None:
            continue
        out.append(SeriesPoint(t=point.t, v=round(change, 3)))
    return tuple(out)


def _derived_from_series(
    *, key: str, name: str, unit: str, points: Sequence[SeriesPoint], blank_reason: str | None,
    digits: int = 3,
) -> MacroDerived:
    """시리즈 → 파생 1행(최신·직전·변화). 포인트가 없으면 값 없이 사유만 남는다."""
    if not points:
        return MacroDerived(
            key=key, name=name, unit=unit, value=None, prev=None, change=None,
            asof=None, prev_asof=None, series=(), n_observations=0,
            blank_reason=blank_reason or "파생 산출에 필요한 관측이 없다.",
        )
    latest = points[-1]
    prev = points[-2] if len(points) >= 2 else None
    return MacroDerived(
        key=key, name=name, unit=unit,
        value=_round(latest.v, digits),
        prev=_round(prev.v, digits) if prev else None,
        change=_round(latest.v - prev.v, digits) if prev else None,
        asof=latest.t, prev_asof=prev.t if prev else None,
        series=downsample(points), n_observations=len(points),
        blank_reason=blank_reason,
    )


def build_derived(
    indicators: Mapping[str, tuple[MacroIndicator, tuple[SeriesPoint, ...]]],
) -> dict[str, MacroDerived]:
    """파생 축 조립. 입력 축이 비면 그 파생만 사유와 함께 blank(다른 파생은 그대로 산다)."""
    out: dict[str, MacroDerived] = {}

    long_entry = indicators.get(TERM_SPREAD_LONG_KEY)
    short_entry = indicators.get(TERM_SPREAD_SHORT_KEY)
    long_points = long_entry[1] if long_entry else ()
    short_points = short_entry[1] if short_entry else ()
    spread = spread_series(long_points, short_points)
    spread_reason: str | None = None
    if not spread:
        missing = []
        if not long_points:
            missing.append("국고채 10년")
        if not short_points:
            missing.append("국고채 3년")
        spread_reason = (
            f"{'·'.join(missing)} 관측 결손 — 스프레드 산출 불가."
            if missing else "국고채 10년·3년의 공통 거래일이 없다 — 날짜가 어긋난 값을 빼지 않는다."
        )
    out["term_spread"] = _derived_from_series(
        key="term_spread", name="국고채 장단기 스프레드(10년-3년)", unit="%p",
        points=spread, blank_reason=spread_reason,
    )

    cpi_entry = indicators.get(CPI_YOY_SOURCE_KEY)
    cpi_points = cpi_entry[1] if cpi_entry else ()
    yoy = yoy_series(cpi_points)
    yoy_reason: str | None = None
    if not yoy:
        yoy_reason = (
            "CPI 총지수 관측 결손 — 전년동월비 산출 불가."
            if not cpi_points
            else f"CPI 관측 {len(cpi_points)}개월로는 전년동월(12개월 전) 짝이 없다."
        )
    out["cpi_yoy"] = _derived_from_series(
        key="cpi_yoy", name="소비자물가 전년동월비(총지수 자체 계산)", unit="%",
        points=yoy, blank_reason=yoy_reason,
    )
    return out


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. Provider
# ══════════════════════════════════════════════════════════════════════════════════════

def _indicator_row(
    indicator: EcosIndicator, parsed: ParsedSeries, *, points: Sequence[SeriesPoint],
) -> MacroIndicator:
    """파싱 결과 → 표시 행. 값이 없어도 행은 남고 사유가 왜인지 말한다."""
    if not points:
        return MacroIndicator(
            key=indicator.key, name=indicator.name, freq=indicator.freq,
            value=None, prev=None, change=None, change_pct=None,
            unit=parsed.unit, item_name=parsed.item_name, asof=None, prev_asof=None,
            series=(), n_observations=0, source=ECOS_SOURCE,
            blank_reason=parsed.error or "관측 없음(사유 미상).",
        )
    latest = points[-1]
    prev = points[-2] if len(points) >= 2 else None
    notes: list[str] = []
    if parsed.dropped:
        notes.append(f"guard 로 {parsed.dropped}행 폐기(주기/수치/범위)")
    if len(points) == 1:
        notes.append("관측 1건 — 직전 대비 변화를 낼 수 없다")
    return MacroIndicator(
        key=indicator.key, name=indicator.name, freq=indicator.freq,
        value=_round(latest.v, 4),
        prev=_round(prev.v, 4) if prev else None,
        change=_round(latest.v - prev.v, 4) if prev else None,
        change_pct=_round(_pct_change(latest.v, prev.v), 3) if prev else None,
        unit=parsed.unit, item_name=parsed.item_name,
        asof=latest.t, prev_asof=prev.t if prev else None,
        series=downsample(points), n_observations=len(points), source=ECOS_SOURCE,
        blank_reason=" · ".join(notes) if notes else None,
    )


class EcosMacroProvider:
    """ECOS 매크로 1회 관측 조립기. 지표별 실패 격리 + 레이트리밋 즉시 중단 + 벽시계 예산.

    ``fetch`` 는 **필수 주입**(계약: ``fetch(path) -> payload``). ``None`` 이면 키 미설정 상태로
    보고 ``NOT_CONFIGURED`` 를 낸다 — 값을 지어내지 않는다.

    ⚠️ ``budget_sec`` = 이 축 전체의 조회 예산이다. 호출자(러너의 surface export 데몬)는 한 스레드에서
    스냅샷을 조립하므로, 9콜이 각자 타임아웃까지 늘어지면 **표면 스냅샷 전체가 그만큼 늦는다**
    (대시보드 liveness). 예산을 넘기면 남은 축은 조회하지 않고 사유를 남긴다 — 다음 TTL 만료 때
    다시 시도한다(값을 지어내지 않고 늦는 사실만 밝힌다).
    """

    def __init__(
        self,
        *,
        fetch: Callable[[str], Any] | None,
        indicators: Sequence[EcosIndicator] = INDICATORS,
        daily_points: int = DAILY_POINTS,
        monthly_points: int = MONTHLY_POINTS,
        not_configured_reason: str = NOT_CONFIGURED_REASON,
        budget_sec: float = SNAPSHOT_BUDGET_SEC,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._fetch = fetch
        self._indicators = tuple(indicators)
        self._daily_points = daily_points
        self._monthly_points = monthly_points
        self._not_configured_reason = not_configured_reason
        self._budget_sec = budget_sec
        self._clock = clock

    def _keep(self, indicator: EcosIndicator, points: tuple[SeriesPoint, ...]) -> tuple[SeriesPoint, ...]:
        """창 밖 과거를 잘라낸다(요청 구간이 넉넉해도 표시 창은 계약대로 유지)."""
        limit = self._daily_points if indicator.freq == FREQ_DAILY else self._monthly_points
        return points[-limit:] if len(points) > limit else points

    def snapshot(self, *, now: datetime | None = None) -> EcosMacroSnapshot:
        moment = now if now is not None else utc_now()
        as_of = moment.astimezone(UTC).isoformat()
        if self._fetch is None:
            return EcosMacroSnapshot(
                status=STATUS_NOT_CONFIGURED,
                indicators=tuple(
                    MacroIndicator(
                        key=item.key, name=item.name, freq=item.freq, value=None, prev=None,
                        change=None, change_pct=None, unit=None, item_name=None, asof=None,
                        prev_asof=None, series=(), n_observations=0, source=ECOS_SOURCE,
                        blank_reason=self._not_configured_reason,
                    )
                    for item in self._indicators
                ),
                derived=build_derived({}),
                as_of=as_of,
                blank_reason=self._not_configured_reason,
            )

        today = date.fromisoformat(market_trading_date("KR", moment))
        rows: list[MacroIndicator] = []
        series_by_key: dict[str, tuple[MacroIndicator, tuple[SeriesPoint, ...]]] = {}
        started = self._clock()
        stop_reason: str | None = None
        for indicator in self._indicators:
            over_budget = (
                stop_reason is None
                and self._budget_sec > 0.0
                and (self._clock() - started) > self._budget_sec
            )
            if over_budget:
                stop_reason = (
                    f"조회 예산({self._budget_sec:.0f}s) 초과 — 남은 지표를 이번 갱신에서 "
                    "건너뛰었다(표면 스냅샷 지연 방지 · 다음 갱신에서 재시도)."
                )
            if stop_reason is not None:
                # 차단/예산 초과 상태에서 계속 부르면 손해만 커진다 — 남은 축은 조회 자체를 접는다.
                parsed = ParsedSeries((), None, None, stop_reason, None, 0)
            else:
                parsed = self._observe(indicator, today=today)
                if parsed.error_code == _RATE_LIMIT_CODE:
                    stop_reason = (
                        f"{parsed.error} — 남은 지표 조회를 중단했다(차단 연장 방지)."
                    )
            points = self._keep(indicator, parsed.points)
            row = _indicator_row(indicator, parsed, points=points)
            rows.append(row)
            series_by_key[indicator.key] = (row, points)

        priced = [row for row in rows if row.value is not None]
        return EcosMacroSnapshot(
            status=STATUS_OBSERVED if priced else STATUS_EMPTY,
            indicators=tuple(rows),
            derived=build_derived(series_by_key),
            as_of=as_of,
            blank_reason=(
                None if priced
                else "전 지표 결손 — 각 지표의 blank_reason 을 확인한다(값을 지어내지 않는다)."
            ),
        )

    def _observe(self, indicator: EcosIndicator, *, today: date) -> ParsedSeries:
        """지표 1축 조회+파싱. 예외는 그 축 안에서 죽는다(한 축 실패가 나머지를 죽이지 않는다)."""
        path = request_path(indicator, today=today)
        try:
            payload = self._fetch(path) if self._fetch else None
        except EcosFetchError as exc:
            return ParsedSeries((), None, None, f"ECOS 조회 실패({exc}).", None, 0)
        except Exception as exc:
            log.debug(
                "ecos_fetch_failed",
                extra={"indicator": indicator.key, "error": type(exc).__name__},
            )
            return ParsedSeries((), None, None, f"ECOS 조회 실패({type(exc).__name__}).", None, 0)
        return parse_statistic_search(payload, indicator=indicator)


__all__ = [
    "CPI_YOY_SOURCE_KEY",
    "DAILY_POINTS",
    "ECOS_MACRO_SCHEMA",
    "ECOS_SOURCE",
    "ECOS_STATISTIC_SEARCH_URL",
    "ECOS_TIMEOUT_SEC",
    "FREQ_DAILY",
    "FREQ_MONTHLY",
    "INDICATORS",
    "MONTHLY_POINTS",
    "NOT_CONFIGURED_REASON",
    "SERIES_POINTS",
    "SNAPSHOT_BUDGET_SEC",
    "STATUS_EMPTY",
    "STATUS_NOT_CONFIGURED",
    "STATUS_OBSERVED",
    "TERM_SPREAD_LONG_KEY",
    "TERM_SPREAD_SHORT_KEY",
    "EcosFetchError",
    "EcosIndicator",
    "EcosMacroProvider",
    "EcosMacroSnapshot",
    "MacroDerived",
    "MacroIndicator",
    "ParsedSeries",
    "SeriesPoint",
    "build_derived",
    "build_ecos_fetch",
    "daily_window",
    "downsample",
    "identity_mismatch",
    "monthly_window",
    "normalize_time_label",
    "parse_statistic_search",
    "redact_secretish",
    "request_path",
    "shift_month_label",
    "spread_series",
    "yoy_series",
]
