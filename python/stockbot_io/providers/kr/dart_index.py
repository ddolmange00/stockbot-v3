"""DART 공시 목록의 날짜별 캐시 + 보고서명 분류 — ACCUMULATE 입력 job 의 공시 원천.

``list.json`` 은 회사 지정 없이 90일씩만 조회된다. 지난 날의 목록은 바뀌지 않으므로(그날 접수가 닫힌 뒤)
**접수가 닫힌 날**(``complete_through`` 이하)은 ``<cache>/<유형>/<YYYY-MM-DD>.json`` 에 한 번만 받아 두고
(빈 날도 빈 목록으로), 그 뒤 날짜는 매번 다시 받는다. 첫 실행은 창 전체를, 이후 실행은 새 날만 부른다.

분류(보고서명 원문 기준, 앞의 ``[기재정정]`` 류 표지 무시):

* 정기보고서 — ``사업보고서 (2025.12)`` · ``반기보고서 (2026.06)`` · ``분기보고서 (2026.03|09)`` → (``reprt_code``,
  사업연도). 12월 결산만 — 결산월이 다른 회사의 보고서는 ``None``(비12월 결산은 분기 대응을 추측하지 않는다).
* 자기주식 **직접** 취득 결정 — ``주요사항보고서(자기주식취득결정)``. ``자기주식취득신탁계약체결결정`` 은 신탁이라
  제외(§3-2 "직접취득").
* 잠정 실적 — ``영업(잠정)실적(공정공시)`` · ``연결재무제표기준영업(잠정)실적(공정공시)``.
"""

from __future__ import annotations

import contextlib
import json
import re
from collections.abc import Iterable
from datetime import date, timedelta
from pathlib import Path
from typing import Any

from ...fsio import atomic_write_json
from .dart_client import MAX_LIST_DAYS, DartClient, parse_dart_date

_PERIODIC = re.compile(r"(사업|반기|분기)보고서\s*\((\d{4})\.(\d{2})\)")
REPRT_ANNUAL = "11011"
REPRT_HALF = "11012"
REPRT_Q1 = "11013"
REPRT_Q3 = "11014"


def bare_name(report_nm: str) -> str:
    return report_nm.split("]")[-1].strip()


def periodic(report_nm: str) -> tuple[str, int, int] | None:
    """정기보고서 → (``reprt_code``, 사업연도, 결산 기준 월). 12월 결산이 아니면 None."""
    match = _PERIODIC.search(bare_name(report_nm))
    if match is None:
        return None
    kind, year, month = match.group(1), int(match.group(2)), int(match.group(3))
    if kind == "사업":
        return (REPRT_ANNUAL, year, month) if month == 12 else None
    if kind == "반기":
        return (REPRT_HALF, year, month) if month == 6 else None
    if month == 3:
        return (REPRT_Q1, year, month)
    if month == 9:
        return (REPRT_Q3, year, month)
    return None


def is_direct_buyback(report_nm: str) -> bool:
    name = bare_name(report_nm).replace(" ", "")
    return "자기주식취득결정" in name and "신탁" not in name


def is_preliminary_earnings(report_nm: str) -> bool:
    return "영업(잠정)실적" in bare_name(report_nm).replace(" ", "")


def _days(start: date, end: date) -> Iterable[date]:
    day = start
    while day <= end:
        yield day
        day += timedelta(days=1)


class FilingIndex:
    """한 공시 유형(``pblntf_ty``)의 날짜별 목록."""

    def __init__(self, client: DartClient, cache_dir: Path, pblntf_ty: str) -> None:
        self.client = client
        self.dir = cache_dir / pblntf_ty
        self.type = pblntf_ty
        self.revisions: list[str] = []

    def _path(self, day: date) -> Path:
        return self.dir / f"{day.isoformat()}.json"

    def _load(self, day: date) -> list[dict[str, Any]] | None:
        try:
            doc = json.loads(self._path(day).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        if not isinstance(doc, dict) or doc.get("date") != day.isoformat():
            return None
        rows = doc.get("rows")
        return rows if isinstance(rows, list) else None

    def _store(self, day: date, rows: list[dict[str, Any]]) -> None:
        # 캐시 실패는 다음 실행의 재조회일 뿐이다.
        with contextlib.suppress(OSError):
            atomic_write_json(
                self._path(day), {"type": self.type, "date": day.isoformat(), "rows": rows}
            )

    def rows(self, start: date, end: date, complete_through: date) -> list[dict[str, Any]]:
        """``[start, end]`` 의 목록(접수일 오름차순). 닫힌 날은 캐시, 나머지는 원천."""
        out: dict[date, list[dict[str, Any]]] = {}
        wanted: list[date] = []
        for day in _days(start, end):
            cached = self._load(day) if day <= complete_through else None
            if cached is None:
                wanted.append(day)
            else:
                out[day] = cached
        # 연속한 날들을 90일 이하 구간으로 묶어 부른다.
        runs: list[tuple[date, date]] = []
        for day in wanted:
            if (
                runs
                and day == runs[-1][1] + timedelta(days=1)
                and (day - runs[-1][0]).days <= MAX_LIST_DAYS
            ):
                runs[-1] = (runs[-1][0], day)
            else:
                runs.append((day, day))
        for lo, hi in runs:
            fetched, revisions = self.client.list_filings(lo, hi, self.type)
            self.revisions.extend(revisions)
            by_day: dict[date, list[dict[str, Any]]] = {day: [] for day in _days(lo, hi)}
            for row in fetched:
                filed = parse_dart_date(row.get("rcept_dt"))
                if filed is None:
                    continue
                day = date.fromisoformat(filed)
                if lo <= day <= hi:
                    by_day[day].append(row)
            for day, day_rows in by_day.items():
                out[day] = day_rows
                if day <= complete_through:
                    self._store(day, day_rows)
        return [row for day in sorted(out) for row in out[day]]


__all__ = [
    "REPRT_ANNUAL",
    "REPRT_HALF",
    "REPRT_Q1",
    "REPRT_Q3",
    "FilingIndex",
    "is_direct_buyback",
    "is_preliminary_earnings",
    "periodic",
]
