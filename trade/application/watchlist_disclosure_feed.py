"""Fast, durable disclosure feed for the Desk watchlist.

The full company-analysis producer intentionally performs deep, per-company DART work.  That is
too expensive for the operator's "did anything new arrive?" question.  This module instead reads
the official market-wide OpenDART receipt index, filters it by the active watchlist, and persists a
small point-in-time feed.  Important new KR receipts receive a bounded document fetch so the
existing filing-digest worker can summarize their cached source without delaying index discovery.

The feed is research-only.  Deterministic title classification remains separate from the local LLM
digest, and neither result is an order instruction or a trading-policy input.
"""
from __future__ import annotations

from collections.abc import Callable, Collection, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from trade.application.filing_digest import document_fingerprint
from trade.application.filing_intelligence import build_filing_findings
from trade.observe.providers.dart_client import DartApiError
from trade.observe.providers.dart_document_metrics import load_document_html_cached
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.strategy.signals.fundamentals.dart_disclosure import classify_disclosure
from trade.strategy.signals.fundamentals.dart_disclosure_enrich import (
    KIND_CAPITAL,
    KIND_CATALYST,
    KIND_EARNINGS,
    KIND_HARD,
    KIND_OPS,
    KIND_OWNERSHIP,
    KIND_ROUTINE,
    dart_viewer_url,
    enrich_disclosure_title,
    sector_priority_score,
)

WATCHLIST_DISCLOSURE_SCHEMA = "watchlist_disclosures.v1"
DART_LIST_URL = "https://opendart.fss.or.kr/api/list.json"
POLL_INTERVAL_SECONDS = 300
DEFAULT_RETENTION_DAYS = 14
DEFAULT_BOOTSTRAP_DAYS = 2
DEFAULT_MAX_PAGES = 50
DEFAULT_MAX_DOCUMENT_FETCHES = 4
_PAGE_COUNT = 100
_DART_OK = "000"
_DART_NO_DATA = "013"
_KST_OFFSET = timedelta(hours=9)
_IMPORTANT_KINDS = frozenset({
    KIND_HARD,
    KIND_CAPITAL,
    KIND_CATALYST,
    KIND_EARNINGS,
    KIND_OWNERSHIP,
    KIND_OPS,
})

DartGetJson = Callable[[str, dict[str, str]], Mapping[str, Any]]
DartGetBytes = Callable[[str, dict[str, str]], bytes]
SecFetchFilings = Callable[[str, str], Sequence[Mapping[str, Any]]]


@dataclass(frozen=True)
class DartMarketFiling:
    symbol: str
    company_name: str
    corp_code: str
    corp_cls: str
    title: str
    receipt_no: str
    filed_date: str
    filer_name: str | None
    remarks: str | None


def _canonical_date(value: object) -> str | None:
    text = str(value or "").strip()
    if len(text) != 8 or not text.isdigit():
        return None
    try:
        parsed = datetime.strptime(text, "%Y%m%d")
    except ValueError:
        return None
    return parsed.strftime("%Y-%m-%d")


def _positive_int(value: object, default: int = 0) -> int:
    try:
        number = int(value)
    except (TypeError, ValueError):
        return default
    return number if number >= 0 else default


def parse_dart_market_page(payload: object) -> tuple[tuple[DartMarketFiling, ...], int]:
    """Parse one official ``list.json`` page without treating an API error as an empty market."""
    if not isinstance(payload, Mapping):
        raise DartApiError("DART market disclosure payload is not an object")
    status = str(payload.get("status") or "")
    if status == _DART_NO_DATA:
        return (), 0
    if status != _DART_OK:
        raise DartApiError(f"DART market disclosure status={status or 'MISSING'}")
    raw_rows = payload.get("list")
    if not isinstance(raw_rows, list):
        raise DartApiError("DART status=000 but market disclosure list is invalid")
    total_pages = _positive_int(payload.get("total_page"), 1)
    rows: list[DartMarketFiling] = []
    for raw in raw_rows:
        if not isinstance(raw, Mapping):
            continue
        symbol = str(raw.get("stock_code") or "").strip().upper()
        corp_code = str(raw.get("corp_code") or "").strip()
        title = str(raw.get("report_nm") or "").strip()
        receipt_no = str(raw.get("rcept_no") or "").strip()
        filed_date = _canonical_date(raw.get("rcept_dt"))
        if (
            len(symbol) != 6
            or not symbol.isalnum()
            or len(corp_code) != 8
            or not corp_code.isdigit()
            or len(receipt_no) != 14
            or not receipt_no.isdigit()
            or not title
            or filed_date is None
        ):
            continue
        rows.append(DartMarketFiling(
            symbol=symbol,
            company_name=str(raw.get("corp_name") or "").strip() or symbol,
            corp_code=corp_code,
            corp_cls=str(raw.get("corp_cls") or "").strip(),
            title=title,
            receipt_no=receipt_no,
            filed_date=filed_date,
            filer_name=str(raw.get("flr_nm") or "").strip() or None,
            remarks=str(raw.get("rm") or "").strip() or None,
        ))
    return tuple(rows), total_pages


def fetch_dart_watchlist_filings(
    get_json: DartGetJson,
    api_key: str,
    *,
    symbols: Collection[str],
    begin_date: str,
    end_date: str,
    known_market_receipts: Collection[str] = (),
    max_pages: int = DEFAULT_MAX_PAGES,
) -> tuple[tuple[DartMarketFiling, ...], dict[str, Any]]:
    """Fetch newest-first market pages and stop after reaching an entirely known page.

    ``known_market_receipts`` intentionally covers the market index, not only watchlist matches.
    Otherwise a page containing 100 unrelated issuers could never prove that the incremental tail
    was already scanned.  A hard page cap is reported as partial coverage instead of hidden.
    """
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("DART api_key is required")
    begin = begin_date.replace("-", "")
    end = end_date.replace("-", "")
    if _canonical_date(begin) is None or _canonical_date(end) is None or begin > end:
        raise ValueError("begin_date/end_date must be an ordered calendar date")
    wanted = {str(symbol).strip().upper() for symbol in symbols if str(symbol).strip()}
    known = {str(receipt).strip() for receipt in known_market_receipts}
    matched: dict[str, DartMarketFiling] = {}
    seen_receipts: list[str] = []
    total_pages = 0
    pages_fetched = 0
    stopped_on_known_tail = False
    limit = max(1, int(max_pages))
    for page_no in range(1, limit + 1):
        payload = get_json(DART_LIST_URL, {
            "crtfc_key": api_key.strip(),
            "bgn_de": begin,
            "end_de": end,
            "last_reprt_at": "N",
            "sort": "date",
            "sort_mth": "desc",
            "page_no": str(page_no),
            "page_count": str(_PAGE_COUNT),
        })
        page, reported_total = parse_dart_market_page(payload)
        pages_fetched += 1
        total_pages = max(total_pages, reported_total)
        page_receipts = [item.receipt_no for item in page]
        seen_receipts.extend(page_receipts)
        for item in page:
            if item.symbol in wanted:
                matched[item.receipt_no] = item
        if not page or page_no >= reported_total:
            break
        if page_no > 1 and known and page_receipts and all(
            receipt in known for receipt in page_receipts
        ):
            stopped_on_known_tail = True
            break
    truncated = bool(total_pages and pages_fetched < total_pages and not stopped_on_known_tail)
    return (
        tuple(sorted(matched.values(), key=lambda item: item.receipt_no, reverse=True)),
        {
            "pages_fetched": pages_fetched,
            "total_pages": total_pages,
            "truncated": truncated,
            "stopped_on_known_tail": stopped_on_known_tail,
            "seen_market_receipts": list(dict.fromkeys(seen_receipts))[:5000],
        },
    )


def _watchlist_identity(rows: Sequence[Mapping[str, Any]]) -> tuple[dict[str, str], dict[str, str]]:
    kr: dict[str, str] = {}
    us: dict[str, str] = {}
    for row in rows:
        if not isinstance(row, Mapping) or row.get("active") is False:
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if not symbol:
            continue
        name = str(row.get("name") or row.get("display_name") or symbol).strip() or symbol
        market = str(row.get("market") or "KR").strip().upper()
        (us if market == "US" else kr)[symbol] = name
    return kr, us


def _importance(kind: str, risk_level: str) -> str:
    if risk_level == "CRITICAL" or kind == KIND_HARD:
        return "CRITICAL"
    if risk_level == "RISK" or kind == KIND_CAPITAL:
        return "HIGH"
    if risk_level == "CAUTION" or kind in {KIND_CATALYST, KIND_EARNINGS, KIND_OPS}:
        return "MEDIUM"
    return "INFO"


def _dart_row(
    filing: DartMarketFiling,
    *,
    name: str,
    first_seen_at_utc: str,
    previous: Mapping[str, Any] | None,
) -> dict[str, Any]:
    classified = classify_disclosure(filing.title)
    enriched = enrich_disclosure_title(filing.title, classification=classified)
    prior = previous if isinstance(previous, Mapping) else {}
    document_status = str(prior.get("document_status") or "")
    if not document_status:
        document_status = "NOT_REQUESTED" if enriched.kind == KIND_ROUTINE else "PENDING"
    return {
        "event_id": f"DART:{filing.receipt_no}",
        "source": "OpenDART",
        "market": "KR",
        "symbol": filing.symbol,
        "name": name or filing.company_name,
        "company_name": filing.company_name,
        "corp_code": filing.corp_code,
        "corp_cls": filing.corp_cls,
        "receipt_no": filing.receipt_no,
        "title": filing.title,
        "filed_date": filing.filed_date,
        "accepted_at": None,
        "filer_name": filing.filer_name,
        "remarks": filing.remarks,
        "form_type": enriched.kind,
        "form_label": enriched.kind_label,
        "category": enriched.category,
        "category_label": enriched.category_label,
        "risk_level": enriched.risk_level,
        "importance": _importance(enriched.kind, enriched.risk_level),
        "summary_line": enriched.summary_line,
        "why_it_matters": enriched.why_for_sector,
        "filing_items": list(enriched.filing_items),
        "source_url": dart_viewer_url(filing.receipt_no),
        "first_seen_at_utc": str(prior.get("first_seen_at_utc") or first_seen_at_utc),
        "document_status": document_status,
        "source_doc_fingerprint": prior.get("source_doc_fingerprint"),
        "findings": prior.get("findings") if isinstance(prior.get("findings"), list) else [],
    }


def _sec_interpretation(form: str, items: Sequence[str]) -> tuple[str, str, str]:
    normalized = str(form or "").strip().upper()
    item_text = ", ".join(str(item) for item in items if str(item).strip())
    if normalized.startswith("8-K"):
        suffix = f" 신고 Item {item_text}" if item_text else ""
        return "주요 경영 이벤트", f"SEC 8-K{suffix}", "실적·계약·자본·경영진 변화를 원문에서 확인"
    if normalized in {"10-Q", "10-Q/A"}:
        return "분기보고", "분기 실적·재무·사업 위험 업데이트", "직전 분기 대비 실적과 위험요인 변화 확인"
    if normalized in {"10-K", "10-K/A"}:
        return "연차보고", "연간 실적·재무·사업 위험 업데이트", "사업 구조와 장기 위험요인 변화 확인"
    # Form 4 계열만 내부자 거래다.  ``startswith("4")`` 는 40-F(외국기업 연차보고)·424B(증권신고
    # 효력발생 투자설명서)까지 내부자 거래로 오분류하므로 정확 일치로만 판정한다.
    if normalized in {"4", "4/A"}:
        return "내부자 거래", "임원·주요주주의 증권 거래 보고", "거래 성격과 직접·간접 보유 변화를 확인"
    if normalized.startswith(("SC 13D", "SC 13G")):
        return "대량보유", "5% 이상 지분 보유 또는 변경 보고", "보유 목적과 지분율 변화를 확인"
    if normalized.startswith(("S-", "424B")):
        return "자본조달", f"{normalized} 증권 발행 관련 보고", "희석 가능성과 조달 조건을 확인"
    return "기타 공시", f"SEC {normalized or '공시'} 제출", "보고서 형식과 원문 핵심 변경사항을 확인"


def _sec_row(
    raw: Mapping[str, Any], *, symbol: str, name: str, first_seen_at_utc: str,
    previous: Mapping[str, Any] | None,
) -> dict[str, Any] | None:
    accession = str(raw.get("accession_number") or "").strip()
    filed_date = str(raw.get("filed_date") or "").strip()
    form = str(raw.get("form") or "").strip().upper()
    url = str(raw.get("archive_url") or "").strip()
    if not accession or _canonical_date(filed_date.replace("-", "")) is None or not form:
        return None
    items = raw.get("items") if isinstance(raw.get("items"), list | tuple) else ()
    label, summary, why = _sec_interpretation(form, items)
    prior = previous if isinstance(previous, Mapping) else {}
    important = form.startswith(("8-K", "10-Q", "10-K", "4", "SC 13", "S-", "424B"))
    return {
        "event_id": f"SEC:{symbol}:{accession}",
        "source": "SEC EDGAR",
        "market": "US",
        "symbol": symbol,
        "name": name,
        "receipt_no": accession,
        "title": f"{form} · {name}",
        "filed_date": filed_date,
        "accepted_at": str(raw.get("accepted_at") or "").strip() or None,
        "form_type": form,
        "form_label": label,
        "category": "sec_filing",
        "category_label": label,
        "risk_level": "INFO",
        "importance": "MEDIUM" if important else "INFO",
        "summary_line": summary,
        "why_it_matters": why,
        "filing_items": [str(item) for item in items if str(item).strip()],
        "source_url": url if url.startswith("https://") else None,
        "first_seen_at_utc": str(prior.get("first_seen_at_utc") or first_seen_at_utc),
        "document_status": "METADATA",
        "source_doc_fingerprint": None,
        "findings": [],
    }


def _parse_iso(value: object) -> datetime | None:
    if not isinstance(value, str) or not value.strip():
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        return None
    return parsed.astimezone(UTC)


def _retention_timestamp(row: Mapping[str, Any]) -> datetime | None:
    """행의 보존 기준 시각.  판독 불가면 ``None`` — 예외를 올려 refresh 전체를 죽이지 않는다."""
    stamp = _parse_iso(row.get("accepted_at")) or _parse_iso(row.get("first_seen_at_utc"))
    if stamp is not None:
        return stamp
    filed = str(row.get("filed_date") or "").strip()
    try:
        parsed = datetime.strptime(filed, "%Y-%m-%d")
    except ValueError:
        return None
    return parsed.replace(tzinfo=UTC)


def _document_priority(row: Mapping[str, Any]) -> tuple[int, str, str]:
    kind = str(row.get("form_type") or "")
    score = sector_priority_score(
        kind,
        sector=None,
        action=None,
        category=str(row.get("category") or "neutral"),
    )
    return score, str(row.get("filed_date") or ""), str(row.get("receipt_no") or "")


def _enrich_dart_documents(
    rows: list[dict[str, Any]],
    *,
    get_bytes: DartGetBytes | None,
    api_key: str | None,
    cache_dir: Path,
    limit: int,
) -> int:
    if get_bytes is None or not api_key or limit <= 0:
        return 0
    candidates = [
        row for row in rows
        if row.get("source") == "OpenDART"
        and row.get("form_type") in _IMPORTANT_KINDS
        and row.get("document_status") != "PARSED"
    ]
    candidates.sort(key=_document_priority, reverse=True)
    fetched = 0
    for row in candidates[:limit]:
        receipt = str(row.get("receipt_no") or "")
        try:
            html = load_document_html_cached(
                get_bytes,
                api_key,
                receipt,
                cache_dir / f"doc_html_{receipt}.json",
            )
            if not html:
                row["document_status"] = "FETCH_FAILED"
                continue
            findings = build_filing_findings(html, receipt_no=receipt, sector=None)
            row["document_status"] = "PARSED"
            row["source_doc_fingerprint"] = document_fingerprint(html)
            row["findings"] = [item.to_dict() for item in findings]
            fetched += 1
        except (DartApiError, OSError, ValueError, TypeError, KeyError, UnicodeError):
            row["document_status"] = "FETCH_FAILED"
    return fetched


def refresh_watchlist_disclosures(
    *,
    watchlist_rows: Sequence[Mapping[str, Any]],
    output_path: str | Path,
    document_cache_dir: str | Path,
    dart_api_key: str | None = None,
    dart_get_json: DartGetJson | None = None,
    dart_get_bytes: DartGetBytes | None = None,
    sec_fetch_filings: SecFetchFilings | None = None,
    now: datetime | None = None,
    bootstrap_days: int = DEFAULT_BOOTSTRAP_DAYS,
    retention_days: int = DEFAULT_RETENTION_DAYS,
    max_pages: int = DEFAULT_MAX_PAGES,
    max_document_fetches: int = DEFAULT_MAX_DOCUMENT_FETCHES,
) -> dict[str, Any]:
    """Refresh both KR OpenDART and US SEC watchlist receipts into one durable feed."""
    stamp = now or datetime.now(UTC)
    if stamp.tzinfo is None or stamp.utcoffset() is None:
        raise ValueError("now must be timezone-aware")
    stamp_utc = stamp.astimezone(UTC)
    now_iso = stamp_utc.isoformat()
    today_kst = (stamp_utc + _KST_OFFSET).date()
    kr, us = _watchlist_identity(watchlist_rows)
    path = Path(output_path)
    previous_raw = read_json_or_none(path)
    previous = previous_raw if (
        isinstance(previous_raw, dict)
        and previous_raw.get("schema_version") == WATCHLIST_DISCLOSURE_SCHEMA
    ) else {}
    prior_rows = {
        str(row.get("event_id")): row
        for row in previous.get("rows") or []
        if isinstance(row, Mapping) and row.get("event_id")
    }
    active_symbols = set(kr) | set(us)
    merged: dict[str, dict[str, Any]] = {
        event_id: dict(row)
        for event_id, row in prior_rows.items()
        if str(row.get("symbol") or "").upper() in active_symbols
    }
    source_status: dict[str, dict[str, Any]] = {}
    errors: list[str] = []
    new_event_ids: set[str] = set()
    dart_meta: dict[str, Any] = {}
    dart_poll_date = str(previous.get("dart_poll_date") or "")
    known_market_receipts = (
        previous.get("dart_seen_market_receipts") or []
        if dart_poll_date == today_kst.isoformat()
        else []
    )

    if kr and dart_api_key and dart_get_json is not None:
        # 창 축소는 오늘의 폴이 이미 **완주**했을 때만 유효하다(커서는 완주 시에만 today 로 기록된다).
        begin = today_kst - timedelta(days=max(0, int(bootstrap_days) - 1))
        if dart_poll_date == today_kst.isoformat():
            begin = today_kst
        try:
            filings, dart_meta = fetch_dart_watchlist_filings(
                dart_get_json,
                dart_api_key,
                symbols=kr,
                begin_date=begin.isoformat(),
                end_date=today_kst.isoformat(),
                known_market_receipts=known_market_receipts,
                max_pages=max_pages,
            )
            for filing in filings:
                event_id = f"DART:{filing.receipt_no}"
                if event_id not in prior_rows:
                    new_event_ids.add(event_id)
                merged[event_id] = _dart_row(
                    filing,
                    name=kr.get(filing.symbol, filing.company_name),
                    first_seen_at_utc=now_iso,
                    previous=prior_rows.get(event_id),
                )
            source_status["opendart"] = {
                "status": "PARTIAL" if dart_meta.get("truncated") else "LIVE",
                "matched": len(filings),
                "pages_fetched": dart_meta.get("pages_fetched", 0),
                "total_pages": dart_meta.get("total_pages", 0),
                "error": None,
            }
            if dart_meta.get("truncated"):
                errors.append("OpenDART page cap reached; older receipts may be incomplete")
        except Exception as exc:
            source_status["opendart"] = {
                "status": "FAILED", "matched": 0, "pages_fetched": 0,
                "total_pages": None, "error": type(exc).__name__,
            }
            errors.append(f"OpenDART:{type(exc).__name__}")
    elif kr:
        source_status["opendart"] = {
            "status": "NOT_CONFIGURED", "matched": 0, "pages_fetched": 0,
            "total_pages": None, "error": None,
        }
    else:
        source_status["opendart"] = {
            "status": "NOT_APPLICABLE", "matched": 0, "pages_fetched": 0,
            "total_pages": 0, "error": None,
        }

    if us and sec_fetch_filings is not None:
        sec_count = 0
        sec_failures = 0
        for symbol, name in us.items():
            try:
                filings = sec_fetch_filings(symbol, now_iso)
                for raw in filings:
                    if not isinstance(raw, Mapping):
                        continue
                    accession = str(raw.get("accession_number") or "").strip()
                    event_id = f"SEC:{symbol}:{accession}"
                    row = _sec_row(
                        raw,
                        symbol=symbol,
                        name=name,
                        first_seen_at_utc=now_iso,
                        previous=prior_rows.get(event_id),
                    )
                    if row is None:
                        continue
                    if event_id not in prior_rows:
                        new_event_ids.add(event_id)
                    merged[event_id] = row
                    sec_count += 1
            except Exception:
                sec_failures += 1
        source_status["sec_edgar"] = {
            "status": "PARTIAL" if sec_failures else "LIVE",
            "matched": sec_count,
            "symbols_failed": sec_failures,
            "error": "issuer_fetch_failed" if sec_failures else None,
        }
        if sec_failures:
            errors.append(f"SEC:{sec_failures}_symbols_failed")
    elif us:
        source_status["sec_edgar"] = {
            "status": "NOT_CONFIGURED", "matched": 0,
            "symbols_failed": 0, "error": None,
        }
    else:
        source_status["sec_edgar"] = {
            "status": "NOT_APPLICABLE", "matched": 0,
            "symbols_failed": 0, "error": None,
        }

    cutoff = stamp_utc - timedelta(days=max(1, int(retention_days)))
    # 보존 판정은 행 단위로 격리한다: 시각을 못 읽는 행 1건이 refresh 전체를 죽이면 그날의 공시가
    # 통째로 사라진다.  판독 불가 행은 버리지도 정상으로 강등하지도 않고 사유를 각인해 유지한다.
    rows: list[dict[str, Any]] = []
    undated_rows = 0
    for row in merged.values():
        row_stamp = _retention_timestamp(row)
        if row_stamp is None:
            row["retention_status"] = "UNDATED"
            row["data_issue"] = (
                "보존 기준 시각 판독 불가(accepted_at·first_seen_at_utc·filed_date 결손 또는 형식 오류)"
            )
            undated_rows += 1
            rows.append(row)
            continue
        if row_stamp >= cutoff:
            rows.append(row)
    if undated_rows:
        errors.append(f"FEED:{undated_rows}_rows_undated")
    docs_fetched = _enrich_dart_documents(
        rows,
        get_bytes=dart_get_bytes,
        api_key=dart_api_key,
        cache_dir=Path(document_cache_dir),
        limit=max(0, int(max_document_fetches)),
    )
    importance_rank = {"CRITICAL": 4, "HIGH": 3, "MEDIUM": 2, "INFO": 1}
    rows.sort(
        key=lambda row: (
            str(row.get("accepted_at") or row.get("filed_date") or ""),
            importance_rank.get(str(row.get("importance") or "INFO"), 0),
            str(row.get("receipt_no") or ""),
        ),
        reverse=True,
    )
    recent_cutoff = stamp_utc - timedelta(hours=24)
    recent_count = sum(
        1 for row in rows
        if (_parse_iso(row.get("first_seen_at_utc")) or datetime.min.replace(tzinfo=UTC))
        >= recent_cutoff
    )
    persisted_new_count = sum(
        1 for row in rows if str(row.get("event_id") or "") in new_event_ids
    )
    configured = [
        item for item in source_status.values()
        if item.get("status") not in {"NOT_CONFIGURED", "NOT_APPLICABLE"}
    ]
    # 커서는 **완주한 폴**만 전진시킨다.  실패(FAILED)나 페이지 상한 절단(PARTIAL)에도 오늘 날짜를
    # 기록하면 그날의 다음 폴이 ``begin=today`` 로 좁혀져, 전일 장마감 후 공시가 하루 종일 수집되지
    # 않는다.  전진하지 않으면 다음 폴이 bootstrap 창을 다시 훑어 결손을 자가 복구한다.
    dart_cursor_advanced = str(source_status["opendart"].get("status") or "") == "LIVE"
    if errors and rows:
        status = "PARTIAL"
    elif errors:
        status = "FAILED"
    elif rows:
        status = "LIVE"
    elif configured:
        status = "EMPTY"
    else:
        status = "NOT_CONFIGURED"
    record = {
        "schema_version": WATCHLIST_DISCLOSURE_SCHEMA,
        "status": status,
        "source": "OpenDART+SEC EDGAR",
        "fetched_at_utc": now_iso,
        "poll_interval_seconds": POLL_INTERVAL_SECONDS,
        "retention_days": max(1, int(retention_days)),
        "watchlist_coverage": {
            "kr_active": len(kr),
            "us_active": len(us),
            "total_active": len(kr) + len(us),
        },
        "source_status": source_status,
        "new_in_this_poll": persisted_new_count,
        "recent_24h_count": recent_count,
        "document_fetches": docs_fetched,
        "undated_rows": undated_rows,
        "rows": rows[:500],
        "errors": errors,
        "error": "; ".join(errors) if errors else None,
        "blank_reason": None if rows else (
            "관심종목의 최근 공시가 없습니다."
            if configured else "공시 공급자가 설정되지 않았습니다."
        ),
        # Incremental OpenDART cursor.  Surface projection never exposes this market-wide list.
        # 완주한 폴만 커서를 오늘로 전진시키고, 그 외에는 이전 커서를 그대로 보존한다.
        "dart_poll_date": today_kst.isoformat() if dart_cursor_advanced else dart_poll_date,
        "dart_seen_market_receipts": (
            dart_meta.get("seen_market_receipts", known_market_receipts)
            if dart_cursor_advanced
            else known_market_receipts
        ),
    }
    write_json(path, record)
    return record


__all__ = [
    "DART_LIST_URL",
    "POLL_INTERVAL_SECONDS",
    "WATCHLIST_DISCLOSURE_SCHEMA",
    "DartMarketFiling",
    "fetch_dart_watchlist_filings",
    "parse_dart_market_page",
    "refresh_watchlist_disclosures",
]
