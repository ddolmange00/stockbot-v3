"""KR 공개매수신고서 → 현금 공개매수 가격(O-30e, 리드 2026-11-04 · 관측 → 신규 진입 제외 표지).

공개매수 대상 회사의 주식은 공개매수 가격에 묶여 위로 갈 자리가 없다(미장 현금 합병 계약과 같은 이유). 폴
(`jobs/poll_adverse_disclosures`, "KR tender offers")이 지분공시 목록(``list.json`` ``pblntf_ty=D`` ·
``pblntf_detail_ty=D004`` 공개매수)에서 공개매수신고서를 찾으면 그 원문(``document.xml``)을 한 번 읽어
``tender_offer`` 판독을 행에 싣는다. 러너는 그 판독을 제목 표지(`` [TENDER:CASH@15000]``)로 읽어 같은 회사의
공개매수결과보고서 · 철회가 나올 때까지 신규 진입을 막는다(`stock_strategy::disclosure::cash_merger_pending`).

좁히기는 확실할 때만:

* ``TENDER_CASH`` — 원문이 공개매수 가격 하나(``1주당`` · ``원``)를 적고, 원문이 적은 공개매수 대상 회사가 목록의
  회사(``corp_name``)와 같은 회사일 때(표기 차이 — ``주식회사`` · ``(주)`` · 괄호 안 영문 — 는 무시);
* ``UNJUDGEABLE`` — 원문이 없거나, 가격이 없거나 여럿이거나, 대상 회사를 못 찾거나 다를 때 — 사유를 남기고 표지 없음.

순수 함수: 받는 일은 호출자가 한다.
"""

from __future__ import annotations

import hashlib
import html
import re
from collections.abc import Mapping
from typing import Any

TENDER_CASH = "TENDER_CASH"
UNJUDGEABLE = "UNJUDGEABLE"
#: The reader's version, kept beside each reading the poll keeps (``reader``): bump it when the reading changes, and
#: the poll reads the filings read before again (``poll_adverse_disclosures``, as the SEC readers — INSTALL-20261104b
#: root cause A: a kept reading was reused forever).
READER_VERSION = 1

_TAG = re.compile(r"<[^>]+>")
_SPACE = re.compile(r"[ \t 　]+")
_PRICE = re.compile(
    r"공개\s*매수\s*가격[^0-9]{0,40}?(?:1\s*주\s*당\s*)?(?:금\s*)?"
    r"([0-9]{1,3}(?:,[0-9]{3})+|[0-9]{3,9})\s*원"
)
_TARGET = re.compile(r"(?:공개\s*매수\s*)?대상\s*회사(?:\s*명|의\s*명칭)?\s*[:：]?\s*([^\n:：]+)")
_PAREN = re.compile(r"\([^)]*\)")


def document_text(files: Mapping[str, str]) -> str:
    """원문 파일들(``document.xml`` 압축 안의 이름 → 본문)의 글자: 태그를 줄바꿈으로, 공백을 하나로."""
    text = "\n".join(files[name] for name in sorted(files))
    text = html.unescape(_TAG.sub("\n", text))
    lines = (_SPACE.sub(" ", line).strip() for line in text.splitlines())
    return "\n".join(line for line in lines if line)


def spelled(name: str) -> str:
    """회사 이름의 비교용 표기 — ``주식회사`` · ``(주)`` · ``㈜`` · 괄호 안 · 공백과 기호 없이."""
    name = name.replace("주식회사", "").replace("(주)", "").replace("㈜", "")
    name = _PAREN.sub("", name)
    return "".join(ch.lower() for ch in name if ch.isalnum())


def tender_offer_reading(
    files: Mapping[str, str] | None,
    corp_name: str,
    *,
    sha256: str | None = None,
    why: str | None = None,
) -> dict[str, Any]:
    """``tender_offer`` 판독(모듈 설명): ``TENDER_CASH`` 와 ``price_krw``(숫자만) · 근거 — 아니면 ``UNJUDGEABLE`` 와 사유."""
    if files is None:
        return {"class": UNJUDGEABLE, "why": why or "원문 없음"}
    text = document_text(files)
    digest = sha256 or hashlib.sha256(text.encode("utf-8")).hexdigest()
    prices = sorted({m.group(1).replace(",", "") for m in _PRICE.finditer(text)})
    targets = [m.group(1).strip() for m in _TARGET.finditer(text) if m.group(1).strip()]
    named = [t for t in targets if spelled(t)]
    out: dict[str, Any] = {"document_sha256": digest}
    if len(prices) != 1 or int(prices[0]) <= 0:
        why = "공개매수 가격을 원문에서 찾지 못함" if not prices else f"공개매수 가격이 여럿({', '.join(prices)})"
        return {**out, "class": UNJUDGEABLE, "why": why}
    if not named:
        return {**out, "class": UNJUDGEABLE, "why": "공개매수 대상 회사를 원문에서 찾지 못함"}
    if not any(spelled(t) == spelled(corp_name) for t in named):
        return {**out, "class": UNJUDGEABLE, "why": f"원문의 대상 회사({named[0]})가 목록의 회사({corp_name})와 다름"}
    return {**out, "class": TENDER_CASH, "price_krw": prices[0], "target": named[0]}


def is_offer(report_nm: str) -> bool:
    """공개매수신고서(정정 포함)인지 — 결과보고서 · 철회 · 의견표명서는 아니다."""
    name = report_nm.split("]")[-1].replace(" ", "")
    return name.startswith("공개매수신고서")


__all__ = ["TENDER_CASH", "UNJUDGEABLE", "document_text", "is_offer", "spelled", "tender_offer_reading"]
