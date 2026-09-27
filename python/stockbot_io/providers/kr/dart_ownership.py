"""KR 지분 공시 → ``ownership_events.v1`` 행 (DART 지분공시 목록 + 세부 API).

1. ``list.json`` ``pblntf_ty=D``(지분공시) — 창 안의 모든 상장사 제출분(회사 지정 없이, 90일씩 나눠).
2. 보고서명으로 두 종류만 행이 된다(나머지 지분공시는 건수만 계보에):

   * ``임원ㆍ주요주주특정증권등소유상황보고서`` → ``ELESTOCK`` — 세부 = ``elestock.json``(회사별)
     ``repror``·``isu_exctv_rgist_at``·``isu_exctv_ofcps``·``isu_main_shrholdr``·
     ``sp_stock_lmp_cnt``(소유 수)·``sp_stock_lmp_irds_cnt``(증감 수)·``sp_stock_lmp_rate``·
     ``sp_stock_lmp_irds_rate``.
   * ``주식등의대량보유상황보고서`` → ``MAJORSTOCK`` — 세부 = ``majorstock.json``(회사별)
     ``report_tp``·``repror``·``stkqy``·``stkqy_irds``·``stkrt``·``stkrt_irds``·``report_resn``.

3. 세부는 ``rcept_no`` 로 목록 행과 잇는다. 세부 API 에 아직 없거나(당일 반영 지연) 회사 조회가 실패하면
   그 공시는 ``LIST_ONLY`` + 사유로 남는다(목록의 제출인 ``flr_nm`` 만).

필드 이름은 DART OpenAPI 개발가이드(DS004 지분공시 종합정보)의 표기다. 세부 행에 필요한 키가 없으면
그 회사의 세부 전체를 쓰지 않고 사유로 남긴다(형식 변화를 값으로 오독하지 않는다).
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from datetime import date, timedelta
from typing import Any

from ...ownership import event, exact_decimal, kr_importance
from ..base import ProviderError
from .dart_client import MAX_LIST_DAYS, DartClient, parse_dart_date, viewer_url

ELESTOCK_NAME = "임원ㆍ주요주주특정증권등소유상황보고서"
MAJORSTOCK_NAME = "주식등의대량보유상황보고서"
ELESTOCK_KEYS = (
    "rcept_no",
    "repror",
    "isu_exctv_rgist_at",
    "isu_exctv_ofcps",
    "isu_main_shrholdr",
    "sp_stock_lmp_cnt",
    "sp_stock_lmp_irds_cnt",
    "sp_stock_lmp_rate",
    "sp_stock_lmp_irds_rate",
)
MAJORSTOCK_KEYS = (
    "rcept_no",
    "report_tp",
    "repror",
    "stkqy",
    "stkqy_irds",
    "stkrt",
    "stkrt_irds",
    "report_resn",
)


def form_of(report_nm: str) -> str | None:
    """보고서명 → ``ELESTOCK`` | ``MAJORSTOCK`` | None. 앞의 ``[기재정정]`` 류 표지와 공백은 무시한다."""
    name = report_nm.split("]")[-1].replace(" ", "")
    if name.startswith(ELESTOCK_NAME):
        return "ELESTOCK"
    if name.startswith(MAJORSTOCK_NAME):
        return "MAJORSTOCK"
    return None


def windows(start: date, end: date, span: int = MAX_LIST_DAYS) -> list[tuple[date, date]]:
    """``[start, end]`` 를 ``span`` 일 이하 구간으로."""
    out: list[tuple[date, date]] = []
    cursor = start
    while cursor <= end:
        stop = min(end, cursor + timedelta(days=span))
        out.append((cursor, stop))
        cursor = stop + timedelta(days=1)
    return out


def list_d_filings(
    client: DartClient, start: date, end: date
) -> tuple[list[dict[str, Any]], list[str]]:
    """창 안의 지분공시 목록 전체(중복 ``rcept_no`` 는 한 번)."""
    rows: list[dict[str, Any]] = []
    revisions: list[str] = []
    seen: set[str] = set()
    for lo, hi in windows(start, end):
        page_rows, page_revisions = client.list_filings(lo, hi, "D")
        revisions.extend(page_revisions)
        for row in page_rows:
            rcept = row.get("rcept_no")
            if isinstance(rcept, str) and rcept not in seen:
                seen.add(rcept)
                rows.append(row)
    return rows, revisions


def _text(value: Any) -> str | None:
    if not isinstance(value, str):
        return None
    text = value.strip()
    return None if text in {"", "-"} else text


def elestock_relation(row: dict[str, Any]) -> str | None:
    parts = [
        _text(row.get("isu_exctv_rgist_at")),
        _text(row.get("isu_exctv_ofcps")),
        _text(row.get("isu_main_shrholdr")),
    ]
    joined = " · ".join(part for part in parts if part)
    return joined or None


def detail_rows(
    client: DartClient, endpoint: str, corp_code: str, keys: Iterable[str]
) -> dict[str, dict[str, Any]]:
    """회사 하나의 세부 행, ``rcept_no`` → 행. 키가 빠진 응답은 :class:`ProviderError`."""
    body, _, _ = client.get(endpoint, {"corp_code": corp_code})
    out: dict[str, dict[str, Any]] = {}
    for row in body.get("list", []):
        missing = [key for key in keys if key not in row]
        if missing:
            raise ProviderError(f"DART {endpoint}: row without {missing}")
        out[str(row["rcept_no"])] = row
    return out


def kr_events(
    filings: list[dict[str, Any]],
    details: dict[str, dict[str, Any]],
    detail_failures: dict[str, str],
) -> tuple[list[dict[str, Any]], int]:
    """목록 행 + 세부(``rcept_no`` → 행) → 행 목록, 두 종류가 아닌 지분공시 수.

    ``detail_failures`` = 회사(``corp_code``) → 세부를 받지 못한 사유.
    """
    events: list[dict[str, Any]] = []
    other = 0
    for row in filings:
        report_nm = _text(row.get("report_nm")) or ""
        form = form_of(report_nm)
        if form is None:
            other += 1
            continue
        rcept = _text(row.get("rcept_no"))
        filed = parse_dart_date(row.get("rcept_dt"))
        stock = _text(row.get("stock_code"))
        if rcept is None or filed is None or stock is None:
            # 상장 종목코드가 없는 회사(비상장·기타)는 데스크의 종목 축에 붙지 않는다.
            other += 1
            continue
        common = {
            "event_id": f"DART:{rcept}",
            "market": "KR",
            "instrument_id": stock,
            "name": _text(row.get("corp_name")),
            "form": form,
            "form_label": report_nm,
            "amendment": report_nm.startswith("["),
            "filed_date": filed,
            "filed_at": None,
            "url": viewer_url(rcept),
        }
        detail = details.get(rcept)
        if detail is None:
            corp = _text(row.get("corp_code")) or ""
            reason = detail_failures.get(corp) or "세부 API 에 아직 이 접수번호가 없음"
            events.append(
                event(
                    **common,
                    filer=_text(row.get("flr_nm")),
                    relation=None,
                    detail_status="LIST_ONLY",
                    detail_reason=reason,
                    importance=None,
                    importance_basis="세부 수치 없음 — 중요도 없음",
                )
            )
            continue
        if form == "ELESTOCK":
            pct_after = exact_decimal(detail.get("sp_stock_lmp_rate"))
            pct_change = exact_decimal(detail.get("sp_stock_lmp_irds_rate"))
            importance, basis = kr_importance(form, pct_after, pct_change)
            events.append(
                event(
                    **common,
                    filer=_text(detail.get("repror")) or _text(row.get("flr_nm")),
                    relation=elestock_relation(detail),
                    shares_after=exact_decimal(detail.get("sp_stock_lmp_cnt")),
                    shares_change=exact_decimal(detail.get("sp_stock_lmp_irds_cnt")),
                    pct_after=pct_after,
                    pct_change=pct_change,
                    importance=importance,
                    importance_basis=basis,
                    detail_status="PARSED",
                    detail_reason=None,
                )
            )
        else:
            pct_after = exact_decimal(detail.get("stkrt"))
            pct_change = exact_decimal(detail.get("stkrt_irds"))
            importance, basis = kr_importance(form, pct_after, pct_change)
            report_tp = _text(detail.get("report_tp"))
            events.append(
                event(
                    **common,
                    filer=_text(detail.get("repror")) or _text(row.get("flr_nm")),
                    relation="대량보유(5%)" + (f" · {report_tp}" if report_tp else ""),
                    shares_after=exact_decimal(detail.get("stkqy")),
                    shares_change=exact_decimal(detail.get("stkqy_irds")),
                    pct_after=pct_after,
                    pct_change=pct_change,
                    reason=_text(detail.get("report_resn")),
                    importance=importance,
                    importance_basis=basis,
                    detail_status="PARSED",
                    detail_reason=None,
                )
            )
    return events, other


def fetch_details(
    client: DartClient,
    filings: list[dict[str, Any]],
    cache_get: Callable[[str], dict[str, Any] | None],
    cache_put: Callable[[str, dict[str, Any]], None],
) -> tuple[dict[str, dict[str, Any]], dict[str, str]]:
    """목록의 두 종류 공시의 세부 — 캐시(``rcept_no``)에 없는 것만 회사별로 부른다.

    세부 행은 제출 뒤 바뀌지 않는다(정정은 새 접수번호) — 한 번 받은 행은 캐시에서 쓴다.
    """
    details: dict[str, dict[str, Any]] = {}
    failures: dict[str, str] = {}
    wanted: dict[tuple[str, str], set[str]] = {}
    for row in filings:
        form = form_of(_text(row.get("report_nm")) or "")
        rcept = _text(row.get("rcept_no"))
        corp = _text(row.get("corp_code"))
        if form is None or rcept is None or corp is None:
            continue
        cached = cache_get(rcept)
        if cached is not None:
            details[rcept] = cached
            continue
        endpoint = "elestock.json" if form == "ELESTOCK" else "majorstock.json"
        wanted.setdefault((corp, endpoint), set()).add(rcept)
    for (corp, endpoint), receipts in sorted(wanted.items()):
        keys = ELESTOCK_KEYS if endpoint == "elestock.json" else MAJORSTOCK_KEYS
        try:
            rows = detail_rows(client, endpoint, corp, keys)
        except ProviderError as exc:
            failures[corp] = f"세부 조회 실패: {exc}"
            continue
        for rcept in receipts:
            row = rows.get(rcept)
            if row is not None:
                details[rcept] = row
                cache_put(rcept, row)
    return details, failures


__all__ = [
    "ELESTOCK_NAME",
    "MAJORSTOCK_NAME",
    "fetch_details",
    "form_of",
    "kr_events",
    "list_d_filings",
    "windows",
]
