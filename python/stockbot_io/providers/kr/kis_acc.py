"""KIS 시세 전용 키로 받는 HIDDEN_GEM 입력 — 증권사 투자의견 원장(② 커버리지 증거).

* 투자의견 = ``FHKST663300C0`` ``invest-opinion`` → ``output`` 최대 100행 · ``stck_bsop_date``(의견 날짜).
  2026-10-21 정의(정민님 위임 결정, ``STRATEGY.md`` §3-2): 커버리지 = 투자의견을 낸 리포트이므로 이 원장이 조회 구간의
  센서스다(투자의견 없는 리포트는 커버리지로 세지 않는다). 100행 상한은 리포트가 있는 종목만 자르므로 0건 판정에 영향 없다.

종목별 외국인·기관 수급(③ streak)은 정본 ``investor_flows`` 데이터셋에서 읽는다(DAT-29 ②,
``jobs/ingest_acc_inputs.py``) — 여기서 KIS 를 직접 부르지 않는다.

``providers/kis.py`` 의 시세 전용 클라이언트로만 부른다(계좌 변수 있으면 시작하지 않음).
"""

from __future__ import annotations

import re
from datetime import date
from typing import Any

from ..base import ProviderError
from ..kis import KisQuoteClient

OPINION_PATH = "/uapi/domestic-stock/v1/quotations/invest-opinion"
OPINION_TR = "FHKST663300C0"
OPINION_SCREEN = "16633"


def _iso(text: Any) -> str | None:
    if not isinstance(text, str) or not re.fullmatch(r"[0-9]{8}", text.strip()):
        return None
    raw = text.strip()
    try:
        return date(int(raw[:4]), int(raw[4:6]), int(raw[6:])).isoformat()
    except ValueError:
        return None


def parse_opinion_dates(body: dict[str, Any]) -> list[str]:
    rows = body.get("output")
    if not isinstance(rows, list):
        raise ProviderError(f"{OPINION_TR}: output is not a list")
    out: set[str] = set()
    for row in rows:
        if isinstance(row, dict):
            day = _iso(row.get("stck_bsop_date"))
            if day is not None:
                out.add(day)
    return sorted(out)


def fetch_opinion_dates(client: KisQuoteClient, code: str, start: date, end: date) -> list[str]:
    body = client.get(
        OPINION_PATH,
        OPINION_TR,
        {
            "FID_COND_MRKT_DIV_CODE": "J",
            "FID_COND_SCR_DIV_CODE": OPINION_SCREEN,
            "FID_INPUT_ISCD": code,
            "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": end.strftime("%Y%m%d"),
        },
    )
    return parse_opinion_dates(body)


__all__ = [
    "fetch_opinion_dates",
    "parse_opinion_dates",
]
