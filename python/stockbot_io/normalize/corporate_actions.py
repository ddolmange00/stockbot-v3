"""`events.v1` 원천 행 → `corporate_actions.v1` **1층(RAW_EVENT)** 행 — DAT-13 기업행위 원장.

4층 분리(IN-0027, `plan/impl/IMP-50-DATA.md` §14) 중 여기서 만드는 것은 1층(원천이 말한 조건)뿐이다. 2층 조정계수·3층
가격 정책(원가/수정 뷰·PIT·원천 대조)은 Rust `stock_data::adjust` 가 읽을 때 계산하고, 4층 계좌 변동은 실행·회계 소유다.
열 규칙의 정본은 `rust/stock-domain/src/canonical.rs` (`validate_corporate_action_row`)이고 lake 커밋 경계에서 다시
검사한다.

``ratio_num / ratio_den`` 의 뜻은 종류마다 고정(`CorporateActionKind` 문서):

* 주식수 종류(SPLIT·REVERSE_SPLIT·BONUS_ISSUE·CAPITAL_REDUCTION·RIGHTS) = **발행사 단위 이후 주식수 : 이전 주식수**
  (보통주). 거래소 기준가가 따르는 수다 — 주주 1주당 배정(자기주식 미배정, 특정 주주 무상소각)과 다를 수 있다.
* 액면교체 = 변경 전 액면 : 변경 후 액면(1주당 = 발행사 단위).

원천별 대응(쓰는 칸만 — 나머지는 원천 이벤트 payload 에 남는다):

| 원천 | 종류 | 칸 |
|---|---|---|
| ``dart_ds005`` 무상증자결정 | BONUS_ISSUE | 증자전 보통주 ``bfic_tisstk_ostk`` + 신주 ``nstk_ostk_cnt`` · 신주배정기준일 ``nstk_asstd`` |
| ``dart_ds005`` 감자결정 | CAPITAL_REDUCTION | 감자전·후 보통주 ``bfcr_tisstk_ostk``·``atcr_tisstk_ostk`` · 감자기준일 ``cr_std`` · 신주상장예정일 ``crsc_nstklstprd``(= 새 기준으로 거래되는 첫 날) |
| ``dart_ds005`` 유상증자결정 | RIGHTS(``ic_mthn`` 이 주주배정·주주우선공모 계열일 때만 — 제3자배정·일반공모는 권리락이 없어 행 없음 = 가격계수 1) | 증자전 보통주 + 신주 — 발행가·기준일은 이 보고서에 없다(DS005 응답 칸에 없음) |
| ``dart_ds005`` 유무상증자결정 | RIGHTS(``piic_`` 칸, 위 규칙) + BONUS_ISSUE(``fric_`` 칸, 신주배정기준일) — 한 공시 두 행(``action_id`` 끝 ``:piic``/``:fric``) | 무상 증자전 주식수 = 유상 증자전 + 유상 신주 |
| ``dart_ds005`` 회사분할결정 | SPINOFF(``ex_sm_r`` 이 인적분할일 때만) | 비율·날짜 없음(존속 분할비율 칸이 없다) |
| ``dart_ds005`` ``DART_I:주식분할결정``·``주식병합결정``(거래소공시 목록, 세부 API 없음) | 행 없음 | 비율 칸이 없다 — 예탁원 액면교체 행과의 **교차 확인** 재료(:func:`split_filing_crosscheck`) |
| ``dart_ds005`` ``DART_I:현금현물배당결정``(거래소공시 원문 표, ``providers.kr.dart_dividend``) | DIVIDEND(보통주 종목, ``배당종류`` 가 현금배당일 때만) | 1주당 배당금 보통주식(원, KRW) · 배당기준일 · 배당금지급 예정일자 — ex_date 없음(KR 배당락일 = 기준일 전 거래일, 거래소 달력을 가진 읽는 쪽이 정한다). 종류주식 배당금은 종목(우선주 클래스)을 공시가 말하지 않아 행 없음(예탁원 행이 클래스별로 있다) |
| ``kis_ksd`` 액면교체 | SPLIT / REVERSE_SPLIT | ``inter_bf_face_amt``·``inter_af_face_amt`` · 변경상장일 ``list_dt``(효력일) · 기준일 ``record_date`` |
| ``kis_ksd`` 무상증자 | BONUS_ISSUE | 증자전 ``tot_issue_stk_qty`` + 신주 ``issue_stk_qty`` · 권리락일 ``right_dt`` · 기준일 ``record_date`` |
| ``kis_ksd`` 유상증자 | RIGHTS | 확정발행가 ``fix_price``(원, "0" = 미확정 → 금액 없음) · 권리락일 ``right_dt`` · 기준일 · 비율 = 증자전 ``tot_issue_stk_qty`` + 신주 ``issue_stk_qty`` — 신주 수가 1주당 배정 % ``fix_rate`` 와 맞을 때만(최종 발행 수면 비율 없음, :data:`KSD_RIGHTS_ALLOCATION_FLOOR`) |
| ``kis_ksd`` 자본감소 | CAPITAL_REDUCTION | 상장일 ``list_dt``(효력일) · 기준일 — 비율 없음(감자율은 반올림된 주주 1주당 배수) |
| ``kis_ksd`` 합병·분할(회사분할·분할합병) | SPINOFF | 변경상장일 ``list_dt`` · 기준일 — 비율 없음(재상장 기준가는 시초가 결정) |
| ``kis_ksd`` 배당 | DIVIDEND(그 행의 종목 = 클래스별) | 기준일 ``record_date`` · 1주당 배당금 ``per_sto_divi_amt``(원, KRW — ``0``·빈칸 = 아직 모름, 금액 없음) · 지급일 ``divi_pay_dt`` — ex_date 없음(위 DART 와 같은 이유). 주식배당(``stk_divi_rate`` > 0)은 행 없음 + 사유(주식수 비율 원천 미확정) |
| ``kis_us_rights`` | DIVIDEND · DELIST | ``ca_title``·``div_lock_dt``(배당락)·``record_dt``·``pay_dt``·``delist_dt`` · 공표 ``anno_dt`` |
| ``massive_ca``(``/stocks/v1/splits``·``/stocks/v1/dividends``) | SPLIT / REVERSE_SPLIT · BONUS_ISSUE(``stock_dividend``) · DIVIDEND | ``split_from``·``split_to``·``execution_date``·``adjustment_type`` · ``cash_amount``·``currency``·``ex_dividend_date``·``record_date``·``pay_date`` |
| ``tiingo_actions``(Tiingo EOD 행의 ``splitFactor``·``divCash``) | SPLIT / REVERSE_SPLIT(주식수 비율로 읽히는 계수만) · DIVIDEND(배당락일만 — 통화를 말하지 않아 금액 없음) | ``splitFactor`` = 이후:이전 · ``date`` = ex-date |

**예탁원(KSD) 응답 칸**: 이름은 KIS 공식 저장소 ``examples_llm/domestic_stock/ksdinfo_*/chk_ksdinfo_*.py`` 의
``COLUMN_MAPPING`` 과 같다. 값의 표기·단위는 공식 문서에 없어(``NUMERIC_COLUMNS = []``) **2026-10-03 실 lake 의
``kis_ksd`` 1,070행(2023-08~ 백필 포함)을 같은 사건의 DART DS005 세부와 짝지어 확정했다**(DAT-13c):

* 날짜: 기준일·권리락일 = ``YYYYMMDD``, 상장일(``list_dt``·``list_date``) = ``YYYY/MM/DD``. 무상 기준일 = DART
  ``nstk_asstd`` 155/155, 자본감소 상장일 = DART ``crsc_nstklstprd`` 152/154(기준일은 144/154 — 회생 감자는 DART
  감자기준일과 다르다).
* 무상 주식수 = 발행사 단위(증자전 총수·신주 수, DART 와 152/155·154/155 일치). ``fix_rate`` = 1주당 배정 %(149/155 가
  DART 1주당 배정 × 100 과 같고 나머지는 소수 둘째 자리 반올림).
* 유상 ``fix_price`` = 확정발행가(원). ``issue_stk_qty`` 는 받은 시점에 따라 배정 수 또는 최종 발행 수(14/157 이 DART
  배정 수와 다르다). ``fix_rate`` = 우리사주·자기주식을 뺀 1주당 배정 %(발행사 단위와 45/157 이 1 % 넘게 다르다) — 청약
  결과로 바뀌지 않는 칸이라, 신주 수가 이 배정 %와 맞으면(배정 수) 발행사 단위 비율로 쓰고 모자라면(최종 발행 수) 쓰지
  않는다(DAT-13d, :data:`KSD_RIGHTS_ALLOCATION_FLOOR` — 2026-10-04 DART 짝 628건 실측).
* 감자 ``reduce_cap_rate`` = ``comp_way``(곱하기/나누기)로 읽는 주주 1주당 배수, 소수 둘째 자리 반올림(15:1 → 0.07) ·
  차등·특정주식 감자는 일반 주주 몫 → 발행사 단위 비율과 30/154 가 1 % 넘게 다르다 → 비율로 쓰지 않는다. 2026-10-04
  재실측(DART 짝 268건): 반올림 안 일치 219, 어긋남 49 = 차등감자 · 액면감액(주식수 그대로인데 예탁원은 0.10 등 — 미원상사·
  동남합성·금호전기 2019) · 특정주식 감자 — 이 행만으로 가를 칸이 없어 여전히 비율로 쓰지 않는다.

그래서 예탁원 행의 품질은 원천 이벤트의 것을 잇는다(이전 판의 일괄 ``DEGRADED`` = "칸 의미 실측 전" 해제). 칸이 없으면 행을
만들지 않고 사유로 센다. KIS 해외 권리의 분할 공지는 비율이 없어 SPLIT 원장 행이 될 수 없다(사유로 센다).

유상증자 발행가의 시점(PIT): 거래소의 권리락 기준가는 그날 알려진 (예정)발행가로 정하지만 예정발행가를 주는 원천이 아직
없다(DS005 에 발행가 칸이 없고 예탁원 ``fix_price`` 는 확정 전 "0"). 그래서 확정발행가가 알려지기 전의 시점에서 그 권리락은
발행가 없음(MISSING — 시리즈를 자른다)이고, 확정발행가를 받은 뒤의 시점부터 그 값으로 계수가 생긴다(예탁원 행은 내용이
바뀌면 새 원천 사건 — 같은 원천 안 최신이 이긴다).

시각: 원천 이벤트의 공개 시각을 그대로 잇는다 — DART = 접수일(``NEXT_SESSION``), KSD = 처음 받은 순간(``EXACT``), KIS 해외
권리 = 공표일 ``anno_dt``(``NEXT_SESSION``), Massive = 분할은 받은 순간(``EXACT`` — 공표 시각을 주지 않는다), 배당은
``declaration_date``(``NEXT_SESSION``), Tiingo = 받은 순간(``EXACT`` — 분할·배당 모두 공표 시각이 없다). ``ingested_at_ns`` = 그 원천 이벤트를 우리가 받은 시각. 효력일(ex_date)과 알 수
있게 된 날은 다른 칸이다(effective ≠ knowable).

식별: ``action_id`` = ``<source_id>:<source_event_id>:e<이벤트 revision>`` — 원천 이벤트 판본마다 한 행(revision 0). 같은
원천의 나중 판본·정정 공시는 새 행이고, 읽는 쪽(Rust)이 같은 원천 안에서는 최신을, 원천 사이에서는 일치를 요구한다.
같은 원천 이벤트를 이 정규화기의 다른 판(:data:`NORMALIZER_VERSION`)이 다르게 읽으면 그 행의 **다음 revision**
(``supersedes`` = 직전 행)이다 — 커밋된 행은 고치지 않는다(:func:`merge_actions`).

판단 권한 0.
"""

from __future__ import annotations

import json
import re
from collections import Counter
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from decimal import Decimal, InvalidOperation
from fractions import Fraction
from typing import Any

#: `corporate_actions_schema` 30열(순서 = Arrow 스키마).
CORPORATE_ACTION_COLUMNS = (
    "action_row_id",
    "action_id",
    "record_kind",
    "instrument_id",
    "action_kind",
    "ex_date",
    "record_date",
    "pay_date",
    "ratio_num",
    "ratio_den",
    "cash_amount_raw",
    "cash_amount_scale",
    "currency",
    "announced_at_ns",
    "effective_at_ns",
    "available_at_ns",
    "available_date",
    "availability_policy",
    "ingested_at_ns",
    "factor_price_num",
    "factor_price_den",
    "factor_qty_num",
    "factor_qty_den",
    "factor_policy_version",
    "derived_from_action_id",
    "source_id",
    "source_revision",
    "revision",
    "supersedes",
    "quality",
)

MASSIVE_SOURCE_ID = "massive_ca"
TIINGO_SOURCE_ID = "tiingo_actions"
#: 이 정규화기의 판 — 같은 원천 이벤트를 다르게 읽게 되는 변경마다 올린다(commit job 이 계보에 남긴다).
NORMALIZER_VERSION = "ca-normalize.2026-10-07.1"
#: DART 거래소공시(``pblntf_ty=I``) 목록에서 온 주식분할·병합 결정 — 세부 API 가 없어 비율이 없다.
DART_SPLIT_FILING_PREFIX = "DART_I:"
#: 거래소공시 현금ㆍ현물배당결정(원문 표를 읽은 사건) — ``DART_I:<정규화 종류명>``.
DART_DIVIDEND_FILING_KIND = "DART_I:현금현물배당결정"
DART_DIVIDEND_FILING_KINDS = (DART_DIVIDEND_FILING_KIND, "DART_I:현금배당결정")
#: 행 사이 비교에서 빼는 칸(행 식별·계보) — 나머지가 같으면 같은 원장 행이다.
_LINEAGE_COLUMNS = ("action_row_id", "revision", "supersedes")
#: Int64 한도 — 정확 정수 쌍이 이것을 넘으면 행을 만들지 않는다(근사 금지).
_INT64_MAX = 2**63 - 1
_KR_DATE = re.compile(r"^\s*(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일\s*$")


@dataclass
class NormalizedActions:
    rows: list[dict[str, Any]] = field(default_factory=list)
    #: 사유 → 건수(행을 만들지 않은 원천 이벤트).
    skipped: Counter = field(default_factory=Counter)
    #: 종류 → 행 수.
    counts: Counter = field(default_factory=Counter)


# ── 값 해석 ────────────────────────────────────────────────────────────────


def parse_count(value: Any) -> int | None:
    """``"14,563,291"`` → 14563291. ``"-"``·빈 칸·소수 = None(주식수가 아니다)."""
    text = str(value if value is not None else "").replace(",", "").strip()
    if not text or text == "-" or not text.isdigit():
        return None
    return int(text)


def parse_day(value: Any) -> str | None:
    """``"2026년 10월 30일"`` · ``"20261030"`` · ``"2026-10-30"`` · ``"2026/10/30"`` → ISO. 그 밖·``"-"`` = None.

    ``YYYY/MM/DD`` = 예탁원 상장일 칸(``list_dt``·``list_date`` — 2026-10-03 실 lake 1,070행: 기준일·권리락일은
    ``YYYYMMDD``, 상장일만 ``YYYY/MM/DD``). 이 형식을 못 읽어 예탁원 액면교체·자본감소 행이 효력일 없이 원장에 들어갔다
    (DAT-13c — 그 단절 189건이 설명되지 않은 이유).
    """
    text = str(value if value is not None else "").strip()
    if not text or text == "-":
        return None
    match = _KR_DATE.match(text)
    try:
        if match:
            return date(int(match[1]), int(match[2]), int(match[3])).isoformat()
        if re.fullmatch(r"\d{8}", text):
            return date(int(text[:4]), int(text[4:6]), int(text[6:])).isoformat()
        if re.fullmatch(r"\d{4}-\d{2}-\d{2}", text):
            return date.fromisoformat(text).isoformat()
        if re.fullmatch(r"\d{4}/\d{2}/\d{2}", text):
            return date(int(text[:4]), int(text[5:7]), int(text[8:])).isoformat()
    except ValueError:
        return None
    return None


def parse_decimal(value: Any) -> Fraction | None:
    """``"0.5"`` · ``"1,000"`` → 정확한 유리수(float 경유 없음). 0 이하·해석 불가 = None."""
    text = str(value if value is not None else "").replace(",", "").strip()
    if not text or text == "-":
        return None
    try:
        number = Decimal(text)
    except InvalidOperation:
        return None
    if not number.is_finite() or number <= 0:
        return None
    return Fraction(number)


def _ratio(num: Fraction | int, den: Fraction | int) -> tuple[int, int] | None:
    value = Fraction(num) / Fraction(den)
    if value <= 0 or value.numerator > _INT64_MAX or value.denominator > _INT64_MAX:
        return None
    return value.numerator, value.denominator


def _cash(value: Fraction) -> tuple[int, int] | None:
    """정확한 10진 금액 → (raw, scale). 유한 소수가 아니거나 18자리를 넘으면 None."""
    for scale in range(0, 19):
        scaled = value * 10**scale
        if scaled.denominator == 1:
            return (int(scaled), scale) if int(scaled) <= _INT64_MAX else None
    return None


# ── 행 조립 ────────────────────────────────────────────────────────────────


def corporate_action_row(
    *,
    action_id: str,
    instrument_id: str,
    action_kind: str,
    source_id: str,
    source_revision: str,
    ingested_at_ns: int,
    available_at_ns: int | None = None,
    available_date: str | None = None,
    ex_date: str | None = None,
    record_date: str | None = None,
    pay_date: str | None = None,
    ratio: tuple[int, int] | None = None,
    cash: tuple[int, int, str] | None = None,
    quality: str = "HEALTHY",
) -> dict[str, Any]:
    """RAW_EVENT 한 행(revision 0). 계수 열·파생 열은 전부 None(1층은 원천 조건만)."""
    if (available_at_ns is None) == (available_date is None):
        raise ValueError("available_at_ns(EXACT) 와 available_date(NEXT_SESSION) 중 하나만")
    row = dict.fromkeys(CORPORATE_ACTION_COLUMNS)
    row.update(
        {
            "action_row_id": f"{action_id}:{action_kind}:r0",
            "action_id": action_id,
            "record_kind": "RAW_EVENT",
            "instrument_id": instrument_id,
            "action_kind": action_kind,
            "ex_date": ex_date,
            "record_date": record_date,
            "pay_date": pay_date,
            "ratio_num": ratio[0] if ratio else None,
            "ratio_den": ratio[1] if ratio else None,
            "cash_amount_raw": cash[0] if cash else None,
            "cash_amount_scale": cash[1] if cash else None,
            "currency": cash[2] if cash else None,
            "available_at_ns": available_at_ns,
            "available_date": available_date,
            "availability_policy": "EXACT" if available_at_ns is not None else "NEXT_SESSION",
            "ingested_at_ns": int(ingested_at_ns),
            "source_id": source_id,
            "source_revision": source_revision,
            "revision": 0,
            "quality": quality,
        }
    )
    return row


def partition_date(row: Mapping[str, Any]) -> str:
    """커밋 파티션(연도)을 정하는 날짜 — 계약(`stock_domain::canonical::validate_partition`, ``arrow.corporate_actions``
    ``period={ex/effective YYYY}``)과 같은 순서: ex_date → ``effective_at_ns`` 의 UTC 날짜 → 알 수 있게 된 날
    (``available_date``, 없으면 ``available_at_ns`` 의 UTC 날짜).

    2026-10-03 실실행(KR exit 3): 이 함수가 ex_date 다음에 **기준일**을 봐서, 기준일만 있는 예탁원 행(2023 기준일 · 오늘 수신)을
    2023 파티션에 넣었고 Rust 는 그 행을 공개 시각의 해(2026)에 있어야 한다고 거부했다. 기준일은 효력일이 아니다(가격·수량이
    바뀌는 날이 아니다) — 효력일을 모르는 행은 알게 된 날로 둔다. 읽는 쪽(`stock-analysis` ``load_actions``)은 시장의 모든 해를
    읽으므로 행을 놓치지 않는다."""
    if row.get("ex_date"):
        return str(row["ex_date"])
    for key in ("effective_at_ns", "available_at_ns"):
        if key == "available_at_ns" and row.get("available_date"):
            return str(row["available_date"])
        if row.get(key) is not None:
            return datetime.fromtimestamp(int(row[key]) // 1_000_000_000, UTC).date().isoformat()
    raise ValueError(f"{row.get('action_row_id')}: 효력일도 알 수 있게 된 날도 없다 — 파티션 없음")


def _event_base(event: Mapping[str, Any]) -> dict[str, Any]:
    return {
        "action_id": f"{event['source_id']}:{event['source_event_id']}:e{int(event['revision'])}",
        "instrument_id": event["instrument_id"],
        "source_id": event["source_id"],
        "source_revision": event["event_id"],
        "ingested_at_ns": int(event["ingested_at_ns"]),
        "available_at_ns": event.get("available_at_ns"),
        "available_date": event.get("available_date")
        if event.get("available_at_ns") is None
        else None,
        "quality": event.get("quality") or "HEALTHY",
    }


# ── DART DS005 ─────────────────────────────────────────────────────────────


#: 가격 기준을 바꾸지만 이 판이 행으로 만들지 않는 DS005 종류 → 사유(행 없음 = 그 자리 단절은 그대로 남는다).
_DART_NOT_BUILT = {
    "cmpMgDecsn": "합병 — 존속회사 가격 기준 무변경(피합병 전환은 계좌층·상폐 평가 소유)",
    "cmpDvmgDecsn": "분할합병 — 존속 분할비율 칸이 없다",
    "stkExtrDecsn": "주식교환·이전 — 완전자회사 전환은 계좌층·상폐 평가 소유",
}


#: 유상증자 증자방식(DS005 ``ic_mthn``) 중 권리락이 있는 것 — 기존 주주에게 신주인수권을 주는 방식. 2026-10-03 실 lake
#: PRESENT 1,335건의 값: 제3자배정증자 1,110 · 주주배정후 실권주 일반공모 151 · 일반공모증자 50 · 주주배정증자 15 ·
#: 주주우선공모증자 9. 예탁원 유상증자 일정(권리락일이 있는 행만 싣는다 — 184행 전부 ``right_dt`` 있음)과 짝지은 157건이 모두
#: 이 계열이었다.
_RIGHTS_METHODS = ("주주배정", "주주우선")
#: 권리락이 없는 방식 — 기준가가 바뀌지 않는다(가격계수 1). 원장 행을 만들지 않는다: 행이 없으면 시리즈를 자르지 않는다.
_NO_RIGHTS_METHODS = ("제3자배정", "일반공모")


def _rights_method(method: str) -> bool | None:
    """증자방식 → 권리락 있음(True)·없음(False)·모름(None). ``주주배정후 실권주 일반공모`` 는 주주배정이다(앞이 이긴다)."""
    text = re.sub(r"\s", "", method)
    if any(word in text for word in _RIGHTS_METHODS):
        return True
    if any(word in text for word in _NO_RIGHTS_METHODS):
        return False
    return None


def _dart_rights(
    d: Mapping[str, Any], prefix: str, base: Mapping[str, Any], kind: str, out: NormalizedActions
) -> dict[str, Any] | None:
    """유상증자(``piicDecsn`` 또는 ``pifricDecsn`` 의 ``piic_`` 칸) → RIGHTS 행. 발행가·기준일은 DS005 세부에 없다(2026-10-03
    실 lake PRESENT 1,335건의 세부 칸 = 신주 종류·수, 액면, 증자전 발행주식총수, 자금조달 목적, 증자방식, 공매도 — 발행가·
    신주배정기준일 칸이 하나도 없다) → 발행가·권리락일은 예탁원 행이 준다."""
    method = str(d.get(f"{prefix}ic_mthn") or "")
    rights = _rights_method(method)
    if rights is False:
        out.skipped[
            f"dart_ds005:{kind}: 제3자배정·일반공모 — 권리락 없음(가격계수 1, 행 없음 = 시리즈를 자르지 않는다)"
        ] += 1
        return None
    if rights is None:
        out.skipped[f"dart_ds005:{kind}: 모르는 증자방식 {method!r} — 행 없음"] += 1
        return None
    before = parse_count(d.get(f"{prefix}bfic_tisstk_ostk"))
    new = parse_count(d.get(f"{prefix}nstk_ostk_cnt"))
    if not before or not new:
        out.skipped[f"dart_ds005:{kind}: 주주배정인데 보통주 증자전·신주 수 없음"] += 1
        return None
    return corporate_action_row(**base, action_kind="RIGHTS", ratio=_ratio(before + new, before))


def _dart_bonus(
    d: Mapping[str, Any], prefix: str, base: Mapping[str, Any], kind: str, out: NormalizedActions
) -> dict[str, Any] | None:
    """무상증자(``fricDecsn`` 또는 ``pifricDecsn`` 의 ``fric_`` 칸) → BONUS_ISSUE 행(발행사 단위 주식수 · 신주배정기준일)."""
    before = parse_count(d.get(f"{prefix}bfic_tisstk_ostk"))
    new = parse_count(d.get(f"{prefix}nstk_ostk_cnt"))
    if not before or not new:
        out.skipped[f"dart_ds005:{kind}: 보통주 증자전·신주 수 없음"] += 1
        return None
    return corporate_action_row(
        **base,
        action_kind="BONUS_ISSUE",
        record_date=parse_day(d.get(f"{prefix}nstk_asstd")),
        ratio=_ratio(before + new, before),
    )


def _krw(text: Any) -> tuple[int, int, str] | None:
    """원 단위 금액 칸 → (raw, scale, "KRW"). ``0``·빈칸·숫자 아님 = None(아직 모르는 금액은 0 이 아니다)."""
    value = parse_decimal(text)
    if value is None or value <= 0:
        return None
    cash = _cash(value)
    return (cash[0], cash[1], "KRW") if cash else None


def _dart_dividend(
    event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions
) -> None:
    """거래소공시 현금ㆍ현물배당결정 → 보통주 DIVIDEND 한 행. 칸 = 원문 표를 읽은 것(``providers.kr.dart_dividend``)."""
    status = payload.get("detail_status")
    if status != "PRESENT":
        out.skipped[f"dart_ds005:현금ㆍ현물배당결정: 원문 {status} — 조건 없음"] += 1
        return
    d = (payload.get("detail") or [{}])[0]
    kind = str(d.get("dividend_type") or "")
    if "현금" not in kind:
        out.skipped[f"dart_ds005:현금ㆍ현물배당결정: 배당종류 {kind or '?'} — 현금배당 아님"] += 1
        return
    if d.get("dps_preferred"):
        out.skipped[
            "dart_ds005:현금ㆍ현물배당결정: 종류주식 배당금 — 어느 클래스인지 공시가 말하지 않아 행 없음(예탁원 행)"
        ] += 1
    cash = _krw(d.get("dps_common"))
    if cash is None:
        out.skipped[
            "dart_ds005:현금ㆍ현물배당결정: 보통주식 1주당 배당금 없음(-) — 보통주 행 없음"
        ] += 1
        return
    out.rows.append(
        corporate_action_row(
            **_event_base(event),
            action_kind="DIVIDEND",
            record_date=d.get("record_date"),
            pay_date=d.get("pay_date"),
            cash=cash,
        )
    )


def _dart(event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions) -> None:
    source_kind = str(event.get("source_event_kind") or "")
    if source_kind in DART_DIVIDEND_FILING_KINDS:
        _dart_dividend(event, payload, out)
        return
    if source_kind.startswith(DART_SPLIT_FILING_PREFIX):
        out.skipped[
            "dart_ds005:주식분할·병합 결정(거래소공시): 비율 칸 없음 — 예탁원 액면교체와 교차 확인만"
        ] += 1
        return
    kind = payload.get("type") or source_kind
    if kind in _DART_NOT_BUILT:
        out.skipped[f"dart_ds005:{kind}: {_DART_NOT_BUILT[kind]}"] += 1
        return
    if kind not in {"fricDecsn", "crDecsn", "piicDecsn", "pifricDecsn", "cmpDvDecsn"}:
        out.skipped[f"dart_ds005:{kind}: 가격 기준을 바꾸는 기업행위 아님"] += 1
        return
    if payload.get("detail_status") != "PRESENT":
        out.skipped[f"dart_ds005:{kind}: 세부 {payload.get('detail_status')} — 조건 없음"] += 1
        return
    details = payload.get("detail") or []
    if len(details) != 1:
        out.skipped[f"dart_ds005:{kind}: 세부 {len(details)}건 — 하나가 아니다"] += 1
        return
    d = details[0]
    base = _event_base(event)
    if kind == "pifricDecsn":
        # 유무상증자 = 두 사건(유상 권리락 · 무상 권리락, 기준일이 보통 다르다). 무상의 증자전 주식수는 유상 신주를 포함한다
        # (2026-10-03 실 lake 35건: fric_bfic = piic_bfic + piic_nstk) — 각자 자기 기준으로 행을 만든다. 한 공시에서 두 행이라
        # ``action_id`` 에 부분 표지를 붙인다(논리 사실 = action_id × record_kind).
        for part, build in (("piic", _dart_rights), ("fric", _dart_bonus)):
            part_base = {**base, "action_id": f"{base['action_id']}:{part}"}
            row = build(d, f"{part}_", part_base, f"pifricDecsn.{part}", out)
            if row is not None:
                out.rows.append(row)
        return
    if kind == "fricDecsn":
        row = _dart_bonus(d, "", base, kind, out)
        if row is None:
            return
    elif kind == "crDecsn":
        method = str(d.get("cr_mth") or "")
        if "유상" in method:
            out.skipped["dart_ds005:crDecsn: 유상감자 — 환급금 없이는 기준가 산식이 없다"] += 1
            return
        before, after = (
            parse_count(d.get("bfcr_tisstk_ostk")),
            parse_count(d.get("atcr_tisstk_ostk")),
        )
        if not before or not after or after >= before:
            out.skipped["dart_ds005:crDecsn: 보통주 감자전·후 수 없음/감소 아님"] += 1
            return
        row = corporate_action_row(
            **base,
            action_kind="CAPITAL_REDUCTION",
            ex_date=parse_day(d.get("crsc_nstklstprd")),
            record_date=parse_day(d.get("cr_std")),
            ratio=_ratio(after, before),
        )
    elif kind == "piicDecsn":
        row = _dart_rights(d, "", base, kind, out)
        if row is None:
            return
    else:  # cmpDvDecsn
        form = str(d.get("ex_sm_r") or "")
        if "인적" not in form:
            out.skipped["dart_ds005:cmpDvDecsn: 물적분할 — 주주 지분 변동 없음"] += 1
            return
        row = corporate_action_row(**base, action_kind="SPINOFF")
    out.rows.append(row)


# ── KIS 예탁원(KSD) 일정 ───────────────────────────────────────────────────


#: 예탁원 유상증자 행의 신주 수가 배정 수임을 행 자신이 보여 주는 하한 — (신주 수 ÷ 증자전 주식수) ÷ (1주당 배정 % ÷ 100).
#: 배정 수면 이 값은 1 근처다(우리사주 몫이면 위로, 자기주식이 배정에서 빠지면 아래로). 청약·실권 뒤의 최종 발행 수면 배정
#: 미달만큼 아래로 떨어진다. 2026-10-04 실 lake 의 DART 유상증자결정과 짝지은 628건: 0.95 이상 586건이 통과, 그중 발행사
#: 단위 비율이 DART 와 1 % 넘게 다른 것 2건(최대 2.1 %, 99 % 분위 0.5 %), 신주 수가 DART 배정 수와 1 % 넘게 다른 24건 중
#: 19건은 걸러진다(통과한 5건은 비율 차 2.1 % 이하).
KSD_RIGHTS_ALLOCATION_FLOOR = Fraction(95, 100)
#: 위 값의 상한 — 우리사주 몫(신주의 20 % 이하)과 자기주식 제외만으로는 닿지 않는 값이면 두 칸이 다른 주식(종류)을 말한다
#: (실측 짝 628건 최대 1.61; 현대건설1우 2021 = 568 — 우선주 행의 증자전 수에 보통주 신주 수).
KSD_RIGHTS_ALLOCATION_CEILING = Fraction(2)
#: 비율을 읽는 예탁원 ``stk_kind`` — 보통주(DART 증자전·신주 칸도 보통주다). 우선주 행(02·03, 실 lake 8/898)은 비율 없음.
KSD_COMMON_STOCK_KIND = "01"


def _ksd_rights_ratio(r: Mapping[str, Any], out: NormalizedActions) -> tuple[int, int] | None:
    """예탁원 유상증자 행 → 발행사 단위 비율(증자전 + 신주 : 증자전) — 신주 수가 배정 수일 때만.

    ``issue_stk_qty`` 는 받은 시점에 따라 배정 수 또는 청약·실권 뒤 최종 발행 수다(DAT-13c: 형지I&C 2025 = 8,739,402 ↔
    배정 28,500,000). 거래소 권리락 기준가는 배정 수를 따르므로 최종 수는 비율이 될 수 없다. 같은 행의 1주당 배정 %
    (``fix_rate`` — 이사회 결의로 정해지고 청약 결과로 바뀌지 않는다)와 맞춰 보아 배정 수로 읽힐 때만 쓴다
    (:data:`KSD_RIGHTS_ALLOCATION_FLOOR`). DART DS005 가 없는 2015 전 유상증자의 비율 원천이 이것뿐이다(2026-10-04 실측:
    '비율 없음' 270건 중 237건이 2015 전 예탁원 단독)."""
    kind = str(r.get("stk_kind") or "").strip()
    if kind and kind != KSD_COMMON_STOCK_KIND:
        out.skipped["kis_ksd:paidin-capin: 보통주가 아닌 행(stk_kind) — 비율 없음"] += 1
        return None
    before = parse_count(r.get("tot_issue_stk_qty"))
    new = parse_count(r.get("issue_stk_qty"))
    rate = parse_decimal(r.get("fix_rate"))
    if not before or not new or rate is None:
        out.skipped["kis_ksd:paidin-capin: 증자전·신주 수·1주당 배정 % 중 없는 칸 — 비율 없음"] += 1
        return None
    consistency = Fraction(new * 100, before) / rate
    if consistency < KSD_RIGHTS_ALLOCATION_FLOOR:
        out.skipped[
            "kis_ksd:paidin-capin: 신주 수가 1주당 배정 % 보다 작다(최종 발행 수로 읽힌다) — 비율 없음"
        ] += 1
        return None
    if consistency > KSD_RIGHTS_ALLOCATION_CEILING:
        out.skipped[
            "kis_ksd:paidin-capin: 신주 수가 1주당 배정 % 와 맞지 않는다(다른 주식) — 비율 없음"
        ] += 1
        return None
    return _ratio(before + new, before)


def _ksd(event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions) -> None:
    """예탁원 일정 행 → RAW_EVENT. 칸의 뜻은 2026-10-03 실 lake(``kis_ksd`` 1,070행, 백필 포함)를 같은 사건의 DART DS005
    세부와 짝지어 확정했다(DAT-13c — 모듈 설명 표). 쓰는 칸이 실측으로 확정됐으므로 행 품질은 원천 이벤트의 것을 잇는다."""
    kind = payload.get("type")
    r = payload.get("row") or {}
    base = _event_base(event)
    if kind == "rev-split":
        bf, af = (
            parse_decimal(r.get("inter_bf_face_amt")),
            parse_decimal(r.get("inter_af_face_amt")),
        )
        if bf is None or af is None or bf == af:
            out.skipped["kis_ksd:rev-split: 변경 전·후 액면 칸 없음/같음"] += 1
            return
        row = corporate_action_row(
            **base,
            action_kind="SPLIT" if bf > af else "REVERSE_SPLIT",
            ex_date=parse_day(r.get("list_dt")),
            record_date=parse_day(r.get("record_date")),
            ratio=_ratio(bf, af),
        )
        if row["ex_date"] is None:
            out.skipped["kis_ksd:rev-split: 변경상장일(list_dt) 아직 없음 — 효력일 없는 행"] += 1
    elif kind in {"bonus-issue", "paidin-capin", "cap-dcrs"}:
        record = parse_day(r.get("record_date"))
        ratio: tuple[int, int] | None = None
        cash: tuple[int, int, str] | None = None
        if kind == "cap-dcrs":
            # 상장일 = ``list_dt``(``YYYY/MM/DD``) = 감자 뒤 새 기준으로 거래되는 첫 날(DART ``crsc_nstklstprd`` 와 152/154 일치).
            # 감자율 ``reduce_cap_rate`` 는 주주 1주당 배수(``comp_way`` 곱하기/나누기)를 소수 둘째 자리로 반올림한 값
            # (15:1 → 0.07)이고 차등·특정주식 감자에서는 일반 주주 몫이다 — 발행사 단위 비율이 아니어서 비율로 쓰지 않는다.
            action_kind, ex = "CAPITAL_REDUCTION", parse_day(r.get("list_dt"))
            if parse_decimal(r.get("reduce_cap_rate")) == 1:
                # 주주 1주당 배수 1 = 일반 주주 주식수 무변경: 액면감액 무상감자(DART 감자 전·후 주식수가 같다 — 실 lake 14건)
                # 또는 특정 주식만의 감자(국일제지·시큐레터 — 발행사 단위 변동은 DART 감자결정 행이 준다). 비율 없는 행을
                # 남기면 가격 기준이 그대로인 자리를 계수 없음으로 자른다.
                out.skipped["kis_ksd:cap-dcrs: 감자율 1(일반 주주 주식수 무변경) — 행 없음"] += 1
                return
        elif kind == "bonus-issue":
            # ``tot_issue_stk_qty`` = 증자전 발행주식총수, ``issue_stk_qty`` = 신주 수(DART ``bfic_tisstk_ostk``·
            # ``nstk_ostk_cnt`` 와 152/155·154/155 일치), ``fix_rate`` = 1주당 배정 %(DART 1주당 배정 × 100, 소수 둘째
            # 자리). 권리락 기준가는 발행사 단위 주식수를 따른다(실 lake 상·하한가 봉 6건 — 1주당 배정으로는 4건).
            action_kind, ex = "BONUS_ISSUE", parse_day(r.get("right_dt"))
            before, new = (
                parse_count(r.get("tot_issue_stk_qty")),
                parse_count(r.get("issue_stk_qty")),
            )
            if before and new:
                ratio = _ratio(before + new, before)
            else:
                out.skipped["kis_ksd:bonus-issue: 증자전·신주 수 없음 — 날짜만"] += 1
        else:
            # 권리락일 ``right_dt`` · 확정발행가 ``fix_price``(원, 확정 전 "0"). 신주 수 ``issue_stk_qty`` 는 비율로 쓰지 않는다:
            # 청약·실권 뒤 받은 행은 최종 발행 수다(형지I&C 2025 = 8,739,402 ↔ 배정 28,500,000 — 그날 상한가가 맞는 쪽은 배정
            # 수). 비율은 DART 유상증자결정(배정 기준 신주 수)이 준다.
            action_kind, ex = "RIGHTS", parse_day(r.get("right_dt"))
            price = parse_decimal(r.get("fix_price"))
            exact = _cash(price) if price is not None else None
            if exact is not None:
                cash = (exact[0], exact[1], "KRW")
            else:
                out.skipped["kis_ksd:paidin-capin: 확정발행가 없음(0) — 발행가 없는 행"] += 1
            ratio = _ksd_rights_ratio(r, out)
        if record is None and ex is None:
            out.skipped[f"kis_ksd:{kind}: 날짜 칸 없음"] += 1
            return
        row = corporate_action_row(
            **base, action_kind=action_kind, ex_date=ex, record_date=record, ratio=ratio, cash=cash
        )
    elif kind == "merger-split":
        # 합병·분할 일정. ``sht_cd`` = 존속(재상장) 회사 · ``list_dt`` = 변경상장일(거래정지 ``td_stop_dt`` 뒤 새 기준 첫 날).
        # 회사분할·분할합병 = 존속회사 주주가 신설·상대 회사 주식을 받는다 → 존속회사 가격 기준이 바뀐다(SPINOFF). 재상장
        # 기준가는 시초가 결정(가치 비율 칸 없음 — ``merge_rate`` 는 받는 주식 수 비율이지 존속 가치 비율이 아니다:
        # 삼양홀딩스 2025-11-24 0.96 ↔ 종가 비 0.60) → 비율 없는 행 = 계수 없음(UNSUPPORTED)으로 그 자리를 정직하게 자른다.
        # 흡수합병의 존속회사는 기준가가 그대로다(행 없음).
        merge_type = re.sub(r"\s", "", str(r.get("merge_type") or ""))
        if merge_type not in {"회사분할", "분할합병"}:
            out.skipped[
                f"kis_ksd:merger-split:{merge_type or '?'}: 존속회사 가격 기준 무변경 — 행 없음"
            ] += 1
            return
        ex, record = parse_day(r.get("list_dt")), parse_day(r.get("record_date"))
        if ex is None and record is None:
            out.skipped["kis_ksd:merger-split: 날짜 칸 없음"] += 1
            return
        row = corporate_action_row(**base, action_kind="SPINOFF", ex_date=ex, record_date=record)
    elif kind == "dividend":
        record = parse_day(r.get("record_date"))
        if record is None:
            out.skipped["kis_ksd:dividend: 기준일 없음"] += 1
            return
        stock_rate = parse_decimal(r.get("stk_divi_rate"))
        if stock_rate is not None and stock_rate > 0:
            out.skipped["kis_ksd:dividend: 주식배당 — 주식수 비율 원천 미확정, 행 없음"] += 1
            return
        cash = _krw(r.get("per_sto_divi_amt"))
        if cash is None:
            out.counts["DIVIDEND:amount_unknown"] += 1  # 1주당 배당금 아직 0(미정) — 금액 없는 행
        row = corporate_action_row(
            **base,
            action_kind="DIVIDEND",
            record_date=record,
            pay_date=parse_day(r.get("divi_pay_dt")),
            cash=cash,
        )
    else:
        out.skipped[f"kis_ksd:{kind}: 가격 기준 원장 대상 아님(이번 범위)"] += 1
        return
    out.rows.append(row)


# ── KIS 해외 권리 ──────────────────────────────────────────────────────────


def _kis_us(event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions) -> None:
    r = payload.get("row") or {}
    title = str(r.get("ca_title") or "")
    base = _event_base(event)
    announced = parse_day(r.get("anno_dt"))
    if announced is not None:  # 원천이 말한 공표일 — 받은 시각보다 이르다
        base = {**base, "available_at_ns": None, "available_date": announced}
    if title == "현금배당":
        row = corporate_action_row(
            **base,
            action_kind="DIVIDEND",
            ex_date=parse_day(r.get("div_lock_dt")),
            record_date=parse_day(r.get("record_dt")),
            pay_date=parse_day(r.get("pay_dt")),
        )
    elif title == "상장폐지":
        row = corporate_action_row(
            **base, action_kind="DELIST", ex_date=parse_day(r.get("delist_dt"))
        )
    elif any(word in title for word in ("분할", "병합")):
        out.skipped[
            "kis_us_rights: 분할·병합 공지에 비율이 없다 — SPLIT 원장 행 불가(Massive 필요)"
        ] += 1
        return
    else:
        out.skipped[f"kis_us_rights:{title or '?'}: 가격 기준 원장 대상 아님"] += 1
        return
    out.rows.append(row)


# ── Massive corporate actions ──────────────────────────────────────────────


def _massive_row(
    kind: str, item: Mapping[str, Any], base: Mapping[str, Any], out: NormalizedActions
) -> dict[str, Any] | None:
    """Massive 결과 한 행(``kind`` = ``split`` | ``dividend``) → RAW_EVENT. 쓸 수 없으면 사유를 세고 None."""
    if kind == "split":
        before, after = parse_decimal(item.get("split_from")), parse_decimal(item.get("split_to"))
        ex = parse_day(item.get("execution_date"))
        if before is None or after is None or before == after or ex is None:
            out.skipped["massive splits: split_from·split_to·execution_date 없음/같음"] += 1
            return None
        adjustment = str(item.get("adjustment_type") or "")
        if adjustment == "stock_dividend":
            # 주식으로 준 배당 = 주식수가 늘어난다(BONUS_ISSUE, `CorporateActionKind` 문서). 줄어드는 주식배당은 없다.
            if after <= before:
                out.skipped["massive splits: stock_dividend 인데 주식수가 늘지 않는다"] += 1
                return None
            action_kind = "BONUS_ISSUE"
        else:
            action_kind = "SPLIT" if after > before else "REVERSE_SPLIT"
        return corporate_action_row(
            **base, action_kind=action_kind, ex_date=ex, ratio=_ratio(after, before)
        )
    if kind == "dividend":
        amount = parse_decimal(item.get("cash_amount"))
        currency = str(item.get("currency") or "").upper()
        cash = _cash(amount) if amount is not None else None
        if cash is None or not re.fullmatch(r"[A-Z]{3}", currency):
            out.skipped["massive dividends: cash_amount·currency 없음/정확한 10진 아님"] += 1
            return None
        return corporate_action_row(
            **base,
            action_kind="DIVIDEND",
            ex_date=parse_day(item.get("ex_dividend_date")),
            record_date=parse_day(item.get("record_date")),
            pay_date=parse_day(item.get("pay_date")),
            cash=(cash[0], cash[1], currency),
        )
    out.skipped[f"massive:{kind or '?'}: 모르는 종류"] += 1
    return None


def _massive(event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions) -> None:
    row = _massive_row(
        str(payload.get("type") or ""), payload.get("row") or {}, _event_base(event), out
    )
    if row is not None:
        out.rows.append(row)


# ── Tiingo EOD 분할·배당 ───────────────────────────────────────────────────


#: Tiingo ``splitFactor`` 를 주식수 비율로 읽는 한도 — 분자·분모 모두 이 이하인 정수 쌍(1:250 병합 · 21:20 주식배당까지).
#: 이 안에 드는 쌍이 없으면 분할이 아니라 다른 분배(분사 등)의 가격 계수일 수 있다 → 원장 행 없음(그 자리 단절은 남는다).
TIINGO_MAX_SHARE_TERM = 1000


def tiingo_share_ratio(value: Any) -> tuple[int, int] | None:
    """Tiingo ``splitFactor``(JSON 수치) → 발행사 단위 '이후:이전' 정수 쌍. 주식수 비율로 읽히지 않으면 None.

    값은 원천이 적은 10진 그대로 읽는다(``str(float)`` = JSON 의 최단 표기). 그 10진이 그대로 작은 정수 쌍이면(4.0 → 4:1,
    0.1 → 1:10, 1.05 → 21:20) 그 쌍이다. 아니면(1:15 병합 = ``0.0666667`` 처럼 반올림해 적힌 값) **적힌 자릿수의 반올림 폭**
    (마지막 자리 반 단위 + float 표기 오차) 안에 드는 분모가 가장 작은 쌍을 찾는다 — 계수는 원천이 적은 값에서만 나오고, 고른
    쌍과 적힌 값의 차이는 원천이 적은 정밀도보다 작다. 가격 움직임은 보지 않는다.
    """
    text = str(value) if not isinstance(value, bool) and isinstance(value, (int, float)) else ""
    try:
        stated = Decimal(text)
    except InvalidOperation:
        return None
    if not stated.is_finite() or stated <= 0:
        return None
    exact = Fraction(stated)
    if exact.numerator <= TIINGO_MAX_SHARE_TERM and exact.denominator <= TIINGO_MAX_SHARE_TERM:
        return (exact.numerator, exact.denominator) if exact != 1 else None
    exponent = stated.as_tuple().exponent
    if not isinstance(exponent, int):
        return None
    tolerance = Fraction(1, 2) * Fraction(10) ** exponent + exact * Fraction(1, 2**50)
    for den in range(1, TIINGO_MAX_SHARE_TERM + 1):
        num = round(exact * den)
        if 1 <= num <= TIINGO_MAX_SHARE_TERM and abs(Fraction(num, den) - exact) <= tolerance:
            return (num, den) if num != den else None
    return None


def _tiingo(event: Mapping[str, Any], payload: Mapping[str, Any], out: NormalizedActions) -> None:
    kind = str(payload.get("type") or "")
    r = payload.get("row") or {}
    ex = parse_day(r.get("date"))
    base = _event_base(event)
    if ex is None:
        out.skipped[f"tiingo {kind or '?'}: 세션 날짜 없음"] += 1
        return
    if kind == "split":
        ratio = tiingo_share_ratio(r.get("splitFactor"))
        if ratio is None:
            out.skipped[
                f"tiingo split: splitFactor 가 정수 ≤{TIINGO_MAX_SHARE_TERM} 쌍의 주식수 비율이 아니다(분할 외 분배일 수 있음) — 원장 행 없음"
            ] += 1
            return
        action_kind = "SPLIT" if ratio[0] > ratio[1] else "REVERSE_SPLIT"
        out.rows.append(
            corporate_action_row(**base, action_kind=action_kind, ex_date=ex, ratio=ratio)
        )
        return
    if kind == "dividend":
        # 금액은 events payload 에 남는다. 통화를 말하지 않는 금액은 금액이 아니다(계약 `validate_cash`) — 배당락일만.
        out.rows.append(corporate_action_row(**base, action_kind="DIVIDEND", ex_date=ex))
        return
    out.skipped[f"tiingo:{kind or '?'}: 모르는 종류"] += 1


#: 원장 1층을 만드는 events 원천(= events 원천 계열 — 모두 단일 피드). 커밋 job 은 이 계열의 파티션만 읽는다(DAT-24c).
EVENT_SOURCES = ("dart_ds005", "kis_ksd", "kis_us_rights", MASSIVE_SOURCE_ID, TIINGO_SOURCE_ID)


def raw_actions_from_events(events: Iterable[Mapping[str, Any]]) -> NormalizedActions:
    """커밋된 `events.v1` 행들 → RAW_EVENT 행들(입력 순서대로, 결정론)."""
    out = NormalizedActions()
    handlers: dict[
        str, Callable[[Mapping[str, Any], Mapping[str, Any], NormalizedActions], None]
    ] = dict(zip(EVENT_SOURCES, (_dart, _ksd, _kis_us, _massive, _tiingo), strict=True))
    for event in events:
        handler = handlers.get(str(event.get("source_id")))
        if handler is None:
            continue
        if not event.get("instrument_id"):
            out.skipped[f"{event['source_id']}: instrument_id 없음"] += 1
            continue
        handler(event, json.loads(event["payload_json"]), out)
    for row in out.rows:
        out.counts[row["action_kind"]] += 1
    return out


def massive_actions(
    splits: Iterable[Mapping[str, Any]],
    dividends: Iterable[Mapping[str, Any]],
    *,
    resolve: Callable[[str], str | None],
    fetched_at_ns: int,
    source_revision: str,
) -> NormalizedActions:
    """Massive ``/stocks/v1/splits`` · ``/stocks/v1/dividends`` 결과 행 → RAW_EVENT(events.v1 를 거치지 않는 직결 형태).

    수집기(`providers.us.massive_corporate_actions`)는 원문을 ``events.v1`` 로 남기고 commit job 이 :func:`raw_actions_from_events`
    로 옮긴다 — 이 함수는 같은 행 규칙(:func:`_massive_row`)을 원문 목록에 바로 적용한다. 분할에는 공표 시각이 없다 → 받은
    순간(``EXACT``). 배당은 ``declaration_date`` 가 있으면 그날(``NEXT_SESSION``). ``resolve(ticker)`` = symbol master 영구 id
    (없으면 행 없음 + 사유).
    """
    out = NormalizedActions()
    for kind, items in (("split", splits), ("dividend", dividends)):
        for item in items:
            ticker = str(item.get("ticker") or "")
            instrument = resolve(ticker)
            if instrument is None:
                out.skipped[f"massive {kind}s: {ticker} 영구 id 없음"] += 1
                continue
            date_key = "execution_date" if kind == "split" else "ex_dividend_date"
            identity = item.get("id") or f"{ticker}:{item.get(date_key)}"
            declared = parse_day(item.get("declaration_date")) if kind == "dividend" else None
            base = {
                "action_id": f"{MASSIVE_SOURCE_ID}:{identity}:e0",
                "instrument_id": instrument,
                "source_id": MASSIVE_SOURCE_ID,
                "source_revision": source_revision,
                "ingested_at_ns": fetched_at_ns,
                "available_at_ns": None if declared else fetched_at_ns,
                "available_date": declared,
                "quality": "HEALTHY",
            }
            row = _massive_row(kind, item, base, out)
            if row is not None:
                out.rows.append(row)
    for row in out.rows:
        out.counts[row["action_kind"]] += 1
    return out


# ── 커밋 전 병합 ───────────────────────────────────────────────────────────


#: 팩트체크 정정의 원천 id(`normalize.fact_check.SOURCE_ID` 가 이 값을 쓴다).
FACT_CHECK_SOURCE_ID = "fact_check"


def _content(row: Mapping[str, Any]) -> tuple:
    return tuple(
        row.get(column) for column in CORPORATE_ACTION_COLUMNS if column not in _LINEAGE_COLUMNS
    )


def logical_key(row: Mapping[str, Any]) -> tuple[str, str]:
    """`stock_domain::canonical` 의 논리 사실 = (``action_id``, ``record_kind``)."""
    return str(row["action_id"]), str(row["record_kind"])


@dataclass
class MergedActions:
    #: 파티션 → 다음 generation 스냅샷(커밋된 행 + 이번 행). 바뀐 파티션만 담는다.
    snapshots: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    #: 파티션 → 이번에 덧붙인 행.
    added: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    unchanged: int = 0
    #: 정규화기가 같은 원천 이벤트를 다르게 읽어 덧붙인 다음 revision 의 행 id.
    revised: list[str] = field(default_factory=list)
    #: 커밋돼 있는데 이번 정규화가 만들지 않은 논리 사실 수(지우지 않는다 — 원장은 덧붙이기만).
    not_reproduced: int = 0
    #: 최신 revision 이 팩트체크 정정(``source_id = fact_check``)이라 원천 재정규화로 되돌리지 않은 행 id.
    held_by_fact_check: list[str] = field(default_factory=list)


def merge_actions(
    existing: Mapping[str, Iterable[Mapping[str, Any]]],
    incoming: Iterable[Mapping[str, Any]],
    *,
    partition_of: Callable[[Mapping[str, Any]], str],
) -> MergedActions:
    """커밋된 행(파티션 → 행) + 이번 정규화 행 → 바뀐 파티션의 다음 스냅샷.

    * 같은 논리 사실의 최신 revision 과 내용(계보 칸 밖 전부)이 같으면 그대로(재관측).
    * 다르면 다음 revision(``supersedes`` = 직전 행 id) — **그 행 자신의 계약 파티션**(``partition_of``)에 둔다. 직전
      행과 다른 해일 수 있다: 효력일이 없던 행(알게 된 날의 해)을 효력일을 읽게 된 판이 다시 쓰면 효력일의 해다
      (DAT-13c 실측 — 예탁원 상장일 ``YYYY/MM/DD`` 를 읽게 되자 2026 파티션 행의 다음 판이 2024 효력일을 가졌고, 계약
      `validate_partition` 이 직전 행 파티션 커밋을 거부했다). lake 커밋은 ``supersedes`` 대상을 데이터셋의 **모든**
      파티션 이력에서 증명하고(`stock_lake::commit::verify_supersedes_history`), 2층은 시장의 모든 해를 읽어 대체된
      행을 뺀다 — 파티션을 건너는 계보가 맞다. 커밋된 행은 고치지 않는다.
    * 처음 보는 사실은 ``partition_of(row)`` 의 파티션에 revision 0 으로.
    * 최신 revision 이 팩트체크 정정(``source_id = fact_check`` — 원천 행을 공시 근거로 고친 다음 revision, 대표님 2026-10-10)이면
      다른 원천의 재정규화는 그 위에 다음 revision 을 쌓지 않는다(``held_by_fact_check``) — 원천이 같은 이벤트를 다시 보내도
      정정이 원천 판으로 되돌아가지 않는다. 팩트체크 행끼리는 보통 규칙(내용이 다르면 다음 revision).
    """
    out = MergedActions()
    committed: dict[str, list[dict[str, Any]]] = {
        p: [dict(r) for r in rows] for p, rows in existing.items()
    }
    latest: dict[tuple[str, str], tuple[str, dict[str, Any]]] = {}
    for partition, rows in committed.items():
        for row in rows:
            key = logical_key(row)
            held = latest.get(key)
            if held is None or int(row["revision"]) > int(held[1]["revision"]):
                latest[key] = (partition, row)
    seen: set[tuple[str, str]] = set()
    for candidate in incoming:
        key = logical_key(candidate)
        if key in seen:
            raise ValueError(f"한 정규화에 같은 논리 사실이 두 번: {key}")
        seen.add(key)
        held = latest.get(key)
        if held is None:
            partition, row = partition_of(candidate), dict(candidate)
        elif _content(held[1]) == _content(candidate):
            out.unchanged += 1
            continue
        elif held[1].get("source_id") == FACT_CHECK_SOURCE_ID and (
            candidate.get("source_id") != FACT_CHECK_SOURCE_ID
        ):
            out.held_by_fact_check.append(str(held[1]["action_row_id"]))
            continue
        else:
            previous = held[1]
            revision = int(previous["revision"]) + 1
            row = {
                **candidate,
                "revision": revision,
                "supersedes": previous["action_row_id"],
                "action_row_id": f"{candidate['action_id']}:{candidate['action_kind']}:r{revision}",
            }
            partition = partition_of(row)
            out.revised.append(row["action_row_id"])
        out.added.setdefault(partition, []).append(row)
        latest[key] = (partition, row)
    out.not_reproduced = sum(1 for key in latest if key not in seen)
    for partition, rows in out.added.items():
        snapshot = committed.get(partition, []) + rows
        snapshot.sort(
            key=lambda r: (
                r["instrument_id"],
                r["ex_date"] or r["record_date"] or "",
                r["action_row_id"],
            )
        )
        out.snapshots[partition] = snapshot
    return out


# ── DART 주식분할·병합 공시 ↔ 예탁원 액면교체 교차 확인 ─────────────────────


@dataclass
class SplitCrosscheck:
    #: DART 공시와 예탁원 액면교체 행이 둘 다 있는 (종목, 공시 접수번호).
    matched: list[str] = field(default_factory=list)
    #: DART 공시만 있다(예탁원 행 없음) — 비율이 없어 이 단절은 계수로 설명되지 않는다.
    dart_only: list[str] = field(default_factory=list)
    #: 예탁원 액면교체만 있다(공시 목록에 없음 — 공시명 표기 차이일 수 있다).
    ksd_only: list[str] = field(default_factory=list)


def split_filing_crosscheck(
    events: Iterable[Mapping[str, Any]],
    actions: Iterable[Mapping[str, Any]],
    *,
    window_days: int = 180,
) -> SplitCrosscheck:
    """DART 주식분할·병합 결정 공시(접수일 ``d``)와 예탁원 액면교체 행(효력일 ``e``)을 ``d ≤ e ≤ d + window_days`` 로 잇는다.

    판정 칸을 만들지 않는다 — 원장 행의 품질을 올리지도 않는다. 둘 중 한쪽만 있는 것을 manifest 에 보이게 할 뿐이다.
    """
    filings = sorted(
        (str(e["instrument_id"]), str(e["available_date"] or ""), str(e["source_event_id"]))
        for e in events
        if str(e.get("source_event_kind") or "").startswith(DART_SPLIT_FILING_PREFIX)
        and e.get("instrument_id")
    )
    ksd = sorted(
        (str(a["instrument_id"]), str(a["ex_date"]), str(a["action_row_id"]))
        for a in actions
        if a.get("source_id") == "kis_ksd"
        and a.get("action_kind") in {"SPLIT", "REVERSE_SPLIT"}
        and a.get("ex_date")
    )
    out = SplitCrosscheck()
    used: set[str] = set()
    for instrument, filed, rcept in filings:
        if not filed:
            out.dart_only.append(f"{instrument} {rcept} (접수일 없음)")
            continue
        start = date.fromisoformat(filed)
        hit = next(
            (
                row_id
                for inst, ex, row_id in ksd
                if inst == instrument and 0 <= (date.fromisoformat(ex) - start).days <= window_days
            ),
            None,
        )
        if hit is None:
            out.dart_only.append(f"{instrument} {rcept} 접수 {filed}")
        else:
            used.add(hit)
            out.matched.append(f"{instrument} {rcept}")
    out.ksd_only = [f"{inst} 효력 {ex}" for inst, ex, row_id in ksd if row_id not in used]
    return out


__all__ = [
    "CORPORATE_ACTION_COLUMNS",
    "DART_DIVIDEND_FILING_KIND",
    "DART_DIVIDEND_FILING_KINDS",
    "DART_SPLIT_FILING_PREFIX",
    "MASSIVE_SOURCE_ID",
    "NORMALIZER_VERSION",
    "TIINGO_MAX_SHARE_TERM",
    "TIINGO_SOURCE_ID",
    "MergedActions",
    "NormalizedActions",
    "SplitCrosscheck",
    "corporate_action_row",
    "logical_key",
    "massive_actions",
    "merge_actions",
    "parse_count",
    "parse_day",
    "parse_decimal",
    "partition_date",
    "raw_actions_from_events",
    "split_filing_crosscheck",
    "tiingo_share_ratio",
]
