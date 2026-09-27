"""KIS 시세 전용 키로 받는 HIDDEN_GEM 입력 두 가지 — 종목별 외국인·기관 일별 순매수(③ streak)와
증권사 투자의견 원장(② 커버리지 증거).

* 수급 = ``FHPTJ04160001`` ``investor-trade-by-stock-daily`` → ``output2`` 30행(최근 먼저) ·
  ``stck_bsop_date``·``frgn_ntby_qty``·``orgn_ntby_qty``(주). ``FID_INPUT_DATE_1`` 은 거래일이어야 한다.
  종목별 이력 캐시에 이어 붙인다 — 새 묶음이 캐시의 마지막 날과 겹칠 때만 잇고(연속 거래일이 보장된다),
  겹치지 않으면 캐시를 버리고 새 묶음부터 다시 쌓는다. 값이 빠진 날이 있으면 그 날 이후만 남긴다(빈 날을
  0 으로 메우면 streak 를 거짓으로 끊거나 잇는다).
* 투자의견 = ``FHKST663300C0`` ``invest-opinion`` → ``output`` 최대 100행 · ``stck_bsop_date``(의견 날짜).
  센서스가 아니다(투자의견 없는 리포트는 원장에 없다) — 커널은 날짜가 있을 때 "커버리지 있음"만 판정한다.

두 TR 모두 ``providers/kis.py`` 의 시세 전용 클라이언트로만 부른다(계좌 변수 있으면 시작하지 않음).
"""

from __future__ import annotations

import contextlib
import re
from datetime import date
from pathlib import Path
from typing import Any

from ...fsio import atomic_write_json, read_json
from ..base import ProviderError
from ..kis import KisQuoteClient

FLOW_PATH = "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily"
FLOW_TR = "FHPTJ04160001"
OPINION_PATH = "/uapi/domestic-stock/v1/quotations/invest-opinion"
OPINION_TR = "FHKST663300C0"
OPINION_SCREEN = "16633"
#: 캐시에 남기는 최대 거래일 수(60 달력일 창 + 여유).
FLOW_KEEP = 120


def _iso(text: Any) -> str | None:
    if not isinstance(text, str) or not re.fullmatch(r"[0-9]{8}", text.strip()):
        return None
    raw = text.strip()
    try:
        return date(int(raw[:4]), int(raw[4:6]), int(raw[6:])).isoformat()
    except ValueError:
        return None


def _shares(text: Any) -> int | None:
    if not isinstance(text, str):
        return None
    raw = text.strip().replace(",", "")
    if not re.fullmatch(r"[+-]?[0-9]+", raw):
        return None
    return int(raw)


def parse_flow_rows(body: dict[str, Any]) -> list[dict[str, Any]]:
    """응답 → 오름차순 ``[{date, foreign, institution}]`` (값이 빠진 날 이후만)."""
    rows = body.get("output2")
    if not isinstance(rows, list):
        raise ProviderError(f"{FLOW_TR}: output2 is not a list")
    parsed: list[dict[str, Any]] = []
    for row in rows:
        if not isinstance(row, dict):
            raise ProviderError(f"{FLOW_TR}: a row is not an object")
        day = _iso(row.get("stck_bsop_date"))
        if day is None:
            continue  # 날짜 없는 꼬리 행(빈 칸)은 행이 아니다
        parsed.append(
            {
                "date": day,
                "foreign": _shares(row.get("frgn_ntby_qty")),
                "institution": _shares(row.get("orgn_ntby_qty")),
            }
        )
    parsed.sort(key=lambda row: row["date"])
    # 값이 빠진 날이 있으면 그 날 이후만 — 연속이 증명되는 꼬리.
    cut = 0
    for index, row in enumerate(parsed):
        if row["foreign"] is None or row["institution"] is None:
            cut = index + 1
    return parsed[cut:]


def fetch_flow_rows(client: KisQuoteClient, code: str, trading_date: date) -> list[dict[str, Any]]:
    body = client.get(
        FLOW_PATH,
        FLOW_TR,
        {
            "FID_COND_MRKT_DIV_CODE": "J",
            "FID_INPUT_ISCD": code,
            "FID_INPUT_DATE_1": trading_date.strftime("%Y%m%d"),
            "FID_ORG_ADJ_PRC": "",
            "FID_ETC_CLS_CODE": "",
        },
    )
    return parse_flow_rows(body)


def merge_flows(
    cached: list[dict[str, Any]], fresh: list[dict[str, Any]]
) -> tuple[list[dict[str, Any]], bool]:
    """캐시 + 새 묶음 → 연속 이력, 그리고 겹친 날의 값이 달라졌는지(달라지면 새 값 + DEGRADED).

    두 묶음이 한 날이라도 겹칠 때만 잇는다 — 둘 다 연속 거래일이므로 합집합도 연속이다. 겹치지 않으면
    사이 거래일을 증명할 수 없어, 새 묶음이 더 최근이면 새 묶음부터 다시 쌓고, 더 과거면 버린다.
    """
    if not fresh:
        return cached, False
    if not cached:
        return fresh[-FLOW_KEEP:], False
    overlaps = fresh[0]["date"] <= cached[-1]["date"] and fresh[-1]["date"] >= cached[0]["date"]
    if not overlaps:
        if fresh[0]["date"] > cached[-1]["date"]:
            return fresh[-FLOW_KEEP:], False
        return cached, False
    by_date = {row["date"]: row for row in cached}
    changed = False
    for row in fresh:
        old = by_date.get(row["date"])
        if old is not None and (old["foreign"], old["institution"]) != (
            row["foreign"],
            row["institution"],
        ):
            changed = True
        by_date[row["date"]] = row
    merged = [by_date[key] for key in sorted(by_date)]
    return merged[-FLOW_KEEP:], changed


class FlowHistory:
    """``<cache>/<code>.json`` = ``{"rows": [...]}`` — 종목별 연속 이력."""

    def __init__(self, cache_dir: Path) -> None:
        self.dir = cache_dir

    def load(self, code: str) -> list[dict[str, Any]]:
        doc = read_json(self.dir / f"{code}.json")
        rows = doc.get("rows") if isinstance(doc, dict) else None
        if not isinstance(rows, list):
            return []
        good = [
            row
            for row in rows
            if isinstance(row, dict)
            and isinstance(row.get("date"), str)
            and isinstance(row.get("foreign"), int)
            and isinstance(row.get("institution"), int)
        ]
        return good if len(good) == len(rows) else []

    def store(self, code: str, rows: list[dict[str, Any]]) -> None:
        # 캐시 실패는 다음 실행의 재조회일 뿐이다.
        with contextlib.suppress(OSError):
            atomic_write_json(self.dir / f"{code}.json", {"rows": rows})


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
    "FlowHistory",
    "fetch_flow_rows",
    "fetch_opinion_dates",
    "merge_flows",
    "parse_flow_rows",
    "parse_opinion_dates",
]
