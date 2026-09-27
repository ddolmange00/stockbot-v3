"""``ownership_events.v1`` — 지분 변동 공시를 사실 행으로(KR DART · US SEC EDGAR).

문서 하나 = 한 시장의 최근 ``window`` 일 제출분. ``stock-surface`` 의 이벤트 레이더 지분 줄
(``ui.event_radar.v1`` ``OWNERSHIP``)이 읽고, ACCUMULATE 입력 job(``ingest_acc_inputs``)이 내부자
보고의 존재를 여기서 가져간다. 해석(LLM) 없음 — 사실과 선언된 규칙의 중요도만.

.. code-block:: json

    {"schema": "ownership_events.v1", "market": "KR", "produced_at_ns": 0,
     "window": {"from": "2026-08-28", "through": "2026-09-26"},
     "importance_rule": "ownership_importance.v1: …",
     "sources": [{"source_id": "dart_list_D", "status": "OK", "detail": "…",
                  "complete_from": "2026-08-28", "complete_through": "2026-09-26", "revision": "sha256:…"}],
     "events": [{"event_id": "DART:20260926000123", "market": "KR", "instrument_id": "005930",
                 "name": "삼성전자", "form": "ELESTOCK", "form_label": "임원ㆍ주요주주특정증권등소유상황보고서",
                 "amendment": false, "filer": "홍길동", "relation": "등기임원 · 대표이사",
                 "filed_date": "2026-09-26", "filed_at": null,
                 "shares_after": "1000", "shares_change": "100", "pct_after": "0.01", "pct_change": "0",
                 "transaction_codes": [], "transaction_price": null, "reason": null,
                 "importance": "INFO", "importance_basis": "…", "url": "https://dart.fss.or.kr/…",
                 "detail_status": "PARSED", "detail_reason": null}]}

규칙:

* 수·비율은 원문 그대로의 정확한 값 — 주식 수·비율·가격 모두 소수 문자열(``Decimal`` 정규화 — SEC 는
  소수 주식이 있다). 없거나 ``-`` 이면 ``null``(0 이 아니다).
* ``filed_date`` = 제출일(원천 날짜). ``filed_at`` = 원천이 시각을 줄 때만(SEC ``acceptanceDateTime``
  원문), DART 는 늘 ``null`` — 시각을 지어내지 않는다.
* 세부(수량·비율)를 받지 못한 공시도 목록에서 빠지지 않는다: ``detail_status = "LIST_ONLY"`` + 사유,
  수치 ``null``, 중요도 ``null``.
* 중요도 = :data:`IMPORTANCE_RULE` (선언 규칙 · [U] 출발값). 판단 권한 없음 — 표시 정렬용이다.
"""

from __future__ import annotations

from decimal import Decimal, InvalidOperation
from typing import Any

SCHEMA = "ownership_events.v1"
FILE_SUFFIX = ".ownership_events.v1.json"

#: 선언 규칙(표시 정렬용 · 매매 권한 없음). 임계는 근거 없는 출발값 [U] — 측정 뒤 조정.
IMPORTANCE_RULE = (
    "ownership_importance.v1: "
    "KR 대량보유(5%) = 5% 선을 넘거나 내려가면·|Δ비율| >= 1.00%p 이면 HIGH, 그 밖 MEDIUM · "
    "KR 임원·주요주주 = |Δ비율| >= 1.00%p HIGH, >= 0.10%p MEDIUM, 그 밖 INFO · "
    "US Form 4 = 장내 매수(P) 포함 HIGH, 장내 매도(S) 포함 MEDIUM, 그 밖(부여·행사·세금·증여) INFO · "
    "US 13D = HIGH, 13G = MEDIUM · 세부 수치를 받지 못한 공시 = 중요도 없음(null)"
)
HIGH_PCT = Decimal("1.00")
MEDIUM_PCT = Decimal("0.10")
MAJOR_HOLDER_LINE = Decimal("5")


def exact_int(text: Any) -> int | None:
    """``"1,234"`` · ``"-12"`` · ``1234`` → 정수. ``-``·빈칸·소수·그 밖은 None."""
    if isinstance(text, bool):
        return None
    if isinstance(text, int):
        return text
    if not isinstance(text, str):
        return None
    raw = text.strip().replace(",", "")
    if raw in {"", "-"}:
        return None
    sign = -1 if raw.startswith("-") else 1
    digits = raw.lstrip("+-")
    if not digits.isdigit():
        return None
    return sign * int(digits)


def exact_decimal(text: Any) -> str | None:
    """``"12.34"`` · ``"-0.5"`` → 정규화한 소수 문자열(``"12.34"`` · ``"-0.5"``). 없거나 수가 아니면 None."""
    if isinstance(text, bool) or text is None:
        return None
    raw = str(text).strip().replace(",", "")
    if raw in {"", "-"}:
        return None
    try:
        value = Decimal(raw)
    except InvalidOperation:
        return None
    if not value.is_finite():
        return None
    normalized = format(value.normalize(), "f")
    return "0" if normalized in {"-0", "0"} else normalized


def _dec(text: str | None) -> Decimal | None:
    return None if text is None else Decimal(text)


def kr_importance(
    form: str, pct_after: str | None, pct_change: str | None
) -> tuple[str | None, str]:
    """:data:`IMPORTANCE_RULE` 의 KR 행."""
    after, change = _dec(pct_after), _dec(pct_change)
    if change is None:
        return None, "비율 증감 없음 — 중요도 없음"
    if form == "MAJORSTOCK":
        if after is not None:
            before = after - change
            if (before < MAJOR_HOLDER_LINE) != (after < MAJOR_HOLDER_LINE):
                return "HIGH", "5% 선 통과"
        if abs(change) >= HIGH_PCT:
            return "HIGH", f"|Δ비율| {abs(change)}%p >= {HIGH_PCT}%p"
        return "MEDIUM", "대량보유 보고"
    if abs(change) >= HIGH_PCT:
        return "HIGH", f"|Δ비율| {abs(change)}%p >= {HIGH_PCT}%p"
    if abs(change) >= MEDIUM_PCT:
        return "MEDIUM", f"|Δ비율| {abs(change)}%p >= {MEDIUM_PCT}%p"
    return "INFO", f"|Δ비율| {abs(change)}%p < {MEDIUM_PCT}%p"


def us_importance(form: str, codes: list[str]) -> tuple[str | None, str]:
    """:data:`IMPORTANCE_RULE` 의 US 행."""
    if form in {"SC13D"}:
        return "HIGH", "13D(경영 참여 목적 가능 대량보유)"
    if form in {"SC13G"}:
        return "MEDIUM", "13G(단순 투자 대량보유)"
    if not codes:
        return None, "거래 코드 없음 — 중요도 없음"
    if "P" in codes:
        return "HIGH", "장내 매수(P) 포함"
    if "S" in codes:
        return "MEDIUM", "장내 매도(S) 포함"
    return "INFO", f"거래 코드 {'/'.join(sorted(set(codes)))}(장내 매매 아님)"


def event(
    *,
    event_id: str,
    market: str,
    instrument_id: str,
    name: str | None,
    form: str,
    form_label: str,
    amendment: bool,
    filer: str | None,
    relation: str | None,
    filed_date: str,
    filed_at: str | None,
    url: str,
    detail_status: str,
    detail_reason: str | None,
    shares_after: str | None = None,
    shares_change: str | None = None,
    pct_after: str | None = None,
    pct_change: str | None = None,
    transaction_codes: list[str] | None = None,
    transaction_price: str | None = None,
    reason: str | None = None,
    importance: str | None = None,
    importance_basis: str = "",
) -> dict[str, Any]:
    """``ownership_events.v1`` 한 행(모든 키가 늘 있다 — 없는 값은 null)."""
    if detail_status not in {"PARSED", "LIST_ONLY"}:
        raise ValueError(f"detail_status {detail_status!r}")
    if detail_status == "LIST_ONLY" and not detail_reason:
        raise ValueError("a LIST_ONLY event states why")
    return {
        "event_id": event_id,
        "market": market,
        "instrument_id": instrument_id,
        "name": name,
        "form": form,
        "form_label": form_label,
        "amendment": amendment,
        "filer": filer,
        "relation": relation,
        "filed_date": filed_date,
        "filed_at": filed_at,
        "shares_after": shares_after,
        "shares_change": shares_change,
        "pct_after": pct_after,
        "pct_change": pct_change,
        "transaction_codes": list(transaction_codes or []),
        "transaction_price": transaction_price,
        "reason": reason,
        "importance": importance,
        "importance_basis": importance_basis,
        "url": url,
        "detail_status": detail_status,
        "detail_reason": detail_reason,
    }


def document(
    *,
    market: str,
    produced_at_ns: int,
    window: tuple[str, str],
    sources: list[dict[str, Any]],
    events: list[dict[str, Any]],
) -> dict[str, Any]:
    """제출일 내림차순 → 시각 → id 로 정렬한 문서."""
    ordered = sorted(
        events,
        key=lambda row: (row["filed_date"], row["filed_at"] or "", row["event_id"]),
        reverse=True,
    )
    return {
        "schema": SCHEMA,
        "market": market,
        "produced_at_ns": produced_at_ns,
        "window": {"from": window[0], "through": window[1]},
        "importance_rule": IMPORTANCE_RULE,
        "sources": sources,
        "events": ordered,
    }


__all__ = [
    "FILE_SUFFIX",
    "IMPORTANCE_RULE",
    "SCHEMA",
    "document",
    "event",
    "exact_decimal",
    "exact_int",
    "kr_importance",
    "us_importance",
]
