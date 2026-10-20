"""KRX Open API KOSPI200 옵션 체인 일별 — 한 거래일의 옵션 일별매매(`drv/opt_bydd_trd`)에서 KOSPI200 **월물 정규장** 종목(행사가)마다
한 행, 같은 날 KOSPI 계열 지수 일별(`idx/kospi_dd_trd`)의 코스피 200 종가를 기초자산 값으로 붙여 lake ``options_chain.v1``
(``source_id = krx_open_api``, `stock_domain::canonical::options_chain`) 행을 만든다(`plan/impl/DESK-1018.md` §5.6).

이 모듈은 **순수 부분**이다(휠·네트워크 없이 시험한다 — `tests/unit/test_options_chain_job.py`): 원문 해석 · 행 만들기 · 호출 원장 ·
백필 커서 · 키 거절 표지. 호출(`krx_daily.fetch_block` — 헤더 ``AUTH_KEY``, 오류 판정)과 커밋은 job
(`scripts/ops/data_jobs/options_chain.py`)이 한다.

원천 필드(KRX Open API 옵션 일별매매, 값은 전부 문자열 — 이 표가 해석의 전부다):

| 필드 | 열 | 근거 |
|---|---|---|
| ``BAS_DD`` | 요청일 대조 | 실호출(`krx_market_context.py:7-11`, 2026-09-24 16,724행) |
| ``PROD_NM`` | 월물만 고름(``코스피200 옵션``) | 같음 |
| ``RGHT_TP_NM`` | ``right`` (CALL·PUT) | 같음 |
| ``ISU_NM`` | 월물 ``YYYYMM`` · 행사가 · 정규/야간 꼬리 | 같음(`tests/unit/test_stockbot_io_market_context.py:1206` 모양 "코스피200 C 202610   745.0 (정규)") |
| ``ISU_CD`` | ``exchange_code`` | 같은 시험 견본의 필드 |
| ``ACC_TRDVOL`` | ``volume`` (계약) | 실호출 |
| ``ACC_OPNINT_QTY`` | ``open_interest`` (계약) | KRX 명세 필드 — lake 실가동 행으로 확인(features ``kr_opt_k200_put_oi`` 2026-10 HEALTHY, 표본 2,538행) |
| ``IMP_VOLT`` | ``iv_raw`` (KRX 표기 그대로, % 로 보이나 단위 문서 없음) | KRX 명세 필드 — lake 실가동 행으로 확인(``kr_opt_k200m_*_iv_vw`` HEALTHY) |
| ``TDD_CLSPRC`` · ``TDD_OPNPRC`` · ``TDD_HGPRC`` · ``TDD_LWPRC`` | 종가·시가·고가·저가 | **옵션 응답에서는 미확인** — 주식 보드(`krx_daily.py`)의 같은 이름. 응답에 필드가 없으면 그 열은 ``FIELD_ABSENT`` + 품질 DEGRADED 이고 ``--dry-run`` 의 필드 집계가 그 사실을 보인다 |

기초자산(코스피 200 종가): `idx/kospi_dd_trd` 의 ``IDX_NM`` = :data:`K200_INDEX_NAME` 행의 ``CLSPRC_IDX``. 엔드포인트와
``CLSPRC_IDX`` 는 저장소가 쓰는 것(`krx_benchmark_daily.py:11-15`, ``코스피`` 행)이고 **코스피 200 의 지수명 표기는 미확인**이다 —
그 행이 없으면 ``underlying_raw`` = NULL + ``UNDERLYING_ABSENT``(품질 DEGRADED), 지어내지 않는다. ``--dry-run`` 이 그날 응답의
지수명 목록을 남긴다.

행 규칙:

* 월물(``코스피200 옵션``)의 **정규장** 행만. ``(야간)`` 꼬리 행은 세고 버린다(야간 거래가 따로 오는 것은 2025-06 부터).
  꼬리가 없는 행은 그날 응답에 ``(정규)``·``(야간)`` 꼬리가 하나도 없을 때만 정규장으로 읽는다(옛 날짜 — ``(정규)`` 꼬리는
  2023-10-04 까지 실측) — 꼬리 있는 행과 없는 행이 섞인 날은 오류다(어느 쪽인지 지어내지 않는다).
* 위클리·미니·코스닥150 은 이 판본에 담지 않는다(행 수만 센다). 월물 행이 하나도 없는데 응답에 행이 있으면 오류 — 상품
  이름이 바뀐 것일 수 있다(0 이나 빈 체인으로 접지 않는다). 응답 0행 = 휴장 또는 아직 발행 전(그날 행 없음 + 사유).
* ``ISU_NM`` 이 모양에 맞지 않거나 C/P 가 ``RGHT_TP_NM`` 과 다르거나, 같은 (월물, 행사가, 옆)이 두 번 오거나, ``BAS_DD`` 가
  요청일이 아니면 그날 전체가 오류다.
* 값: ``""``·``-`` = ``SOURCE_BLANK``, 필드 자체가 없으면 ``FIELD_ABSENT``, 가격·IV·기초자산의 ``0`` = ``SOURCE_ZERO``(옵션
  가격 0 은 값이 아니다), 거래량·미결제의 0 은 값 0. 숫자의 천 단위 쉼표는 뗀다. 이 응답에 없는 열(호가·이론가·그릭스·미결제
  증감)은 ``NOT_IN_SOURCE``.
* 소수 열은 행 하나에 한 척도(``decimal_scale`` = 그 행 소수 자리의 최댓값, 9 이하).

시각: ``available_at_ns`` = 두 응답 중 늦은 수신(그날 체인이 알려진 때 — 백필이면 백필 시각), ``ingested_at_ns`` = 커밋 직전.
``source_revision`` = 두 응답의 계보(``krx_openapi:<날>:<엔드포인트>:<sha256>``)를 ``|`` 로.

**KRX Open API 이용약관 조건**(약관 확인 = `docs/research/2026-10-18-source-terms-addendum.md` K3, 리드 10-18 구속 조건 — 코드와
화면에 그대로 둔다):

* 제8조④ 키 하나당 하루(0~24시) 10,000회 이하 → :class:`KrxCallLedger` 가 KST 날짜별로 **센다**(추정하지 않는다): 호출 **전에**
  하나를 예약하고 파일에 쓴다(죽어도 쓴 것으로 남는다 — 안전한 쪽). 상한 = :data:`DAILY_CALL_BUDGET` [U], 백필과 일별이
  같은 원장을 쓴다. 다 쓰면 그 실행은 멈추고 커서를 남긴다.
* 제11조③ 키가 끝나면 받은 정보를 쓸 수 없다 → KRX 가 답하고 거절하면(`krx_daily.KrxAnswerRefused`) 같은 실행에서 다시
  부르지 않고 :class:`KeyRefusal` 표지를 남긴다 — 표지가 있는 동안 job 은 부르지 않는다(사람이 키를 확인하고 표지를 지운다).
* 제10조③ 화면에 "한국거래소 통계정보" 표기 → 서버 읽기 모델이 값과 함께 보낸다(`surface_http/options_chain.rs`).
* 제6조②·제11조② 비상업·제3자 제공 금지 → 개인 데스크 표시만, 내보내기·공유 경로를 두지 않는다.
* KRX MDC(data.krx.co.kr)·지수 사이트(index.krx.co.kr)는 약관이 금지 — 이 모듈은 Open API(data-dbg.krx.co.kr)만 쓴다.

판단 권한 0: 원천 값을 옮길 뿐 점수·판정을 만들지 않는다. 키는 헤더로만 가고 로그·예외·원장 어디에도 없다.
"""

from __future__ import annotations

import re
import time
from collections import Counter
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

from ...fsio import atomic_write_json, read_json
from ..base import RawPayload, as_text, source_revision

PROVIDER_ID = "krx_openapi"
PROVIDER_VERSION = "1.0.0"
#: ``options_chain.v1`` 의 ``source_id`` (`stock_domain::canonical::OPTIONS_SOURCE_KRX_DAILY`).
SOURCE_ID = "krx_open_api"
DATASET = "options_chain"
MARKET = "KR"
UNDERLYING = "K200"
OPTIONS_ENDPOINT = "drv/opt_bydd_trd"
INDEX_ENDPOINT = "idx/kospi_dd_trd"
#: 한 거래일 = 이 두 호출(순서대로).
ENDPOINTS = (OPTIONS_ENDPOINT, INDEX_ENDPOINT)
ROWS_KEY = "OutBlock_1"
#: KOSPI200 옵션 월물 상품명(실호출 `krx_market_context.py:7`).
MONTHLY = "코스피200 옵션"
#: 코스피 200 지수의 ``IDX_NM`` — **미확인 표기**(모듈 설명). 없으면 기초자산 칸이 ``UNDERLYING_ABSENT``.
K200_INDEX_NAME = "코스피 200"
INDEX_CLOSE_FIELD = "CLSPRC_IDX"
REGULAR, NIGHT = "정규", "야간"
#: ``코스피200 C 202610   745.0 (정규)`` — 옆 글자 · 월물 · 행사가 · (꼬리). 행사가 1,000 부터는 천 단위
#: 쉼표가 붙어 온다(``코스피200 C 202611 1,000.0 (야간)``, 2026-10-13 응답 — 쉼표를 받지 않아 그날부터 적재가 멈췄다).
ISU_NAME = re.compile(
    r"^코스피200\s+([CP])\s+(\d{6})\s+(\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?)(?:\s*\((정규|야간)\))?$"
)
BLANKS = frozenset({"", "-"})
#: KRX 옵션 일별매매가 2010-01-04 부터 있다(OPPINFO004, `backfill_krx_board.KRX_HISTORY_START`).
KRX_HISTORY_START = date(2010, 1, 4)
KST = timezone(timedelta(hours=9))
#: 행 하나의 소수 척도 상한(`stock_domain::canonical::OPTIONS_MAX_SCALE`).
MAX_SCALE = 9

#: KRX 약관 제8조④ = 키당 하루 10,000회. 이 job(백필 + 일별)의 하루 상한 [U] — 나머지 7,000 은 같은 키를 쓰는 다른 job
#: 몫(코드로 센 평일 정기 호출 ≤ 약 70회: ingest_daily KR 보드 2 × 놓친 세션 ≤ 5 × 08:15·09:20 두 번, market_context krx
#: 2 × 5 세션 × 두 번, analysis_universe KR 2~, ksd_slb ISIN 표 — 그리고 backfill_krx_board 같은 1회성 백필 ≈ 1,040)이다.
DAILY_CALL_BUDGET = 3_000
#: KRX 약관 제8조④ 의 키당 하루 상한 — :data:`DAILY_CALL_BUDGET` 이 넘을 수 없는 선.
from .krx_call_ledger import KRX_KEY_DAILY_LIMIT  # noqa: E402 — the key's limit, one constant
#: 한 거래일이 쓰는 호출 수(:data:`ENDPOINTS`) — 남은 예산이 이보다 적으면 그날을 시작하지 않는다(반쪽 날을 쓰지 않는다).
CALLS_PER_SESSION = len(ENDPOINTS)

LEDGER_SCHEMA = "krx_call_ledger.v1"
CURSOR_SCHEMA = "options_chain_backfill.v1"
REFUSAL_SCHEMA = "krx_key_refused.v1"


@dataclass(frozen=True, slots=True)
class FieldSpec:
    """원천 필드 하나 → ``options_chain.v1`` 열."""

    field: str
    column: str
    #: 값 종류: ``price``(> 0, 0 = SOURCE_ZERO) · ``iv``(같음) · ``count``(≥ 0 정수, 0 은 값).
    kind: str
    #: 근거 — ``live``(실호출·실가동 행으로 확인) · ``unconfirmed``(옵션 응답에서 본 적 없음).
    evidence: str


#: 해석하는 필드 전부(모듈 설명의 표).
FIELDS: tuple[FieldSpec, ...] = (
    FieldSpec("TDD_CLSPRC", "close_raw", "price", "unconfirmed"),
    FieldSpec("TDD_OPNPRC", "open_raw", "price", "unconfirmed"),
    FieldSpec("TDD_HGPRC", "high_raw", "price", "unconfirmed"),
    FieldSpec("TDD_LWPRC", "low_raw", "price", "unconfirmed"),
    FieldSpec("IMP_VOLT", "iv_raw", "iv", "live"),
    FieldSpec("ACC_TRDVOL", "volume", "count", "live"),
    FieldSpec("ACC_OPNINT_QTY", "open_interest", "count", "live"),
)
#: 이 응답에 없는 열(`stock_domain::canonical::KRX_DAILY_NOT_IN_SOURCE`).
NOT_IN_SOURCE = (
    "ask_raw",
    "bid_raw",
    "delta_raw",
    "gamma_raw",
    "open_interest_change",
    "rho_raw",
    "theoretical_raw",
    "theta_raw",
    "vega_raw",
)
#: 값 열 전부(이름순 — ``null_reasons`` 순서, `stock_domain::canonical::OPTIONS_VALUE_COLUMNS`).
VALUE_COLUMNS = (
    "ask_raw",
    "bid_raw",
    "close_raw",
    "delta_raw",
    "exchange_code",
    "gamma_raw",
    "high_raw",
    "iv_raw",
    "low_raw",
    "open_interest",
    "open_interest_change",
    "open_raw",
    "rho_raw",
    "theoretical_raw",
    "theta_raw",
    "underlying_raw",
    "vega_raw",
    "volume",
)
#: 소수 열(행의 ``decimal_scale`` 을 같이 쓴다).
DECIMAL_COLUMNS = ("close_raw", "open_raw", "high_raw", "low_raw", "iv_raw", "underlying_raw")


class ChainError(ValueError):
    """원문이 이 모듈의 규칙에 맞지 않는다(그날 전체 거부 — 위치 포함)."""


class BudgetSpent(RuntimeError):
    """오늘(KST) 호출 예산을 다 썼다 — 더 부르지 않는다."""


# ── 숫자 ──────────────────────────────────────────────────────────────────────


def decimal_of(text: str, where: str) -> Decimal:
    """``1,234.50`` → Decimal. 유한한 십진수가 아니면 :class:`ChainError`."""
    try:
        value = Decimal(text.replace(",", ""))
    except InvalidOperation as exc:
        raise ChainError(f"{where}: {text!r} 은 숫자가 아니다") from exc
    if not value.is_finite():
        raise ChainError(f"{where}: {text!r} 은 유한한 수가 아니다")
    return value


def places(value: Decimal) -> int:
    """소수 자리 수(끝의 0 은 세지 않는다 — ``745.0`` → 0, ``12.35`` → 2)."""
    exponent = value.normalize().as_tuple().exponent
    return max(0, -int(exponent)) if isinstance(exponent, int) else 0


def strike_milli_of(value: Decimal, where: str) -> int:
    """행사가 × 1000 — 정확히 떨어지지 않으면(소수 넷째 자리 이하) :class:`ChainError`."""
    milli = value * 1000
    if milli != milli.to_integral_value() or milli <= 0:
        raise ChainError(f"{where}: 행사가 {value} 를 1/1000 단위로 정확히 나타낼 수 없다")
    return int(milli)


def strike_text(strike_milli: int) -> str:
    """`stock_domain::canonical::option_strike_text` 와 같은 표기(``745000`` → ``745``, ``747500`` → ``747.5``)."""
    whole, part = divmod(strike_milli, 1000)
    if part == 0:
        return str(whole)
    return f"{whole}.{f'{part:03d}'.rstrip('0')}"


def series_id(expiry_month: str, right: str, strike_milli: int) -> str:
    """`stock_domain::canonical::option_series_id` — ``K200-202611-P-747.5``."""
    return (
        f"{UNDERLYING}-{expiry_month}-{'P' if right == 'PUT' else 'C'}-{strike_text(strike_milli)}"
    )


def row_id(series: str, session_iso: str, revision: int = 0) -> str:
    """`stock_domain::canonical::options_chain_row_id` — 일별 행(``D``)."""
    return f"{SOURCE_ID}:{series}:{session_iso}:D:r{revision}"


# ── 원문 해석 ─────────────────────────────────────────────────────────────────


@dataclass
class Cell:
    """원천 값 하나 — 값이거나(``value``) 빈 사유 코드(``reason``) 중 하나."""

    value: Decimal | int | None = None
    reason: str | None = None


@dataclass
class Series:
    """그날 월물 정규장 종목 하나(원문 그대로 해석한 값)."""

    expiry_month: str
    right: str
    strike_milli: int
    #: ``ISU_CD`` 원문(없으면 None + ``code_reason``).
    exchange_code: str | None
    code_reason: str | None
    #: :data:`FIELDS` 의 열 → 칸.
    cells: dict[str, Cell]


@dataclass
class DayChain:
    """한 거래일의 해석 결과."""

    session_iso: str
    series: list[Series] = field(default_factory=list)
    #: 상품별 행 수(월물 밖은 세기만 한다).
    products: Counter = field(default_factory=Counter)
    #: 월물 야간 행 수(담지 않음).
    night_rows: int = 0
    #: 이 판본이 담지 않은 것 · 비어 있던 것의 사유 줄.
    skipped: list[str] = field(default_factory=list)
    #: 월물 정규장 행에서 :data:`FIELDS` 필드가 있던 행 수(필드 집계 — dry-run 이 보인다).
    census: Counter = field(default_factory=Counter)
    #: 첫 월물 행의 필드 이름 전부.
    first_keys: list[str] = field(default_factory=list)
    #: ``ISU_NM`` 견본(처음 셋).
    name_samples: list[str] = field(default_factory=list)

    @property
    def empty(self) -> bool:
        """옵션 응답이 0행(휴장 또는 아직 발행 전)."""
        return not self.products


def _cell(row: Mapping[str, Any], spec: FieldSpec, where: str) -> Cell:
    if spec.field not in row:
        return Cell(reason="FIELD_ABSENT")
    text = as_text(row.get(spec.field))
    if text in BLANKS:
        return Cell(reason="SOURCE_BLANK")
    value = decimal_of(text, f"{where} {spec.field}")
    if spec.kind == "count":
        if value != value.to_integral_value() or value < 0:
            raise ChainError(f"{where} {spec.field}: {text!r} 은 0 이상 정수가 아니다")
        return Cell(value=int(value))
    if value == 0:
        return Cell(reason="SOURCE_ZERO")
    if value < 0:
        raise ChainError(f"{where} {spec.field}: {text!r} < 0")
    return Cell(value=value)


def _rows_of(
    body: Mapping[str, Any], endpoint: str, session_iso: str
) -> list[tuple[str, Mapping[str, Any]]]:
    rows = body.get(ROWS_KEY)
    if not isinstance(rows, list):
        raise ChainError(f"{endpoint}: {ROWS_KEY} 가 목록이 아니다")
    bas_dd = session_iso.replace("-", "")
    out = []
    for index, row in enumerate(rows):
        where = f"{endpoint}[{index}]"
        if not isinstance(row, Mapping):
            raise ChainError(f"{where}: 행이 객체가 아니다")
        if as_text(row.get("BAS_DD")) != bas_dd:
            raise ChainError(f"{where}: BAS_DD={row.get('BAS_DD')!r} — 요청일 {bas_dd} 이 아니다")
        out.append((where, row))
    return out


def parse_options(body: Mapping[str, Any], session_iso: str) -> DayChain:
    """옵션 일별매매 응답 → 그날 월물 정규장 체인(모듈 설명의 행 규칙). 규칙 위반은 :class:`ChainError`."""
    day = DayChain(session_iso)
    rows = _rows_of(body, OPTIONS_ENDPOINT, session_iso)
    monthly: list[tuple[str, Mapping[str, Any], re.Match[str]]] = []
    tails: Counter = Counter()
    for where, row in rows:
        product = as_text(row.get("PROD_NM"))
        day.products[product] += 1
        if product != MONTHLY:
            continue
        name = as_text(row.get("ISU_NM"))
        match = ISU_NAME.match(name)
        if match is None:
            raise ChainError(
                f"{where}: ISU_NM={name!r} 이 '코스피200 <C|P> <YYYYMM> <행사가> (정규|야간)' 모양이 아니다"
            )
        tails[match.group(4) or ""] += 1
        monthly.append((where, row, match))
    if not rows:
        day.skipped.append(f"{session_iso}: {OPTIONS_ENDPOINT} 0행 — 휴장 또는 아직 발행 전")
        return day
    if not monthly:
        raise ChainError(
            f"{OPTIONS_ENDPOINT}: {len(rows)}행 중 월물('{MONTHLY}') 행 없음 — 상품 이름이 바뀌었을 수 있다 "
            f"(상품 {sorted(day.products)})"
        )
    tagged = tails[REGULAR] + tails[NIGHT]
    if tagged and tails[""]:
        raise ChainError(
            f"{OPTIONS_ENDPOINT}: 월물 행에 정규/야간 꼬리 있는 행 {tagged} · 없는 행 {tails['']} 이 섞임 — "
            "정규장 행을 가를 수 없다"
        )
    seen: set[tuple[str, str, int]] = set()
    for where, row, match in monthly:
        letter, month, strike_text_, tail = match.groups()
        if tail == NIGHT:
            day.night_rows += 1
            continue
        right = as_text(row.get("RGHT_TP_NM"))
        if right not in ("CALL", "PUT") or right[0] != letter:
            raise ChainError(f"{where}: RGHT_TP_NM={right!r} 이 ISU_NM 의 {letter} 와 맞지 않는다")
        if not 1 <= int(month[4:]) <= 12:
            raise ChainError(f"{where}: 월물 {month} 이 달이 아니다")
        strike = strike_milli_of(decimal_of(strike_text_, f"{where} ISU_NM 행사가"), where)
        key = (month, right, strike)
        if key in seen:
            raise ChainError(f"{where}: {month} {right} {strike_text(strike)} 이 두 번 왔다")
        seen.add(key)
        if not day.first_keys:
            day.first_keys = sorted(str(k) for k in row)
        if len(day.name_samples) < 3:
            day.name_samples.append(as_text(row.get("ISU_NM")))
        cells = {spec.column: _cell(row, spec, where) for spec in FIELDS}
        for spec in FIELDS:
            if spec.field in row:
                day.census[spec.field] += 1
        if "ISU_CD" not in row:
            code, code_reason = None, "FIELD_ABSENT"
        else:
            text = as_text(row.get("ISU_CD"))
            code, code_reason = (None, "SOURCE_BLANK") if text in BLANKS else (text, None)
        day.series.append(Series(month, right, strike, code, code_reason, cells))
    others = {p: n for p, n in day.products.items() if p != MONTHLY}
    if others:
        day.skipped.append(
            f"{session_iso}: 월물 밖 상품은 담지 않음(이 판본 = KOSPI200 월물만) — "
            + " · ".join(f"{p or '이름 칸 빈 상품'} {n}행" for p, n in sorted(others.items()))
        )
    if day.night_rows:
        day.skipped.append(f"{session_iso}: 월물 야간 행 {day.night_rows} — 정규장만 담음")
    return day


def parse_k200_close(body: Mapping[str, Any], session_iso: str) -> tuple[Cell, list[str]]:
    """KOSPI 계열 지수 일별 응답 → 코스피 200 종가 칸 · 응답의 지수명 목록(dry-run 이 보인다)."""
    names: list[str] = []
    found: list[tuple[str, Mapping[str, Any]]] = []
    for where, row in _rows_of(body, INDEX_ENDPOINT, session_iso):
        name = as_text(row.get("IDX_NM"))
        names.append(name)
        if name == K200_INDEX_NAME:
            found.append((where, row))
    if len(found) > 1:
        raise ChainError(f"{INDEX_ENDPOINT}: '{K200_INDEX_NAME}' 행이 {len(found)}개")
    if not found:
        return Cell(reason="UNDERLYING_ABSENT"), names
    where, row = found[0]
    return _cell(row, FieldSpec(INDEX_CLOSE_FIELD, "underlying_raw", "price", "live"), where), names


# ── lake 행 ───────────────────────────────────────────────────────────────────


def _scaled(value: Decimal, scale: int) -> int:
    return int(value.scaleb(scale))


def chain_rows(
    day: DayChain,
    underlying: Cell,
    payloads: Sequence[RawPayload],
    *,
    ingested_at_ns: int,
) -> list[dict[str, Any]]:
    """해석한 하루 → ``options_chain.v1`` 행 dict(열 = 계약 스키마 열 + 계보 ``_rev``, 날짜 = ISO 문자열 —
    ``stockcore.rows_snapshot_commit`` 입력). ``payloads`` = 그날의 두 응답(옵션 · 지수)."""
    if not payloads:
        raise ChainError(f"{day.session_iso}: 응답 없이 행을 만들 수 없다")
    available = max(payload.fetched_at_ns for payload in payloads)
    if ingested_at_ns < available:
        raise ChainError(f"{day.session_iso}: 커밋 시각이 응답 수신보다 이르다")
    lineage = "|".join(
        source_revision(PROVIDER_ID, day.session_iso, payload) for payload in payloads
    )
    out: list[dict[str, Any]] = []
    for series in day.series:
        cells = dict(series.cells)
        cells["underlying_raw"] = underlying
        decimals = [cells[c].value for c in DECIMAL_COLUMNS if isinstance(cells[c].value, Decimal)]
        scale = max((places(value) for value in decimals), default=0)
        if scale > MAX_SCALE:
            raise ChainError(
                f"{day.session_iso} {series_id(series.expiry_month, series.right, series.strike_milli)}: "
                f"소수 {scale}자리 > {MAX_SCALE}"
            )
        reasons: dict[str, str] = dict.fromkeys(NOT_IN_SOURCE, "NOT_IN_SOURCE")
        values: dict[str, int | None] = dict.fromkeys(NOT_IN_SOURCE)
        for column, cell in cells.items():
            if cell.value is None:
                reasons[column] = cell.reason or "SOURCE_BLANK"
                values[column] = None
            elif isinstance(cell.value, Decimal):
                values[column] = _scaled(cell.value, scale)
            else:
                values[column] = int(cell.value)
        if series.exchange_code is None:
            reasons["exchange_code"] = series.code_reason or "SOURCE_BLANK"
        # G2-T4 1: no K200 close (absent, blank or 0 — the at-the-money strike stands on it) is
        # DEGRADED like an absent field; the job re-fetches a DEGRADED session in its catch-up.
        degraded = underlying.value is None or any(
            code == "FIELD_ABSENT" for code in reasons.values()
        )
        series_text = series_id(series.expiry_month, series.right, series.strike_milli)
        out.append(
            {
                "row_id": row_id(series_text, day.session_iso),
                "market": MARKET,
                "underlying": UNDERLYING,
                "instrument_id": series_text,
                "expiry_month": series.expiry_month,
                "right": series.right,
                "strike_milli": series.strike_milli,
                "exchange_code": series.exchange_code,
                "session_date": day.session_iso,
                "source_id": SOURCE_ID,
                "observed_at_ns": None,
                "decimal_scale": scale,
                **{
                    column: values.get(column)
                    for column in VALUE_COLUMNS
                    if column != "exchange_code"
                },
                "null_reasons": ";".join(
                    f"{column}={reasons[column]}" for column in sorted(reasons)
                ),
                "source_revision": lineage,
                "available_at_ns": available,
                "ingested_at_ns": ingested_at_ns,
                "quality": "DEGRADED" if degraded else "HEALTHY",
                "revision": 0,
                "supersedes": None,
                "_rev": lineage,
            }
        )
    return out


def census_lines(day: DayChain, index_names: Iterable[str]) -> list[str]:
    """dry-run 이 남기는 원문 모양 줄(값 없이 이름·건수만) — 미확인 필드를 한 번의 실행으로 가린다."""
    total = len(day.series)
    lines = [
        f"{day.session_iso}: 월물 정규장 {total}행 · 야간 {day.night_rows}행 · 상품 "
        + " · ".join(f"{p or '이름 칸 빈 상품'} {n}" for p, n in sorted(day.products.items()))
    ]
    for spec in FIELDS:
        lines.append(
            f"  필드 {spec.field} ({spec.evidence}) → {spec.column}: {day.census.get(spec.field, 0)}/{total}행에 있음"
        )
    if day.first_keys:
        lines.append(f"  첫 월물 행의 필드: {', '.join(day.first_keys)}")
    if day.name_samples:
        lines.append(f"  ISU_NM 견본: {' | '.join(day.name_samples)}")
    names = list(index_names)
    lines.append(
        f"  {INDEX_ENDPOINT} 지수명 {len(names)}개 — '{K200_INDEX_NAME}' "
        f"{'있음' if K200_INDEX_NAME in names else '없음(기초자산 칸 UNDERLYING_ABSENT)'}: {', '.join(names[:60])}"
    )
    return lines


# ── 호출 원장 · 백필 커서 · 키 거절 표지 ──────────────────────────────────────


def kst_day(at_ns: int) -> str:
    """KST 날짜(약관 제8조④ 의 "매일 0시~24시" — 한국거래소의 하루)."""
    return datetime.fromtimestamp(at_ns / 1_000_000_000, KST).date().isoformat()


class KrxCallLedger:
    """KRX Open API 호출 원장(``<state>/options_chain/krx_calls.json``) — KST 날짜별 사용량, 호출 **전에** 예약하고 쓴다.

    백필과 일별이 같은 파일을 쓴다(같은 잠금 아래 — 동시 실행 없음). 날이 바뀌면 0 부터. 원장에 키·URL·응답은 없다."""

    def __init__(
        self, path: Path, *, budget: int, now_ns: Callable[[], int] = time.time_ns
    ) -> None:
        if not 1 <= budget <= KRX_KEY_DAILY_LIMIT:
            raise ValueError(
                f"하루 호출 예산 {budget} 은 1..{KRX_KEY_DAILY_LIMIT}(KRX 약관 제8조④) 밖이다"
            )
        self.path = Path(path)
        self.budget = budget
        self._now_ns = now_ns
        document = read_json(self.path) if self.path.exists() else None
        if self.path.exists() and (
            not isinstance(document, dict) or document.get("schema") != LEDGER_SCHEMA
        ):
            raise ValueError(f"호출 원장을 읽을 수 없거나 다른 원장이다: {self.path}")
        self.calls_by_day: dict[str, int] = {
            str(k): int(v) for k, v in ((document or {}).get("calls_by_kst_day") or {}).items()
        }

    def used_today(self) -> int:
        return self.calls_by_day.get(kst_day(int(self._now_ns())), 0)

    def remaining(self) -> int:
        return max(0, self.budget - self.used_today())

    def reserve(self, endpoint: str) -> None:
        """하나를 예약하고 파일에 쓴다. 예산을 넘으면 아무것도 쓰지 않고 :class:`BudgetSpent`."""
        day = kst_day(int(self._now_ns()))
        used = self.calls_by_day.get(day, 0)
        if used + 1 > self.budget:
            raise BudgetSpent(
                f"KRX 호출 예산 소진 — {day} KST {used}/{self.budget}회({endpoint} 를 부르지 않음)"
            )
        self.calls_by_day[day] = used + 1
        # 지난 날은 30일만 남긴다(원장이 끝없이 자라지 않게).
        keep = sorted(self.calls_by_day)[-30:]
        self.calls_by_day = {d: self.calls_by_day[d] for d in keep}
        atomic_write_json(
            self.path,
            {
                "schema": LEDGER_SCHEMA,
                "scope": "KRX_OPENAPI_KEY — options_chain job(백필 + 일별)",
                "budget_per_kst_day": self.budget,
                "krx_key_daily_limit": KRX_KEY_DAILY_LIMIT,
                "calls_by_kst_day": dict(sorted(self.calls_by_day.items())),
            },
        )


@dataclass
class BackfillCursor:
    """백필 진행(``<state>/options_chain/krx_backfill.json``) — 최근에서 옛날로 걷는다.

    ``next_session`` = 다음에 받을 거래일(이 날과 그 앞, ``first_session`` 까지가 남은 일), None = 끝."""

    first_session: str
    next_session: str | None
    sessions_done: int = 0
    empty_sessions: list[str] = field(default_factory=list)
    updated_at: str | None = None

    @classmethod
    def load(cls, path: Path) -> BackfillCursor | None:
        document = read_json(path) if path.exists() else None
        if document is None:
            if path.exists():
                raise ValueError(f"백필 커서를 읽을 수 없다: {path}")
            return None
        if not isinstance(document, dict) or document.get("schema") != CURSOR_SCHEMA:
            raise ValueError(f"백필 커서가 다른 형식이다: {path}")
        return cls(
            first_session=str(document["first_session"]),
            next_session=document.get("next_session"),
            sessions_done=int(document.get("sessions_done") or 0),
            empty_sessions=[str(d) for d in document.get("empty_sessions") or []],
            updated_at=document.get("updated_at"),
        )

    def save(self, path: Path, now_ns: int) -> None:
        self.updated_at = datetime.fromtimestamp(now_ns / 1_000_000_000, KST).isoformat()
        atomic_write_json(
            path,
            {
                "schema": CURSOR_SCHEMA,
                "first_session": self.first_session,
                "next_session": self.next_session,
                "sessions_done": self.sessions_done,
                # 0행이던 거래일(앞 200개) — 달력과 원천이 어긋나는 날의 기록.
                "empty_sessions": self.empty_sessions[:200],
                "updated_at": self.updated_at,
            },
        )

    def pending(self, sessions_ascending: Sequence[date]) -> list[date]:
        """달력의 거래일 중 아직 남은 날, **최근 먼저**."""
        if self.next_session is None:
            return []
        last = date.fromisoformat(self.next_session)
        first = date.fromisoformat(self.first_session)
        return [d for d in reversed(sessions_ascending) if first <= d <= last]


class KeyRefusal:
    """KRX 가 답하고 거절한 기록(``<state>/options_chain/krx_key_refused.json``) — 있는 동안 job 은 부르지 않는다
    (약관 제11조③: 키가 끝났으면 받은 정보도 쓸 수 없다 — 그 판단은 사람 몫). 사람이 키를 확인한 뒤 파일을 지운다."""

    def __init__(self, path: Path) -> None:
        self.path = Path(path)

    def present(self) -> dict[str, Any] | None:
        document = read_json(self.path) if self.path.exists() else None
        if self.path.exists() and not isinstance(document, dict):
            return {
                "message": f"거절 표지 파일을 읽을 수 없다({self.path}) — 표지가 있는 것으로 본다"
            }
        return document

    def record(self, *, endpoint: str, http_status: int, detail: str | None, now_ns: int) -> None:
        atomic_write_json(
            self.path,
            {
                "schema": REFUSAL_SCHEMA,
                "endpoint": endpoint,
                "http_status": http_status,
                "detail": detail,
                "at": datetime.fromtimestamp(now_ns / 1_000_000_000, KST).isoformat(),
                "message": "KRX Open API 가 호출을 거절함 — 키 만료·해지·권한을 확인한 뒤 이 파일을 지운다(그 전까지 job 은 부르지 않음, "
                "약관 제11조③)",
            },
        )


__all__ = [
    "CALLS_PER_SESSION",
    "DAILY_CALL_BUDGET",
    "DATASET",
    "ENDPOINTS",
    "FIELDS",
    "INDEX_ENDPOINT",
    "K200_INDEX_NAME",
    "KRX_HISTORY_START",
    "KRX_KEY_DAILY_LIMIT",
    "OPTIONS_ENDPOINT",
    "SOURCE_ID",
    "BackfillCursor",
    "BudgetSpent",
    "Cell",
    "ChainError",
    "DayChain",
    "KeyRefusal",
    "KrxCallLedger",
    "Series",
    "census_lines",
    "chain_rows",
    "kst_day",
    "parse_k200_close",
    "parse_options",
    "row_id",
    "series_id",
    "strike_text",
]
