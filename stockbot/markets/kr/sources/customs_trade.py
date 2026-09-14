"""관세청 순별(10일 단위) 수출입 실적 provider — 반도체 수출 YoY·품목/국가 축·설비투자 프록시.

국장 대형주 이익의 선행 축은 **순별 수출**이다(월 3회 공표 · 실적 발표보다 훨씬 빠르고 반도체는
한 열로 분리돼 나온다). 이 모듈은 관세청 OpenAPI 4종(수출/수입 × 품목/국가)을 한 관측으로 조립한다.

## 이 모듈이 소유하는 것 / 소유하지 않는 것

  · 소유    = 데이터셋 정의 · 요청 경로/구간 조립 · XML 파싱/검증 · 전년동기 대비 계산 · 구간 의미 추론
  · 비소유  = **API 키**. 키는 ``build_customs_fetch(api_key)`` 클로저 안에서만 살고, 이 모듈의
              반환값·로그·예외 어디에도 URL 이나 키가 실리지 않는다(``ecos_macro`` 와 같은 계약).

## 확정된 사실 (2026-08-03 첫 라이브 콜 · CUSTOMS_API_KEY 실검증 — 지어내지 않는다)

  · 4 서비스 경로 실재(2026-08-02 무인증 probe: 키 없으면 403 + ``SERVICE_KEY_IS_NOT_REGISTERED_
    ERROR``, 없는 서비스는 ``NO_OPENAPI_SERVICE_ERROR``) → 키 등록 후 4종 전부 ``resultCode=00``.
  · 봉투 = ``<response><header><resultCode>00</resultCode>…<body><items><item>`` · 금액 필드 접두사 =
    **전 데이터셋 ``item``**(국가별도 ``itemUsdAmt00``~``10`` — ``cnty`` 접두사 추정은 틀렸다).
  · ``priodMon`` = **YYYYMM**("202606") — 월(1~12)이 아니다. 파서는 YYYYMM 을 ``priodYear`` 와
    교차검증해 월을 취한다(불일치 = 폐기).
  · ``priodDt`` = **누적 범위 문자열**: ``01~10`` / ``01~20`` / ``01~<말일>``(6월 ``01~30``·7월
    ``01~31`` — 말일은 실제 달력 말일). 의미는 **CUMULATIVE 실측 확정**(마지막/첫 구간 배율 중앙값
    3.22 · 단조증가 1.00 · 완결 월 2 표본).
  · 금액 = 콤마+선행공백 문자열(``"          28,581,376"`` — ``_finite`` 가 흡수) · 단위 천 달러.
  · ``00`` = 총계 확정 — 같은 flow 의 품목별/국가별 00 값이 정확히 일치(수출 98,886,734 · 수입
    68,562,992 동시 관측).

파서는 그래도 필드명·봉투를 상수로 못박지 않는다(관측 기반 유지 — 정부 게이트웨이 형상 변경 내성):
금액 열 = ``<접두사>UsdAmt<두자리>`` 전 자식 태그, 봉투 무가정, 라벨은 확인 슬롯만 ``CONFIRMED``
(미확인 국가 슬롯 — 예: 수입 국가별 01~10 — 은 ``UNKNOWN`` + ``label=None`` 으로 비운다).

## ``priodDt`` = 누적(CUMULATIVE) — 판정기는 회귀 가드로 유지

``infer_period_semantics`` 는 확정 후에도 계속 돈다: 공표 규약이 바뀌어 판정이 ``CUMULATIVE`` 에서
벗어나면 화면 근거 문자열로 드러난다(조용한 규약 드리프트 방지). **핵심 설계 불변**: 헤드라인 YoY 는
같은 ``(월, priodDt)`` 슬롯끼리만 전년과 비교하고, 구간 합산은 어디서도 하지 않는다(누적을 더하면
2배 부풀기 때문 — 실측으로 누적 확정이라 이 금지가 실제로 급소였다). ⚠️ 잠재(§3-J): 2월 말일 토큰이
윤년에 ``01~29`` 로 달라지면 전년 ``01~28`` 과 슬롯 불일치로 그 구간 YoY 만 정직하게 비고 사유가
남는다(값 오염 아님 — 첫 윤년 2월(2028-02)에 실확인).

## 🔑 키 검증 기록 (2026-08-03 완료 — 대표님 data.go.kr 활용신청·env 주입 후 첫 라이브 콜)

활용신청 페이지 4종 = 수출품목 15157908 · 수출국가 15157941 · 수입품목 15157901 · 수입국가 15157909
(``data.go.kr/data/<ID>/openapi.do`` — 발급 키 1개가 4 서비스 전부에 인가됨을 실검증). env =
``CUSTOMS_API_KEY``(인코딩/디코딩 어느 형태든 ``normalize_service_key`` 가 정규화 · 미설정이면
``NOT_CONFIGURED`` 로 정직하게 빈다). 첫 라이브 콜에서 확정한 사실은 위 "확정된 사실" 절이 전부이고,
fixture 는 실응답으로 교체됐다(``customs_tenday_export_item_doc_schema.xml`` → provenance LIVE).
"""
from __future__ import annotations

import logging as _logging
import math
import re
import time
import xml.etree.ElementTree as ET
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from datetime import UTC, date, datetime
from typing import Any
from urllib.parse import unquote

from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

# 관세청 URL 쿼리스트링에 serviceKey 가 그대로 들어간다 — httpx 요청 라인 INFO 로깅을 모듈 차원에서
# 음소거(어떤 진입점이 import 해도 커버 · memory feedback-http-client-secret-leak: authed 모듈서 음소거.
# 실사고 2026-08-03: 이 음소거가 빠진 첫 라이브 probe 에서 httpx INFO 가 키 포함 URL 을 출력했다).
_logging.getLogger("httpx").setLevel(_logging.WARNING)

log = get_logger(__name__)

CUSTOMS_TRADE_SCHEMA = "customs_trade.v1"
CUSTOMS_SOURCE = "customs_kcs"

# 관세청(기관코드 1220000) OpenAPI 게이트웨이. 경로는 ``{BASE}/{service}/{operation}`` 이고
# 키·구간 파라미터는 fetch 클로저가 붙인다(이 문자열에는 비밀이 없다).
CUSTOMS_BASE_URL = "https://apis.data.go.kr/1220000"
CUSTOMS_TIMEOUT_SEC = 8.0
SNAPSHOT_BUDGET_SEC = 40.0

# 키가 아직 env 에 없을 때의 정직한 사유 SSOT(표면·대시보드가 같은 문장을 읽는다).
NOT_CONFIGURED_REASON = "CUSTOMS_API_KEY 미설정 — env 영속 대기"

STATUS_OBSERVED = "OBSERVED"
STATUS_EMPTY = "EMPTY"
STATUS_NOT_CONFIGURED = "NOT_CONFIGURED"

FLOW_EXPORT = "EXPORT"
FLOW_IMPORT = "IMPORT"
DIMENSION_ITEM = "ITEM"
DIMENSION_COUNTRY = "COUNTRY"

LABEL_CONFIRMED = "CONFIRMED"       # 조사에서 확인된 라벨
LABEL_ASSUMED = "ASSUMED"           # 다른 데이터셋과 대칭이라는 추정(라벨 문자열이 추정임을 밝힌다)
LABEL_UNKNOWN = "UNKNOWN"           # 미확인 — 라벨을 비운다(지어내지 않는다)

SEMANTICS_CUMULATIVE = "CUMULATIVE"
SEMANTICS_DISCRETE = "DISCRETE"
SEMANTICS_UNDETERMINED = "UNDETERMINED"

# 금액 단위(문서 조사) — 첫 라이브 콜에서 자릿수로 재확인한다(월 수출 총액 ≈ 5.5e7 천달러).
UNIT_LABEL = "천달러"

# 조회 창: 최근 ``WINDOW_MONTHS`` 개월 + 전년 동월 같은 창(2콜/데이터셋).
# 3개월이면 완결 월이 최소 2개 들어와 구간 의미 판정 표본이 생기고, 공표 지연(월초)에도 최신 구간이
# 반드시 하나는 잡힌다.
WINDOW_MONTHS = 3

# 구간 의미 판정 임계(설계 판단 — 관세청이 보증하는 값이 아니다). 누적이면 마지막 구간이 첫 구간의
# 2~3배 규모여야 하고 단조증가가 강제된다. 이산이면 세 구간이 같은 규모다. 사이 값은 판정하지 않는다.
CUMULATIVE_RATIO_MIN = 2.2
DISCRETE_RATIO_MAX = 1.7
MONOTONE_SHARE_MIN = 0.9
MIN_SLOTS_FOR_INFERENCE = 3

# 금액 sanity 상한(천달러). 월 수출 총액이 ≈5.5e7 이라 1e12 는 2만 배 여유 — "다른 단위/파싱 파손"만
# 걸러내는 넓은 방어선이다. 음수는 수출입 금액에 존재할 수 없어 파싱 파손으로 본다.
MAX_AMOUNT_THOUSAND_USD = 1e12


@dataclass(frozen=True)
class CustomsDataset:
    """데이터셋 1종 정의. ``service``/``operation`` 은 무인증 probe 로 실재를 확인한 경로다."""

    key: str
    name: str
    service: str
    operation: str
    flow: str
    dimension: str
    slot_labels: Mapping[str, str]
    confirmed_slots: frozenset[str]
    total_slot: str | None

    @property
    def path(self) -> str:
        return f"{self.service}/{self.operation}"


# 슬롯 라벨 — **조사에서 확인된 것만** 싣는다. 표에 없는 슬롯은 응답에 나와도 라벨을 비우고
# ``UNKNOWN`` 으로 표시한다(첫 라이브 콜에서 채운다).
_EXPORT_ITEM_LABELS: dict[str, str] = {
    "00": "전체", "01": "반도체", "02": "철강", "03": "승용차", "04": "석유제품",
    "05": "무선통신", "06": "선박", "07": "차부품", "08": "컴퓨터주변", "09": "정밀기기",
    "10": "가전",
}
# 00 = 전체(총계) 확정 근거(첫 라이브 콜 2026-08-03): 4 데이터셋 모두 00 값이 같은 flow 의
# 다른 차원과 **정확히 일치**했다(수출 98,886,734 = 품목별·국가별 동일 · 수입 68,562,992 동일).
_IMPORT_ITEM_LABELS: dict[str, str] = {
    "00": "전체", "01": "반도체", "02": "원유", "05": "반도체장비",
}
_EXPORT_COUNTRY_LABELS: dict[str, str] = {
    "00": "전체", "01": "중국", "02": "미국", "03": "EU", "04": "베트남",
}
_IMPORT_COUNTRY_LABELS: dict[str, str] = {
    "00": "전체",
}

DATASETS: tuple[CustomsDataset, ...] = (
    CustomsDataset(
        key="export_item", name="수출 품목별 순별 실적",
        service="prlstMmUtPrviExpAcrs", operation="getPrlstMmUtPrviExpAcrs",
        flow=FLOW_EXPORT, dimension=DIMENSION_ITEM,
        slot_labels=_EXPORT_ITEM_LABELS,
        confirmed_slots=frozenset(_EXPORT_ITEM_LABELS),
        total_slot="00",
    ),
    CustomsDataset(
        key="export_country", name="수출 국가별 순별 실적",
        service="cntyMmUtPrviExpAcrs", operation="getCntyMmUtPrviExpAcrs",
        flow=FLOW_EXPORT, dimension=DIMENSION_COUNTRY,
        slot_labels=_EXPORT_COUNTRY_LABELS,
        confirmed_slots=frozenset(_EXPORT_COUNTRY_LABELS),
        total_slot="00",        # 총계 확정 — 품목별 00 과 값 일치 실측(2026-08-03 첫 라이브 콜)
    ),
    CustomsDataset(
        key="import_item", name="수입 품목별 순별 실적",
        service="prlstMmUtPrviImpAcrs", operation="getPrlstMmUtPrviImpAcrs",
        flow=FLOW_IMPORT, dimension=DIMENSION_ITEM,
        slot_labels=_IMPORT_ITEM_LABELS,
        confirmed_slots=frozenset(_IMPORT_ITEM_LABELS),
        total_slot="00",        # 총계 확정 — 국가별 00 과 값 일치 실측(2026-08-03 첫 라이브 콜)
    ),
    CustomsDataset(
        key="import_country", name="수입 국가별 순별 실적",
        service="cntyMmUtPrviImpAcrs", operation="getCntyMmUtPrviImpAcrs",
        flow=FLOW_IMPORT, dimension=DIMENSION_COUNTRY,
        slot_labels=_IMPORT_COUNTRY_LABELS,
        confirmed_slots=frozenset(_IMPORT_COUNTRY_LABELS),
        total_slot="00",        # 총계 확정 — 품목별 00 과 값 일치 실측(2026-08-03 첫 라이브 콜)
    ),
)

# 헤드라인·하이라이트 = **조사에서 라벨이 확인된 슬롯만**. 미확인 슬롯을 헤드라인에 올리면 화면이
# 무슨 숫자인지 모르는 값을 1면에 띄운다.
HEADLINE_KEY = "semiconductor_export"
HIGHLIGHTS: tuple[tuple[str, str, str, str], ...] = (
    (HEADLINE_KEY, "반도체 수출", "export_item", "01"),
    ("total_export", "수출 전체", "export_item", "00"),
    ("semiconductor_equipment_import", "반도체장비 수입(설비투자 프록시)", "import_item", "05"),
    ("crude_oil_import", "원유 수입", "import_item", "02"),
)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 값 계약
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class CustomsRecord:
    """순별 구간 1건(``priodYear``/``priodMon``/``priodDt``)의 슬롯별 금액."""

    year: int
    month: int
    slot: str                       # priodDt 원문 토큰(인코딩을 해석하지 않는다)
    amounts: Mapping[str, float]    # "01" -> 금액(천달러)
    fields: Mapping[str, str]       # "01" -> 관측된 실제 태그명(itemUsdAmt01 …)

    @property
    def month_label(self) -> str:
        return f"{self.year:04d}-{self.month:02d}"


@dataclass(frozen=True)
class ParsedTradeResponse:
    """파싱 결과 1건. ``error`` 가 있으면 데이터가 아니다."""

    records: tuple[CustomsRecord, ...]
    error: str | None
    error_code: str | None
    dropped: int
    field_prefix: str | None
    total_count: int | None


@dataclass(frozen=True)
class SlotRow:
    """슬롯 1행(품목 또는 국가). 값이 없어도 **행과 사유는 남는다**."""

    code: str
    label: str | None
    label_status: str
    field: str | None
    value: float | None
    prior_value: float | None
    yoy_pct: float | None
    is_total: bool
    rank: int | None
    blank_reason: str | None


@dataclass(frozen=True)
class DatasetObservation:
    """데이터셋 1종 관측. 축별 실패가 여기서 격리된다."""

    key: str
    name: str
    flow: str
    dimension: str
    status: str
    period_year: int | None
    period_month: int | None
    period_slot: str | None
    period_label: str | None
    prior_period_label: str | None
    period_semantics: str
    period_semantics_reason: str
    rows: tuple[SlotRow, ...]
    field_prefix: str | None
    n_records: int
    n_prior_records: int
    total_count: int | None
    slots_by_month: Mapping[str, int]
    blank_reason: str | None


@dataclass(frozen=True)
class TradeHighlight:
    """1면 지표 1개(반도체 수출 등). 못 만들면 값 없이 사유만 남는다."""

    key: str
    name: str
    dataset_key: str
    slot: str
    label: str | None
    label_status: str
    value: float | None
    prior_value: float | None
    yoy_pct: float | None
    unit: str
    period_label: str | None
    prior_period_label: str | None
    period_semantics: str
    blank_reason: str | None


@dataclass(frozen=True)
class CustomsTradeSnapshot:
    """관세청 순별 수출입 축 1회 관측."""

    status: str
    unit: str
    period_semantics: str
    period_semantics_reason: str
    headline: TradeHighlight | None
    highlights: tuple[TradeHighlight, ...]
    datasets: tuple[DatasetObservation, ...]
    as_of: str
    blank_reason: str | None


class CustomsFetchError(Exception):
    """관세청 전송 실패. **메시지에 URL·키를 넣지 않는다**(예외 문자열이 로그로 새는 경로 차단)."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 순수 유틸
# ══════════════════════════════════════════════════════════════════════════════════════

def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None. ``"1,234,567"`` 같은 천단위 구분자도 흡수한다."""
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


def _median(values: Sequence[float]) -> float:
    ordered = sorted(values)
    size = len(ordered)
    mid = size // 2
    return ordered[mid] if size % 2 else (ordered[mid - 1] + ordered[mid]) / 2.0


# 키처럼 보이는 긴 토큰(data.go.kr 키는 base64 계열 40~100자 · `+/=` 또는 그 퍼센트 인코딩 포함).
# 게이트웨이 오류 메시지에 요청 URL 이 섞여 들어오는 경우를 대비한 마지막 방어선이다 — 사유는 남기되
# 비밀은 남기지 않는다. ⚠️ `_`·`-` 는 문자군에서 뺀다: 게이트웨이 오류코드가
# ``SERVICE_KEY_IS_NOT_REGISTERED_ERROR`` 같은 밑줄 열거형이라, 넣으면 **진단 문자열까지 가려진다**.
_SECRETISH_TOKEN = re.compile(r"[A-Za-z0-9+/%=]{20,}")


def redact_secretish(text: str) -> str:
    """길이 20 이상의 키 같은 토큰을 ``[REDACTED]`` 로 치환(한글 사유는 그대로 남는다)."""
    return _SECRETISH_TOKEN.sub("[REDACTED]", text)


def normalize_service_key(raw: str) -> str:
    """data.go.kr 키 정규화 — **인코딩 키를 받아도 이중 인코딩되지 않게** 한 번 푼다.

    포털은 같은 키를 "Encoding"(``%2B`` 포함)/"Decoding"(``+`` 포함) 두 형태로 준다. 전송층이 다시
    URL 인코딩하므로 인코딩 형태를 그대로 쓰면 ``%252B`` 가 되어 **등록되지 않은 서비스키** 로 튕긴다.
    퍼센트 이스케이프가 보이면 한 번 풀어 디코딩 형태로 통일한다(이미 디코딩이면 그대로).
    """
    token = raw.strip()
    if re.search(r"%[0-9A-Fa-f]{2}", token):
        return unquote(token)
    return token


def slot_sort_key(slot: str) -> tuple[int, float, str]:
    """구간 토큰 정렬키. 숫자면 수치 순, 아니면 사전 순(인코딩을 가정하지 않는다)."""
    token = slot.strip()
    if token.isdigit():
        return (0, float(token), token)
    return (1, 0.0, token)


def _local_name(tag: str) -> str:
    return tag.rpartition("}")[2]


_AMOUNT_TAG = re.compile(r"^([a-z]*)usdamt(\d{2})$")
# 구간 신원 태그(소문자 비교). 문서 조사 기준이며 첫 라이브 콜에서 실제 태그와 대조한다.
_PERIOD_TAGS = frozenset({"priodyear", "priodmon", "prioddt"})


def month_window(today: date, months: int = WINDOW_MONTHS) -> tuple[str, str]:
    """조회 구간(``YYYYMM``) — 이번 달 포함 최근 ``months`` 개월."""
    end_total = today.year * 12 + (today.month - 1)
    start_total = max(end_total - max(months - 1, 0), 0)
    return (
        f"{start_total // 12:04d}{start_total % 12 + 1:02d}",
        f"{end_total // 12:04d}{end_total % 12 + 1:02d}",
    )


def shift_yymm(token: str, months: int) -> str | None:
    """``YYYYMM`` 토큰 이동(전년 동월 창). 형식이 다르면 None."""
    if len(token) != 6 or not token.isdigit():
        return None
    total = int(token[:4]) * 12 + (int(token[4:]) - 1) + months
    if total < 0:
        return None
    return f"{total // 12:04d}{total % 12 + 1:02d}"


def period_label(year: int, month: int, slot: str) -> str:
    """구간 라벨. **일자 범위를 지어내지 않는다** — 원문 토큰을 그대로 보여준다."""
    token = slot.strip()
    return f"{year:04d}-{month:02d} 순별 {token}" if token else f"{year:04d}-{month:02d} (구간 미표기)"


def period_note(semantics: str) -> str:
    """구간 의미 주석 — 화면이 "이 숫자가 어느 기간인지"를 정직하게 읽는다."""
    if semantics == SEMANTICS_CUMULATIVE:
        return "구간 = 해당 월 1일부터의 누적(데이터 판정)"
    if semantics == SEMANTICS_DISCRETE:
        return "구간 = 순별 개별 구간(데이터 판정)"
    return "구간 의미 미확정 — 누적/이산 판정 표본 부족(첫 라이브 콜 확정 대상)"


def _pct_change(value: float, prior: float) -> float | None:
    if prior <= 0.0:
        return None
    out = (value / prior - 1.0) * 100.0
    return out if math.isfinite(out) else None


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 요청 경로 (키는 이 층에 없다)
# ══════════════════════════════════════════════════════════════════════════════════════

def request_params(start_yymm: str, end_yymm: str) -> dict[str, str]:
    """구간 파라미터. 조사에서 확인된 2개만 보낸다 — 확인 안 된 파라미터를 추측해 붙이지 않는다.

    ⚠️ 페이지네이션(``numOfRows``/``pageNo``) 지원 여부는 미확인이다. 응답의 ``totalCount`` 를
    ``DatasetObservation.total_count`` 로 그대로 노출하므로, 첫 라이브에서 관측 레코드 수와
    어긋나면(잘림) 그때 파라미터를 추가한다.
    """
    return {"strtYymm": start_yymm, "endYymm": end_yymm}


def build_customs_fetch(
    api_key: str, *, timeout_sec: float = CUSTOMS_TIMEOUT_SEC
) -> Callable[[str, Mapping[str, str]], str]:
    """``(path, params) -> 응답 본문`` fetch 클로저. **키는 이 클로저 밖으로 나가지 않는다.**

    · 키는 쿼리 파라미터로 넘겨 전송층이 **한 번만** URL 인코딩하게 한다(``normalize_service_key``).
    · 예외는 ``CustomsFetchError(예외 클래스명[+HTTP 상태])`` 로 다시 던진다 — httpx 예외 문자열에는
      요청 URL 이 그대로 들어 있고(= 키 포함) 그것이 로그·표면 사유로 새면 비밀 유출이다.
    · **비-200 이라도 본문이 XML 이면 그대로 돌려준다**: 게이트웨이는 키 오류를 403 + XML 오류 봉투로
      주는데(실측 2026-08-02), 상태코드만 남기면 "왜 실패했는지"가 사라진다.
    """
    import httpx

    key = normalize_service_key(api_key)

    def _fetch(path: str, params: Mapping[str, str]) -> str:
        url = f"{CUSTOMS_BASE_URL}/{path}"
        query = {"serviceKey": key, **dict(params)}
        status: int | None = None
        try:
            with httpx.Client(timeout=timeout_sec) as http:
                response = http.get(url, params=query)
                status = response.status_code
                body = response.text
                if status == 200 or body.strip().startswith("<"):
                    return body
                response.raise_for_status()
                return body
        except Exception as exc:
            # 예외 **메시지를 버리는 것이 목적**이다(httpx 메시지 = 요청 URL = 키). 클래스명과 HTTP
            # 상태만 남긴다 — 진단은 되고 비밀은 새지 않는다. `from None` 으로 체인도 끊는다.
            detail = type(exc).__name__ if status is None else f"{type(exc).__name__},http={status}"
            raise CustomsFetchError(detail) from None

    return _fetch


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 파서 (네트워크 0 — fixture 로 테스트)
# ══════════════════════════════════════════════════════════════════════════════════════

# 게이트웨이 오류코드 → 사람이 읽고 바로 행동할 수 있는 사유. 목록에 없는 코드는 원문을 그대로 싣는다.
_GATEWAY_HINTS: dict[str, str] = {
    "SERVICE_KEY_IS_NOT_REGISTERED_ERROR": (
        "서비스키가 등록되지 않았다 — data.go.kr 활용신청 승인 대기이거나 키 문자열이 어긋났다"
        "(활용신청은 서비스별이라 다른 데이터셋은 정상일 수 있다 — 그래서 이 오류로 남은 "
        "데이터셋 조회를 중단하지 않는다)"
    ),
    "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR": "일일 트래픽 한도 초과",
    "NO_OPENAPI_SERVICE_ERROR": "해당 오픈API 서비스가 없거나 폐기됨 — 경로 확인 필요",
    "SERVICE_ACCESS_DENIED_ERROR": "서비스 접근 거부 — 활용신청 상태 확인 필요",
    "HTTP_ERROR": "게이트웨이 HTTP 오류",
}


def _gateway_error(root: ET.Element) -> tuple[str, str] | None:
    """게이트웨이 오류 봉투 판별 → ``(코드, 사유)``. 정상 응답이면 None.

    실측 형상(2026-08-02 · 무인증 probe): ``<OpenAPI_ServiceResponse><cmmMsgHeader><errMsg>CODE
    </errMsg><returnAuthMsg>한글</returnAuthMsg><returnReasonCode>30</returnReasonCode>``.
    """
    code: str | None = None
    message: str | None = None
    reason_code: str | None = None
    for element in root.iter():
        # 태그 대소문자는 비교 전에 낮춘다 — 표기 드리프트로 오류 봉투를 놓치면 그 응답을 "관측 0건"
        # 이라는 덜 유용한 사유로 읽게 된다(오류의 진짜 이유가 사라진다).
        name = _local_name(element.tag).lower()
        text = (element.text or "").strip()
        if not text:
            continue
        if name == "errmsg" and code is None:
            code = text
        elif name == "returnauthmsg" and message is None:
            message = text
        elif name == "returnreasoncode" and reason_code is None:
            reason_code = text
    if code is None:
        return None
    hint = _GATEWAY_HINTS.get(code)
    parts = [f"관세청 게이트웨이 오류 {code}"]
    if hint:
        parts.append(hint)
    if message:
        parts.append(redact_secretish(message)[:120])
    if reason_code:
        parts.append(f"reasonCode={reason_code}")
    return code, " · ".join(parts)


def _result_error(root: ET.Element) -> tuple[str, str] | None:
    """표준 ``<header><resultCode>`` 봉투에서 실패 코드 판별. 정상(00)/부재면 None."""
    code: str | None = None
    message: str | None = None
    for element in root.iter():
        name = _local_name(element.tag).lower()
        text = (element.text or "").strip()
        if name == "resultcode" and code is None and text:
            code = text
        elif name == "resultmsg" and message is None and text:
            message = text
    if code is None or code.strip("0") == "":     # "00"/"0" = 정상
        return None
    detail = redact_secretish(message)[:120] if message else ""
    return code, f"관세청 응답 실패 resultCode={code}" + (f": {detail}" if detail else "")


def _int_or_none(value: str | None) -> int | None:
    if value is None:
        return None
    token = value.strip()
    if not token or not token.lstrip("-").isdigit():
        return None
    return int(token)


def parse_trade_response(xml_text: str, *, dataset: CustomsDataset) -> ParsedTradeResponse:
    """관세청 순별 실적 XML → 구간 레코드.

    **봉투를 가정하지 않는다** — 금액 열(``*UsdAmt\\d\\d``)을 자식으로 가진 원소를 레코드로 본다.
    ``<response><body><items><item>`` 이든 다른 형태든 같은 결과가 나온다(형상 변경 내성).
    """
    if not isinstance(xml_text, str) or not xml_text.strip():
        return ParsedTradeResponse((), "관세청 응답이 비어 있다.", None, 0, None, None)
    try:
        root = ET.fromstring(xml_text)
    except ET.ParseError as exc:
        return ParsedTradeResponse(
            (), f"관세청 응답 XML 파싱 실패({type(exc).__name__}).", None, 0, None, None,
        )

    gateway = _gateway_error(root)
    if gateway is not None:
        code, reason = gateway
        log.warning("customs_gateway_error", extra={"dataset": dataset.key, "code": code})
        return ParsedTradeResponse((), reason, code, 0, None, None)

    result = _result_error(root)
    if result is not None:
        code, reason = result
        return ParsedTradeResponse((), reason, code, 0, None, None)

    total_count: int | None = None
    records: list[CustomsRecord] = []
    prefixes: set[str] = set()
    dropped = 0
    for element in root.iter():
        if _local_name(element.tag).lower() == "totalcount" and total_count is None:
            total_count = _int_or_none(element.text)
        amounts: dict[str, float] = {}
        fields: dict[str, str] = {}
        period: dict[str, str] = {}
        has_amount_tag = False
        for child in element:
            tag = _local_name(child.tag)
            lowered = tag.lower()
            if lowered in _PERIOD_TAGS:
                # 태그 대소문자 드리프트에 파서가 죽지 않게 소문자로 받는다.
                period[lowered] = (child.text or "").strip()
                continue
            matched = _AMOUNT_TAG.match(lowered)
            if matched is None:
                continue
            has_amount_tag = True
            prefixes.add(matched.group(1))
            code = matched.group(2)
            value = _finite(child.text)
            if value is None or not (0.0 <= value <= MAX_AMOUNT_THOUSAND_USD):
                dropped += 1        # 결측("-")·음수·범위 밖 = 값이 아니다(0 으로 강등하지 않는다)
                continue
            amounts[code] = value
            fields[code] = tag
        if not has_amount_tag:
            continue
        year = _int_or_none(period.get("priodyear"))
        month = _int_or_none(period.get("priodmon"))
        # 첫 라이브 콜 실측(2026-08-03): ``priodMon`` 은 월(1~12)이 아니라 **YYYYMM**("202606")이다.
        # YYYYMM 이면 연도 자리가 ``priodYear`` 와 일치할 때만 월을 취한다(불일치 = 신원 불명 = 폐기).
        if month is not None and month > 12:
            yyyymm_year, yyyymm_month = divmod(month, 100)
            if 1 <= yyyymm_month <= 12 and (year is None or year == yyyymm_year):
                year = yyyymm_year if year is None else year
                month = yyyymm_month
        if year is None or month is None or not (1 <= month <= 12):
            dropped += 1            # 구간 신원이 없는 행은 시계열에 실을 수 없다
            continue
        records.append(
            CustomsRecord(
                year=year, month=month, slot=(period.get("prioddt") or "").strip(),
                amounts=amounts, fields=fields,
            )
        )

    prefix = sorted(prefixes)[0] if len(prefixes) == 1 else (
        "|".join(sorted(prefixes)) if prefixes else None
    )
    if not records:
        return ParsedTradeResponse(
            (), f"관세청 관측 0건(구간 레코드 미발견 · guard 로 {dropped}행 폐기).",
            None, dropped, prefix, total_count,
        )
    ordered = tuple(sorted(records, key=lambda r: (r.year, r.month, slot_sort_key(r.slot))))
    return ParsedTradeResponse(ordered, None, None, dropped, prefix, total_count)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 구간 의미 추론 (누적 vs 이산 — 지어내지 않고 데이터로 판정)
# ══════════════════════════════════════════════════════════════════════════════════════

def infer_period_semantics(records: Sequence[CustomsRecord]) -> tuple[str, str]:
    """``priodDt`` 가 누적인지 이산인지 데이터로 판정 → ``(판정, 근거 문자열)``.

    같은 달 안에서 첫 구간 대비 **마지막 구간**의 배율을 열마다 계산한다. 누적이면 마지막 구간이
    월 전체라 2~3배가 되고 반드시 단조증가한다. 이산이면 세 구간이 같은 규모(≈1배)다. 근거 수치를
    문자열로 함께 돌려주므로 화면·로그가 판정의 이유를 읽는다(믿으라고 하지 않는다).
    """
    by_month: dict[tuple[int, int], list[CustomsRecord]] = {}
    for record in records:
        by_month.setdefault((record.year, record.month), []).append(record)

    ratios: list[float] = []
    monotone_hits = 0
    monotone_total = 0
    complete_months = 0
    for key in sorted(by_month):
        month_records = sorted(by_month[key], key=lambda r: slot_sort_key(r.slot))
        if len(month_records) < MIN_SLOTS_FOR_INFERENCE:
            continue
        complete_months += 1
        for code, first_value in month_records[0].amounts.items():
            series = [record.amounts.get(code) for record in month_records]
            if any(value is None for value in series) or first_value <= 0.0:
                continue
            values = [float(value) for value in series if value is not None]
            ratios.append(values[-1] / first_value)
            monotone_total += 1
            if all(values[i] <= values[i + 1] for i in range(len(values) - 1)):
                monotone_hits += 1

    if not ratios:
        return (
            SEMANTICS_UNDETERMINED,
            f"완결 월(구간 {MIN_SLOTS_FOR_INFERENCE}개 이상) 표본 0 — 구간 의미를 판정할 근거가 없다.",
        )
    median_ratio = _median(ratios)
    monotone_share = monotone_hits / monotone_total if monotone_total else 0.0
    detail = (
        f"완결 월 {complete_months}개 · 비교열 {len(ratios)}개 · 마지막/첫 구간 배율 중앙값 "
        f"{median_ratio:.2f} · 단조증가 비율 {monotone_share:.2f}"
    )
    if median_ratio >= CUMULATIVE_RATIO_MIN and monotone_share >= MONOTONE_SHARE_MIN:
        return SEMANTICS_CUMULATIVE, f"누적 판정({detail})."
    if median_ratio <= DISCRETE_RATIO_MAX:
        return SEMANTICS_DISCRETE, f"이산 판정({detail})."
    return SEMANTICS_UNDETERMINED, f"판정 보류({detail}) — 누적/이산 경계 사이."


def combine_semantics(verdicts: Sequence[tuple[str, str]]) -> tuple[str, str]:
    """데이터셋별 판정 합의. 어긋나면 **한쪽을 고르지 않고** UNDETERMINED 로 남긴다."""
    decided = {verdict for verdict, _ in verdicts if verdict != SEMANTICS_UNDETERMINED}
    if len(decided) == 1:
        verdict = next(iter(decided))
        reasons = [reason for value, reason in verdicts if value == verdict]
        return verdict, reasons[0] if reasons else period_note(verdict)
    if len(decided) > 1:
        return (
            SEMANTICS_UNDETERMINED,
            f"데이터셋 간 구간 판정 불일치({'·'.join(sorted(decided))}) — 한쪽을 고르지 않는다.",
        )
    reasons = [reason for _, reason in verdicts]
    return SEMANTICS_UNDETERMINED, reasons[0] if reasons else period_note(SEMANTICS_UNDETERMINED)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 조립 (순수 — provider 없이도 테스트된다)
# ══════════════════════════════════════════════════════════════════════════════════════

def latest_record(records: Sequence[CustomsRecord]) -> CustomsRecord | None:
    if not records:
        return None
    return max(records, key=lambda r: (r.year, r.month, slot_sort_key(r.slot)))


def match_prior_year(
    records: Sequence[CustomsRecord], target: CustomsRecord
) -> CustomsRecord | None:
    """전년 **같은 달·같은 구간** 레코드. 구간 의미가 미확정이어도 이 대조는 성립한다."""
    for record in records:
        if (
            record.year == target.year - 1
            and record.month == target.month
            and record.slot.strip() == target.slot.strip()
        ):
            return record
    return None


def _label_for(dataset: CustomsDataset, code: str) -> tuple[str | None, str]:
    label = dataset.slot_labels.get(code)
    if label is None:
        return None, LABEL_UNKNOWN
    status = LABEL_CONFIRMED if code in dataset.confirmed_slots else LABEL_ASSUMED
    return label, status


def build_slot_rows(
    dataset: CustomsDataset,
    current: CustomsRecord | None,
    prior: CustomsRecord | None,
    *,
    prior_blank_reason: str | None = None,
) -> tuple[SlotRow, ...]:
    """슬롯 행 조립 + 순위. **라벨 미확인 슬롯은 순위에서 제외**한다(총계일 수 있어 섞지 않는다)."""
    codes = set()
    if current is not None:
        codes |= set(current.amounts)
    if prior is not None:
        codes |= set(prior.amounts)

    rows: list[SlotRow] = []
    for code in sorted(codes):
        label, label_status = _label_for(dataset, code)
        value = current.amounts.get(code) if current else None
        prior_value = prior.amounts.get(code) if prior else None
        yoy = (
            _pct_change(value, prior_value)
            if value is not None and prior_value is not None else None
        )
        reasons: list[str] = []
        if value is None:
            reasons.append("이번 구간 값 없음")
        if prior_value is None:
            reasons.append(prior_blank_reason or "전년 동일 구간 관측 없음 — 전년비 산출 불가")
        elif yoy is None and value is not None:
            reasons.append("전년 값이 0 이하 — 전년비 산출 불가")
        if label is None:
            reasons.append("슬롯 라벨 미확인(첫 라이브 콜 확정 대상)")
        rows.append(
            SlotRow(
                code=code, label=label, label_status=label_status,
                field=(current.fields.get(code) if current else None)
                or (prior.fields.get(code) if prior else None),
                value=_round(value, 3), prior_value=_round(prior_value, 3),
                yoy_pct=_round(yoy, 2),
                is_total=(dataset.total_slot is not None and code == dataset.total_slot),
                rank=None,
                blank_reason=" · ".join(reasons) if reasons else None,
            )
        )

    rankable = [
        row for row in rows
        if row.label_status == LABEL_CONFIRMED and not row.is_total and row.value is not None
    ]
    ranking = {
        row.code: index + 1
        for index, row in enumerate(sorted(rankable, key=lambda r: -(r.value or 0.0)))
    }
    ranked = tuple(replace(row, rank=ranking.get(row.code)) for row in rows)
    # 표시 순서 = 총계 → 순위 → 나머지(코드 순). 소비자가 정렬을 다시 하지 않아도 되게 한다.
    return tuple(
        sorted(
            ranked,
            key=lambda r: (0 if r.is_total else 1, r.rank if r.rank is not None else 10**6, r.code),
        )
    )


def build_dataset_observation(
    dataset: CustomsDataset,
    *,
    current: ParsedTradeResponse,
    prior: ParsedTradeResponse | None,
) -> DatasetObservation:
    """파싱 결과 → 데이터셋 관측 1건. 값이 없어도 **행과 사유는 남는다**."""
    semantics, semantics_reason = infer_period_semantics(current.records)
    slots_by_month: dict[str, int] = {}
    for record in current.records:
        slots_by_month[record.month_label] = slots_by_month.get(record.month_label, 0) + 1

    latest = latest_record(current.records)
    if latest is None:
        return DatasetObservation(
            key=dataset.key, name=dataset.name, flow=dataset.flow, dimension=dataset.dimension,
            status=STATUS_EMPTY,
            period_year=None, period_month=None, period_slot=None,
            period_label=None, prior_period_label=None,
            period_semantics=semantics, period_semantics_reason=semantics_reason,
            rows=(), field_prefix=current.field_prefix, n_records=0,
            n_prior_records=len(prior.records) if prior else 0,
            total_count=current.total_count, slots_by_month=slots_by_month,
            blank_reason=current.error or "관측 없음(사유 미상).",
        )

    prior_record = match_prior_year(prior.records, latest) if prior else None
    prior_reason: str | None = None
    if prior is None:
        prior_reason = "전년 구간을 조회하지 않았다 — 전년비 산출 불가"
    elif prior.error:
        prior_reason = f"전년 구간 조회 실패({prior.error})"
    elif prior_record is None:
        prior_reason = "전년 동일 구간 관측 없음 — 전년비 산출 불가"

    rows = build_slot_rows(dataset, latest, prior_record, prior_blank_reason=prior_reason)
    notes: list[str] = []
    if current.dropped:
        notes.append(f"guard 로 {current.dropped}행 폐기(결측/음수/범위)")
    if current.total_count is not None and current.total_count > len(current.records):
        notes.append(
            f"totalCount {current.total_count} > 관측 {len(current.records)} — 응답 잘림 의심"
            "(페이지네이션 파라미터 확인 대상)"
        )
    unlabeled = sum(1 for row in rows if row.label is None)
    if unlabeled:
        notes.append(f"라벨 미확인 슬롯 {unlabeled}개는 순위에서 제외")
    if prior_reason:
        notes.append(prior_reason)

    priced = any(row.value is not None for row in rows)
    return DatasetObservation(
        key=dataset.key, name=dataset.name, flow=dataset.flow, dimension=dataset.dimension,
        status=STATUS_OBSERVED if priced else STATUS_EMPTY,
        period_year=latest.year, period_month=latest.month, period_slot=latest.slot,
        period_label=period_label(latest.year, latest.month, latest.slot),
        prior_period_label=(
            period_label(prior_record.year, prior_record.month, prior_record.slot)
            if prior_record else None
        ),
        period_semantics=semantics, period_semantics_reason=semantics_reason,
        rows=rows, field_prefix=current.field_prefix, n_records=len(current.records),
        n_prior_records=len(prior.records) if prior else 0,
        total_count=current.total_count, slots_by_month=slots_by_month,
        blank_reason=" · ".join(notes) if notes else None,
    )


def _blank_dataset(dataset: CustomsDataset, reason: str) -> DatasetObservation:
    return DatasetObservation(
        key=dataset.key, name=dataset.name, flow=dataset.flow, dimension=dataset.dimension,
        status=STATUS_EMPTY,
        period_year=None, period_month=None, period_slot=None,
        period_label=None, prior_period_label=None,
        period_semantics=SEMANTICS_UNDETERMINED,
        period_semantics_reason=period_note(SEMANTICS_UNDETERMINED),
        rows=(), field_prefix=None, n_records=0, n_prior_records=0, total_count=None,
        slots_by_month={}, blank_reason=reason,
    )


def build_highlights(
    observations: Sequence[DatasetObservation], *, semantics: str,
) -> tuple[TradeHighlight, ...]:
    """1면 지표 조립. 대상 슬롯이 없으면 **행을 지우지 않고** 사유를 남긴다."""
    by_key = {observation.key: observation for observation in observations}
    out: list[TradeHighlight] = []
    for key, name, dataset_key, slot in HIGHLIGHTS:
        observation = by_key.get(dataset_key)
        row = None
        if observation is not None:
            row = next((item for item in observation.rows if item.code == slot), None)
        if observation is None or row is None:
            reason = f"{dataset_key} 데이터셋에서 슬롯 {slot} 관측 없음."
            if observation is not None and observation.blank_reason:
                reason = f"{reason} ({observation.blank_reason})"
            out.append(
                TradeHighlight(
                    key=key, name=name, dataset_key=dataset_key, slot=slot,
                    label=None, label_status=LABEL_UNKNOWN,
                    value=None, prior_value=None, yoy_pct=None, unit=UNIT_LABEL,
                    period_label=observation.period_label if observation else None,
                    prior_period_label=None, period_semantics=semantics,
                    blank_reason=reason,
                )
            )
            continue
        out.append(
            TradeHighlight(
                key=key, name=name, dataset_key=dataset_key, slot=slot,
                label=row.label, label_status=row.label_status,
                value=row.value, prior_value=row.prior_value, yoy_pct=row.yoy_pct,
                unit=UNIT_LABEL, period_label=observation.period_label,
                prior_period_label=observation.prior_period_label,
                period_semantics=semantics, blank_reason=row.blank_reason,
            )
        )
    return tuple(out)


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. Provider
# ══════════════════════════════════════════════════════════════════════════════════════

class CustomsTradeProvider:
    """관세청 순별 수출입 1회 관측 조립기. 데이터셋별 실패 격리 + 벽시계 예산.

    ``fetch`` 는 **필수 주입**(계약: ``fetch(path, params) -> XML 본문``). ``None`` 이면 키 미설정
    상태로 보고 ``NOT_CONFIGURED`` 를 낸다 — 값을 지어내지 않는다.

    ⚠️ ``budget_sec`` = 이 축 전체의 조회 예산이다. 호출자(러너의 surface export)는 한 스레드에서
    스냅샷을 조립하므로, 8콜이 각자 타임아웃까지 늘어지면 **표면 스냅샷 전체가 그만큼 늦는다**.
    예산을 넘기면 남은 데이터셋은 조회하지 않고 사유를 남긴다(다음 TTL 만료 때 재시도).
    """

    def __init__(
        self,
        *,
        fetch: Callable[[str, Mapping[str, str]], str] | None,
        datasets: Sequence[CustomsDataset] = DATASETS,
        window_months: int = WINDOW_MONTHS,
        not_configured_reason: str = NOT_CONFIGURED_REASON,
        budget_sec: float = SNAPSHOT_BUDGET_SEC,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._fetch = fetch
        self._datasets = tuple(datasets)
        self._window_months = window_months
        self._not_configured_reason = not_configured_reason
        self._budget_sec = budget_sec
        self._clock = clock

    def snapshot(self, *, now: datetime | None = None) -> CustomsTradeSnapshot:
        moment = now if now is not None else utc_now()
        as_of = moment.astimezone(UTC).isoformat()
        if self._fetch is None:
            blanks = tuple(
                _blank_dataset(dataset, self._not_configured_reason) for dataset in self._datasets
            )
            blank_highlights = build_highlights(blanks, semantics=SEMANTICS_UNDETERMINED)
            return CustomsTradeSnapshot(
                status=STATUS_NOT_CONFIGURED, unit=UNIT_LABEL,
                period_semantics=SEMANTICS_UNDETERMINED,
                period_semantics_reason=period_note(SEMANTICS_UNDETERMINED),
                # 헤드라인 행은 키가 없어도 **사라지지 않는다** — 화면이 사유를 읽는다.
                headline=next(
                    (item for item in blank_highlights if item.key == HEADLINE_KEY), None
                ),
                highlights=blank_highlights,
                datasets=blanks, as_of=as_of,
                blank_reason=self._not_configured_reason,
            )

        today = date.fromisoformat(market_trading_date("KR", moment))
        start, end = month_window(today, self._window_months)
        prior_start, prior_end = shift_yymm(start, -12), shift_yymm(end, -12)

        started = self._clock()
        stop_reason: str | None = None
        observations: list[DatasetObservation] = []
        for dataset in self._datasets:
            if stop_reason is None and self._budget_sec > 0.0 and (
                self._clock() - started
            ) > self._budget_sec:
                stop_reason = (
                    f"조회 예산({self._budget_sec:.0f}s) 초과 — 남은 데이터셋을 이번 갱신에서 "
                    "건너뛰었다(표면 스냅샷 지연 방지 · 다음 갱신에서 재시도)."
                )
            if stop_reason is not None:
                observations.append(_blank_dataset(dataset, stop_reason))
                continue

            current = self._observe(dataset, start, end)
            prior: ParsedTradeResponse | None = None
            if current.records and prior_start and prior_end:
                # 이번 구간이 없으면 전년 조회는 낭비다 — 콜을 아끼고 사유만 남긴다.
                prior = self._observe(dataset, prior_start, prior_end)
            observations.append(
                build_dataset_observation(dataset, current=current, prior=prior)
            )

        semantics, semantics_reason = combine_semantics(
            [
                (observation.period_semantics, observation.period_semantics_reason)
                for observation in observations
            ]
        )
        highlights = build_highlights(observations, semantics=semantics)
        headline = next((item for item in highlights if item.key == HEADLINE_KEY), None)
        priced = any(observation.status == STATUS_OBSERVED for observation in observations)
        return CustomsTradeSnapshot(
            status=STATUS_OBSERVED if priced else STATUS_EMPTY, unit=UNIT_LABEL,
            period_semantics=semantics, period_semantics_reason=semantics_reason,
            headline=headline, highlights=highlights, datasets=tuple(observations),
            as_of=as_of,
            blank_reason=(
                None if priced
                else "전 데이터셋 결손 — 각 데이터셋의 blank_reason 을 확인한다(값을 지어내지 않는다)."
            ),
        )

    def _observe(
        self, dataset: CustomsDataset, start_yymm: str, end_yymm: str
    ) -> ParsedTradeResponse:
        """데이터셋 1콜 조회+파싱. 예외는 그 축 안에서 죽는다(한 축 실패가 나머지를 죽이지 않는다)."""
        params = request_params(start_yymm, end_yymm)
        try:
            body = self._fetch(dataset.path, params) if self._fetch else ""
        except CustomsFetchError as exc:
            return ParsedTradeResponse(
                (), f"관세청 조회 실패({exc}).", None, 0, None, None,
            )
        except Exception as exc:
            log.debug(
                "customs_fetch_failed",
                extra={"dataset": dataset.key, "error": type(exc).__name__},
            )
            return ParsedTradeResponse(
                (), f"관세청 조회 실패({type(exc).__name__}).", None, 0, None, None,
            )
        return parse_trade_response(body, dataset=dataset)


__all__ = [
    "CUMULATIVE_RATIO_MIN",
    "CUSTOMS_BASE_URL",
    "CUSTOMS_SOURCE",
    "CUSTOMS_TIMEOUT_SEC",
    "CUSTOMS_TRADE_SCHEMA",
    "DATASETS",
    "DISCRETE_RATIO_MAX",
    "HEADLINE_KEY",
    "HIGHLIGHTS",
    "LABEL_ASSUMED",
    "LABEL_CONFIRMED",
    "LABEL_UNKNOWN",
    "MAX_AMOUNT_THOUSAND_USD",
    "MIN_SLOTS_FOR_INFERENCE",
    "MONOTONE_SHARE_MIN",
    "NOT_CONFIGURED_REASON",
    "SEMANTICS_CUMULATIVE",
    "SEMANTICS_DISCRETE",
    "SEMANTICS_UNDETERMINED",
    "SNAPSHOT_BUDGET_SEC",
    "STATUS_EMPTY",
    "STATUS_NOT_CONFIGURED",
    "STATUS_OBSERVED",
    "UNIT_LABEL",
    "WINDOW_MONTHS",
    "CustomsDataset",
    "CustomsFetchError",
    "CustomsRecord",
    "CustomsTradeProvider",
    "CustomsTradeSnapshot",
    "DatasetObservation",
    "ParsedTradeResponse",
    "SlotRow",
    "TradeHighlight",
    "build_customs_fetch",
    "build_dataset_observation",
    "build_highlights",
    "build_slot_rows",
    "combine_semantics",
    "infer_period_semantics",
    "latest_record",
    "match_prior_year",
    "month_window",
    "normalize_service_key",
    "parse_trade_response",
    "period_label",
    "period_note",
    "redact_secretish",
    "request_params",
    "shift_yymm",
    "slot_sort_key",
]
